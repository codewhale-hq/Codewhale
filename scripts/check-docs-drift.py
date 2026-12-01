#!/usr/bin/env python3
"""Fail on feature-row docs drift or stale version references in live docs.

`docs/features.toml` is the machine-readable statement of what the product
does. The feature-registry test already checks that every `docs` and `owner`
path exists; this check adds the content half for the commits in a range:

- a row whose `owner` path changed must also change its `summary`, unless
  every commit in the range that touched the owner carries a
  `No-behaviour-change:` statement;
- a row whose `owner` changed and that has a `flag` must have a `docs` page
  that mentions that flag. Row ids are registry slugs user docs do not use, so
  a row without a flag skips this half.

It also scans live `README*.md`, `docs/`, and `web/gt-catalog/` against the
live `[workspace.package].version` in `Cargo.toml` for stale pinned GitHub
URLs (`blob/v0.x.y/`, `tree/v0.x.y/`), stale Docker image tags
(`ghcr.io/.../codewhale:v0.x.y`), and stale version-framing phrases.

Usage:
    scripts/check-docs-drift.py [--warn-only] [--version-drift-only] [base] [head]
    scripts/check-docs-drift.py [--warn-only] --range base..head

Defaults: base = BEFORE_SHA when set, else the merge base with origin/main;
head = HEAD.
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

FEATURES = "docs/features.toml"
NO_CHANGE_RE = re.compile(r"^No-behaviour-change:\s*\S", re.MULTILINE)
EXCLUDED_VERSION_FILES = frozenset(
    {
        "CHANGELOG.md",
        "docs/CHANGELOG_ARCHIVE.md",
        "docs/CONTRIBUTORS.md",
        "docs/REBRAND.md",
        "docs/POST_0_9_1_SEAMS.md",
        "docs/public-surface-facts.json",
    }
)
EXCLUDED_VERSION_DIRS = (
    "docs/design/",
    "docs/releases/",
    "docs/rfcs/",
    "docs/decisions/",
)
BINARY_EXTENSIONS = frozenset(
    {
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".webp",
        ".svg",
        ".pdf",
        ".ico",
        ".woff",
        ".woff2",
        ".ttf",
        ".zip",
        ".tar",
        ".gz",
    }
)
GITHUB_PINNED_RE = re.compile(
    r"(?:https?://github\.com/(?P<org>[^/\s\"')`]+)/[^/\s\"')`]+/)?(?:blob|tree)/v(?P<ver>\d+\.\d+\.\d+)/",
    re.IGNORECASE,
)
DOCKER_TAG_RE = re.compile(
    r"ghcr\.io/[^\s\"')`\\]+/codewhale:v(?P<ver>\d+\.\d+\.\d+)\b",
    re.IGNORECASE,
)
VERSION_FRAMING_RE = re.compile(
    r"\b(?:"
    r"(?:(?:introduced|added|shipped|available|landed|tightened|changed|removed|deprecated)\s+(?:in|with|since|as of)"
    r"|new(?:\s+(?:in|with|since|as of))?"
    r"|as of|since|starting\s+(?:in|with|from))\s+v?(?P<ver>\d+\.\d+(?:\.\d+)?)"
    r"|from\s+(?:v(?P<from_v>\d+\.\d+(?:\.\d+)?)|(?P<from_patch>\d+\.\d+\.\d+))"
    r")\b",
    re.IGNORECASE,
)
SCREENSHOT_CAPTURE_RE = re.compile(
    r"\b(?:captured|screenshot|real session on published)\b",
    re.IGNORECASE,
)
CODEWHALE_ORGS = frozenset({"codewhale-hq", "hmbown"})

ROOT = Path(
    os.environ.get("CODEWHALE_REPO_ROOT", Path(__file__).resolve().parents[1])
).resolve()


def git(*args: str) -> str:
    result = subprocess.run(
        ["git", *args], cwd=ROOT, capture_output=True, text=True, check=False
    )
    if result.returncode != 0:
        sys.exit(
            f"check-docs-drift: git {' '.join(args)} failed: {result.stderr.strip()}"
        )
    return result.stdout


def default_base() -> str:
    before = os.environ.get("BEFORE_SHA", "").strip()
    if before and set(before) != {"0"}:
        return before
    return git("merge-base", "HEAD", "origin/main").strip()


def load_rows(text: str) -> list[dict]:
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError as err:
        sys.exit(f"check-docs-drift: {FEATURES} is not valid TOML: {err}")
    return data.get("feature", [])


def owner_commits_state_no_change(base: str, head: str, owner: str) -> bool:
    raw = git(
        "log", "--no-merges", "--format=%x1e%b", f"{base}..{head}", "--", owner.rstrip("/")
    )
    bodies = raw.split("\x1e")[1:]
    return bool(bodies) and all(NO_CHANGE_RE.search(body) for body in bodies)


def owner_touched(owner: str, changed: set[str]) -> bool:
    owner = owner.rstrip("/")
    return any(path == owner or path.startswith(owner + "/") for path in changed)


def parse_version(raw: str) -> tuple[int, ...]:
    core = raw.strip().lstrip("vV").split("-", 1)[0].split("+", 1)[0]
    parts = core.split(".")
    if len(parts) not in (2, 3) or not all(part.isdigit() for part in parts):
        raise ValueError(f"invalid version: {raw!r}")
    return tuple(int(part) for part in parts)


def load_workspace_version(root: Path) -> tuple[str, tuple[int, int, int]]:
    cargo_toml = root / "Cargo.toml"
    try:
        data = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as err:
        sys.exit(f"check-docs-drift: failed to read {cargo_toml}: {err}")
    version = data.get("workspace", {}).get("package", {}).get("version")
    if not isinstance(version, str) or not version.strip():
        sys.exit(
            f"check-docs-drift: {cargo_toml} is missing [workspace.package].version"
        )
    parsed = parse_version(version)
    if len(parsed) != 3:
        sys.exit(
            f"check-docs-drift: [workspace.package].version {version!r} must be X.Y.Z"
        )
    return version.strip(), (parsed[0], parsed[1], parsed[2])


def is_older_version(candidate: str, current: tuple[int, int, int]) -> bool:
    parsed = parse_version(candidate)
    if len(parsed) == 2:
        return parsed < current[:2]
    return parsed < current


def iter_live_doc_paths(root: Path) -> list[Path]:
    candidates: set[Path] = set()
    for readme in root.glob("README*.md"):
        if readme.is_file():
            candidates.add(readme)
    for subdir in (root / "docs", root / "web" / "gt-catalog"):
        if not subdir.is_dir():
            continue
        for path in subdir.rglob("*"):
            if path.is_file():
                candidates.add(path)
    result: list[Path] = []
    for path in sorted(candidates):
        if path.suffix.lower() in BINARY_EXTENSIONS:
            continue
        rel = path.relative_to(root).as_posix()
        if rel in EXCLUDED_VERSION_FILES or rel.startswith(EXCLUDED_VERSION_DIRS):
            continue
        result.append(path)
    return result


def scan_version_drift(root: Path) -> tuple[str, list[str]]:
    version_str, current = load_workspace_version(root)
    findings: list[str] = []
    for path in iter_live_doc_paths(root):
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        rel = path.relative_to(root).as_posix()
        for lineno, line in enumerate(text.splitlines(), 1):
            for match in GITHUB_PINNED_RE.finditer(line):
                org = match.group("org")
                if org and org.lower() not in CODEWHALE_ORGS:
                    continue
                if is_older_version(match.group("ver"), current):
                    findings.append(
                        f"{rel}:{lineno}: stale pinned GitHub URL '{match.group(0)}' "
                        f"(current {version_str})"
                    )
            for match in DOCKER_TAG_RE.finditer(line):
                if is_older_version(match.group("ver"), current):
                    findings.append(
                        f"{rel}:{lineno}: stale Docker image tag '{match.group(0)}' "
                        f"(current {version_str})"
                    )
            if SCREENSHOT_CAPTURE_RE.search(line):
                continue
            for match in VERSION_FRAMING_RE.finditer(line):
                ver = (
                    match.group("ver")
                    or match.group("from_v")
                    or match.group("from_patch")
                )
                if ver and is_older_version(ver, current):
                    findings.append(
                        f"{rel}:{lineno}: stale version framing '{match.group(0)}' "
                        f"(current {version_str})"
                    )
    return version_str, findings


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        description="Check feature-row docs drift and stale version references in live docs."
    )
    parser.add_argument("base", nargs="?", help="range base (default: BEFORE_SHA or origin/main merge base)")
    parser.add_argument("head", nargs="?", default="HEAD", help="range head (default: HEAD)")
    parser.add_argument("--range", dest="range_spec", help="BASE..HEAD")
    parser.add_argument(
        "--warn-only",
        action="store_true",
        help="print the findings but exit 0 (preflight and the release-candidate report)",
    )
    parser.add_argument(
        "--version-drift-only",
        action="store_true",
        help="check only live docs/README/catalog version drift against Cargo.toml",
    )
    args = parser.parse_args(argv)

    feature_failures: list[str] = []
    checked = 0
    base = ""
    head = args.head

    if not args.version_drift_only:
        if args.range_spec:
            if ".." not in args.range_spec:
                parser.error("--range must be BASE..HEAD")
            base, head = args.range_spec.split("..", 1)
        else:
            base = args.base or default_base()
            head = args.head

        head_rows = load_rows((ROOT / FEATURES).read_text(encoding="utf-8"))
        try:
            base_rows = load_rows(git("show", f"{base}:{FEATURES}"))
        except SystemExit:
            base_rows = []
        base_by_id = {row.get("id"): row for row in base_rows}
        changed = set(git("diff", "--name-only", f"{base}..{head}").splitlines())

        for row in head_rows:
            row_id = row.get("id", "<unnamed>")
            owner = row.get("owner")
            if not owner or not owner_touched(owner, changed):
                continue
            checked += 1
            old_summary = base_by_id.get(row_id, {}).get("summary")
            if row.get("summary") == old_summary and not owner_commits_state_no_change(
                base, head, owner
            ):
                feature_failures.append(
                    f"{row_id}: owner {owner} changed but the summary did not; "
                    "update the summary or add a 'No-behaviour-change:' line"
                )
            docs = row.get("docs")
            if not docs:
                continue
            page = docs.split("#", 1)[0]
            page_path = ROOT / page
            if not page_path.is_file():
                feature_failures.append(f"{row_id}: docs page {page} does not exist")
                continue
            token = row.get("flag")
            if token and token not in page_path.read_text(encoding="utf-8"):
                feature_failures.append(
                    f"{row_id}: docs page {page} does not mention {token}; "
                    "the page no longer describes the feature the row names"
                )

    version_str = ""
    version_failures: list[str] = []
    if args.version_drift_only or (ROOT / "Cargo.toml").is_file():
        version_str, version_failures = scan_version_drift(ROOT)

    if feature_failures:
        print(
            f"check-docs-drift: {len(feature_failures)} feature row(s) changed without "
            f"their docs or summary ({base[:12]}..{head}):",
            file=sys.stderr,
        )
        for failure in feature_failures:
            print(f"  - {failure}", file=sys.stderr)

    if version_failures:
        print(
            f"check-docs-drift: {len(version_failures)} stale version reference(s) "
            f"in live docs (current {version_str}):",
            file=sys.stderr,
        )
        for failure in version_failures:
            print(f"  - {failure}", file=sys.stderr)

    if feature_failures or version_failures:
        return 0 if args.warn_only else 1

    if not args.version_drift_only:
        print(
            f"check-docs-drift: {checked} touched feature row(s) keep their summary "
            f"and docs aligned ({base[:12]}..{head})"
        )
    if version_str:
        print(
            f"check-docs-drift: live docs have no stale version references "
            f"(current {version_str})"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
