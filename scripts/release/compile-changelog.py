#!/usr/bin/env python3
"""Fold changelog fragments in `changes/` into a release section of CHANGELOG.md.

Every commit used to edit the 14k-line root CHANGELOG.md, so parallel
worktrees rebased into the same few lines at the top of `[Unreleased]` on
every landing. A user-visible change now adds one small file instead:

    changes/<unique-slug>.md

    ---
    section: Fixed
    issues: #7675
    prs: #7678
    credit: @octo-patch
    ---
    The `speech` tool keeps an existing output file when MiniMax returns an error.

`section` is required and must be a Keep a Changelog section (Added, Changed,
Deprecated, Removed, Fixed, Security). `issues`, `prs` and `credit` are
optional comma-separated lists of `#N` and `@handle`. The body is one entry,
written for users; it may wrap across lines. Fragments land in each section
in file-name order.

`highlight: One short line` puts the change in the nightly highlights, and
`highlight.<locale>: ...` (for example `highlight.zh-Hans`) translates that
line. scripts/release/nightly.py reads them; a stable release ignores them.

At release time this script folds every fragment, plus anything still written
directly under `## [Unreleased]`, into `## [X.Y.Z] - YYYY-MM-DD` (creating the
section and its compare link when missing, merging into it when present),
deletes the fragments, and regenerates crates/tui/CHANGELOG.md through
scripts/sync-changelog.sh.

Usage:
    compile-changelog.py X.Y.Z [--date YYYY-MM-DD] [--dry-run] [--no-sync]
    compile-changelog.py --check     # validate fragments only (CI fast gate)
"""

from __future__ import annotations

import argparse
import datetime as dt
import re
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SECTIONS = ("Added", "Changed", "Deprecated", "Removed", "Fixed", "Security")
KEYS = ("section", "issues", "prs", "credit")
FRAGMENT_DIR = "changes"
IGNORED = {"README.md"}
SLUG_RE = re.compile(r"^[a-z0-9][a-z0-9._-]*\.md$")
REF_RE = re.compile(r"^#[1-9][0-9]*$")
HIGHLIGHT_RE = re.compile(r"^highlight(?:\.([a-z]{2}(?:-[A-Za-z0-9]{2,8})?))?$")
LOCALE_DIR = Path("crates/localization/locales")
HANDLE_RE = re.compile(r"^@[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}$")
VERSION_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$")
HEADING_RE = re.compile(r"^## \[([^\]]+)\]")
REPO_URL = "https://github.com/codewhale-hq/Codewhale"
COMPARE_URL = "https://github.com/codewhale-hq/CodeWhale/compare"


class FragmentError(ValueError):
    pass


@dataclass
class Fragment:
    path: Path
    section: str
    body: str
    issues: list[str] = field(default_factory=list)
    prs: list[str] = field(default_factory=list)
    credit: list[str] = field(default_factory=list)
    highlights: dict[str, str] = field(default_factory=dict)

    def render(self) -> str:
        refs = [f"[{r}]({REPO_URL}/issues/{r[1:]})" for r in self.issues]
        refs += [f"[{r}]({REPO_URL}/pull/{r[1:]})" for r in self.prs]
        names = [f"[{h}](https://github.com/{h[1:]})" for h in self.credit]
        text = self.body
        if names:
            if not text.endswith((".", "!", "?")):
                text += "."
            text += f" Thanks {join_names(names)}"
            if refs:
                text += f" ({', '.join(refs)})"
            text += "."
        elif refs:
            stem = text[:-1] if text.endswith(".") and not text.endswith("...") else text
            text = f"{stem} ({', '.join(refs)})."
        return f"- {text}"


def join_names(names: list[str]) -> str:
    if len(names) <= 2:
        return " and ".join(names)
    return ", ".join(names[:-1]) + f", and {names[-1]}"


def split_list(value: str) -> list[str]:
    return [item.strip() for item in value.split(",") if item.strip()]


def parse_fragment(path: Path) -> Fragment:
    rel = path.name
    if not SLUG_RE.match(path.name):
        raise FragmentError(f"{rel}: name must be a lowercase slug like `fix-speech-output.md`")
    lines = path.read_text(encoding="utf-8").splitlines()
    if not lines or lines[0].strip() != "---":
        raise FragmentError(f"{rel}: must start with a `---` front-matter block")
    try:
        end = next(i for i in range(1, len(lines)) if lines[i].strip() == "---")
    except StopIteration:
        raise FragmentError(f"{rel}: front matter is not closed with `---`") from None
    meta: dict[str, str] = {}
    for raw in lines[1:end]:
        if not raw.strip():
            continue
        key, sep, value = raw.partition(":")
        key = key.strip()
        if not sep or (key not in KEYS and not HIGHLIGHT_RE.match(key)):
            raise FragmentError(f"{rel}: unknown front-matter line {raw.strip()!r}; keys are {', '.join(KEYS)}, highlight and highlight.<locale>")
        if key in meta:
            raise FragmentError(f"{rel}: duplicate key {key!r}")
        meta[key] = value.strip()
    section = meta.get("section", "")
    if section not in SECTIONS:
        raise FragmentError(
            f"{rel}: section {section!r} is not one of {', '.join(SECTIONS)}"
        )
    issues, prs, credit = (split_list(meta.get(k, "")) for k in ("issues", "prs", "credit"))
    for ref in issues + prs:
        if not REF_RE.match(ref):
            raise FragmentError(f"{rel}: reference {ref!r} must be written as #N")
    for handle in credit:
        if not HANDLE_RE.match(handle):
            raise FragmentError(f"{rel}: credit {handle!r} must be a GitHub @handle")
    highlights: dict[str, str] = {}
    locales = path.parent.parent / LOCALE_DIR
    for key, value in meta.items():
        match = HIGHLIGHT_RE.match(key)
        if not match:
            continue
        locale = match.group(1) or "en"
        if not value:
            raise FragmentError(f"{rel}: {key!r} is empty")
        if locales.is_dir() and not (locales / f"{locale}.json").is_file():
            raise FragmentError(f"{rel}: {key!r} names no locale pack in {LOCALE_DIR}")
        highlights[locale] = value
    if highlights and "highlight" not in meta:
        raise FragmentError(f"{rel}: a translated highlight needs the English `highlight:` line too")
    body_lines = [line.rstrip() for line in lines[end + 1 :]]
    while body_lines and not body_lines[0].strip():
        body_lines.pop(0)
    while body_lines and not body_lines[-1].strip():
        body_lines.pop()
    if body_lines and body_lines[0].lstrip().startswith(("- ", "* ")):
        body_lines[0] = body_lines[0].lstrip()[2:]
    if body_lines and body_lines[0].lstrip().startswith("#"):
        raise FragmentError(f"{rel}: body is one entry, not a heading")
    if any(
        not line.strip() or re.match(r"\s*(?:[-*+]|\d+[.)]|#{1,6})\s", line) for line in body_lines[1:]
    ):
        raise FragmentError(f"{rel}: holds more than one entry or paragraph; write one fragment per change")
    body = " ".join(line.strip() for line in body_lines if line.strip())
    if not body:
        raise FragmentError(f"{rel}: body is empty")
    return Fragment(path, section, body, issues, prs, credit, highlights)


def fragment_paths(root: Path) -> list[Path]:
    directory = root / FRAGMENT_DIR
    if not directory.is_dir():
        return []
    return sorted(p for p in directory.iterdir() if p.name not in IGNORED)


def load_fragments(root: Path) -> tuple[list[Fragment], list[str]]:
    fragments: list[Fragment] = []
    errors: list[str] = []
    for path in fragment_paths(root):
        if not path.is_file() or path.suffix != ".md":
            errors.append(f"{path.name}: only `<slug>.md` fragment files belong in {FRAGMENT_DIR}/")
            continue
        try:
            fragments.append(parse_fragment(path))
        except FragmentError as err:
            errors.append(str(err))
    return fragments, errors


def parse_section(lines: list[str]) -> tuple[list[str], list[str], dict[str, list[str]]]:
    preamble: list[str] = []
    order: list[str] = []
    subsections: dict[str, list[str]] = {}
    current: list[str] = preamble
    for line in lines:
        if line.startswith("### "):
            name = line[4:].strip()
            if name not in subsections:
                order.append(name)
                subsections[name] = []
            current = subsections[name]
            continue
        current.append(line)
    return trim(preamble), order, {name: trim(body) for name, body in subsections.items()}


def trim(lines: list[str]) -> list[str]:
    start, end = 0, len(lines)
    while start < end and not lines[start].strip():
        start += 1
    while end > start and not lines[end - 1].strip():
        end -= 1
    return lines[start:end]


def insert_position(order: list[str], name: str) -> int:
    rank = SECTIONS.index(name)
    position = None
    for index, existing in enumerate(order):
        if existing in SECTIONS and SECTIONS.index(existing) < rank:
            position = index + 1
    if position is not None:
        return position
    standard = [i for i, existing in enumerate(order) if existing in SECTIONS]
    if standard:
        return standard[0]
    return 0


def next_heading(lines: list[str], start: int) -> int:
    for index in range(start, len(lines)):
        if HEADING_RE.match(lines[index]):
            return index
    for index in range(start, len(lines)):
        if re.match(r"^\[[^\]]+\]: http", lines[index]):
            return index
    return len(lines)


def compile_changelog(text: str, version: str, date: str, fragments: list[Fragment]) -> tuple[str, list[str]]:
    lines = text.splitlines()
    try:
        unreleased = next(i for i, line in enumerate(lines) if line.startswith("## [Unreleased]"))
    except StopIteration:
        raise FragmentError("CHANGELOG.md has no `## [Unreleased]` heading") from None
    after_unreleased = next_heading(lines, unreleased + 1)
    unreleased_preamble, unreleased_order, unreleased_subs = parse_section(lines[unreleased + 1 : after_unreleased])

    target_heading = f"## [{version}] - {date}"
    existing = after_unreleased < len(lines) and lines[after_unreleased].startswith(f"## [{version}]")
    if not existing and any(line.startswith(f"## [{version}]") for line in lines):
        raise FragmentError(
            f"CHANGELOG.md already has `## [{version}]` below the newest release; "
            "only the newest release section can receive fragments"
        )
    if existing:
        target_heading = lines[after_unreleased]
        target_end = next_heading(lines, after_unreleased + 1)
        preamble, order, subs = parse_section(lines[after_unreleased + 1 : target_end])
        rest = lines[target_end:]
    else:
        preamble, order, subs = [], [], {}
        rest = lines[after_unreleased:]

    if unreleased_preamble:
        preamble = preamble + ([""] if preamble else []) + unreleased_preamble
    additions: dict[str, list[str]] = {name: list(body) for name, body in unreleased_subs.items()}
    for name in unreleased_order:
        additions.setdefault(name, [])
    for fragment in fragments:
        additions.setdefault(fragment.section, []).append(fragment.render())
    for name in unreleased_order + [s for s in SECTIONS if s in additions and s not in unreleased_order]:
        body = additions.get(name, [])
        if name not in subs:
            if name in SECTIONS:
                order.insert(insert_position(order, name), name)
            else:
                order.append(name)
            subs[name] = []
        if body:
            subs[name] = subs[name] + ([""] if subs[name] and not body[0].startswith("- ") else []) + body

    section: list[str] = [target_heading, ""]
    if preamble:
        section += preamble + [""]
    for name in order:
        if not subs[name]:
            continue
        section += [f"### {name}", ""] + subs[name] + [""]

    out = lines[: unreleased + 1] + [""] + section + rest
    out = add_compare_link(out, version)
    return "\n".join(out).rstrip("\n") + "\n", section


def add_compare_link(lines: list[str], version: str) -> list[str]:
    if any(line.startswith(f"[{version}]: ") for line in lines):
        return lines
    versions = [m.group(1) for line in lines if (m := HEADING_RE.match(line))]
    try:
        previous = versions[versions.index(version) + 1]
    except (ValueError, IndexError):
        return lines
    for index, line in enumerate(lines):
        if line.startswith("[Unreleased]: "):
            lines = list(lines)
            lines[index] = f"[Unreleased]: {COMPARE_URL}/v{version}...HEAD"
            lines.insert(index + 1, f"[{version}]: {COMPARE_URL}/v{previous}...v{version}")
            return lines
    return lines


def check(root: Path) -> int:
    fragments, errors = load_fragments(root)
    if errors:
        print("Invalid changelog fragment(s):", file=sys.stderr)
        for error in errors:
            print(f"  {FRAGMENT_DIR}/{error}", file=sys.stderr)
        print(
            f"Each {FRAGMENT_DIR}/<slug>.md opens with `---`, a `section:` line "
            f"({', '.join(SECTIONS)}), optional `issues:`/`prs:` (#N) and `credit:` (@handle), "
            "a closing `---`, then one non-empty entry. See CONTRIBUTING.md#changelog-fragments.",
            file=sys.stderr,
        )
        return 1
    print(f"changelog fragments: {len(fragments)} pending, all valid")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("version", nargs="?")
    parser.add_argument("--check", action="store_true", help="validate fragments and exit")
    parser.add_argument("--date", default=dt.datetime.now(dt.timezone.utc).date().isoformat())
    parser.add_argument("--dry-run", action="store_true", help="print the section; change nothing")
    parser.add_argument("--no-sync", action="store_true", help="skip scripts/sync-changelog.sh")
    parser.add_argument("--root", type=Path, default=ROOT, help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    root = args.root.resolve()

    if args.check:
        return check(root)
    if not args.version or not VERSION_RE.match(args.version):
        parser.error("a release version X.Y.Z is required (or pass --check)")
    if not re.match(r"^\d{4}-\d{2}-\d{2}$", args.date):
        parser.error("--date must be YYYY-MM-DD")

    fragments, errors = load_fragments(root)
    if errors:
        return check(root)
    changelog = root / "CHANGELOG.md"
    try:
        compiled, section = compile_changelog(changelog.read_text(encoding="utf-8"), args.version, args.date, fragments)
    except FragmentError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1
    if args.dry_run:
        print("\n".join(section).rstrip())
        return 0
    changelog.write_text(compiled, encoding="utf-8")
    for fragment in fragments:
        fragment.path.unlink()
    print(f"folded {len(fragments)} fragment(s) into CHANGELOG.md [{args.version}]", flush=True)
    if not args.no_sync:
        subprocess.run(["sh", str(root / "scripts" / "sync-changelog.sh")], cwd=root, check=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
