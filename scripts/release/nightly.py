#!/usr/bin/env python3
"""Prepare a Codewhale nightly: identity, changelog, manifest and checksums.

  plan         --output plan.json [--sha SHA] [--date YYYYMMDD]
  changelog    --plan plan.json --output DIR
  manifest     --plan plan.json --dir DIR [--qualification URL] [--run URL] [--dry-run]
  verify       --dir DIR [--binary-version "codewhale X (sha)"]
  publish-plan --dir DIR [--accepted URL] [--allow-unsigned] [--command-file F]
  prune        --releases releases.json [--keep 14]

Nothing here publishes, tags, signs or deletes. `publish-plan` and `prune`
print commands; nightly.yml runs them only once a maintainer has turned
publishing on. docs/CI_AND_RELEASES.md describes the channel.
"""
from __future__ import annotations

import argparse
from collections import Counter
import datetime as dt
import hashlib
import importlib.util
import json
import re
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REPO = "codewhale-hq/Codewhale"
SCHEMA = "codewhale.nightly/1"
CHECKSUMS = "codewhale-artifacts-sha256.txt"
SIGNATURE = f"{CHECKSUMS}.sig"
MANIFEST = "nightly.json"
NOTES = "NIGHTLY.md"
INSTALLERS = ("install-nightly.sh", "install-nightly.ps1")
PLATFORMS = {
    "linux-x64": ("x86_64-unknown-linux-musl", "codewhale-linux-x64"),
    "linux-arm64": ("aarch64-unknown-linux-musl", "codewhale-linux-arm64"),
    "macos-x64": ("x86_64-apple-darwin", "codewhale-macos-x64"),
    "macos-arm64": ("aarch64-apple-darwin", "codewhale-macos-arm64"),
    "windows-x64": ("x86_64-pc-windows-msvc", "codewhale-windows-x64.exe"),
    "windows-arm64": ("aarch64-pc-windows-msvc", "codewhale-windows-arm64.exe"),
}
VERSION_RE = re.compile(r"^\d+\.\d+\.\d+-nightly\.\d{8}$")
TAG_RE = re.compile(r"^nightly-(\d{8})-([0-9a-f]{12})$")
SHA_RE = re.compile(r"^[0-9a-f]{40}$")


class NightlyError(Exception):
    pass


def git(*args: str) -> str:
    result = subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True)
    if result.returncode != 0:
        raise NightlyError(f"git {' '.join(args)} failed: {result.stderr.strip()}")
    return result.stdout


def load(name: str, path: str):
    if name not in sys.modules:
        spec = importlib.util.spec_from_file_location(name, ROOT / path)
        module = importlib.util.module_from_spec(spec)
        sys.modules[name] = module
        spec.loader.exec_module(module)
    return sys.modules[name]


def base_version(workspace: str, tags: set[str]) -> str:
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:-[0-9A-Za-z.-]+)?", workspace)
    if not match:
        raise NightlyError(f"workspace version {workspace!r} is not X.Y.Z")
    major, minor, patch = (int(part) for part in match.groups())
    released = f"v{major}.{minor}.{patch}" in tags
    return f"{major}.{minor}.{patch + 1 if released else patch}"


def plan(sha: str, date: str) -> dict:
    commit = git("rev-parse", "--verify", f"{sha}^{{commit}}").strip()
    try:
        dt.datetime.strptime(date, "%Y%m%d")
    except ValueError:
        raise NightlyError(f"--date must be YYYYMMDD, got {date!r}") from None
    if len(date) != 8:
        raise NightlyError(f"--date must be YYYYMMDD, got {date!r}")
    found = re.search(r'^version = "([^"]+)"', git("show", f"{commit}:Cargo.toml"), re.M)
    if not found:
        raise NightlyError("Cargo.toml has no workspace version")
    tags = set(git("tag", "--list").split())
    merged = git("tag", "--merged", commit, "--sort=-v:refname").split()
    stable = next((tag for tag in merged if re.fullmatch(r"v\d+\.\d+\.\d+", tag)), None)
    nightlies = sorted(
        (tag for tag in merged if TAG_RE.match(tag) and git("rev-list", "-n1", tag).strip() != commit),
        key=lambda tag: (TAG_RE.match(tag).group(1), int(git("show", "-s", "--format=%ct", tag).split()[-1])),
    )
    since = nightlies[-1] if nightlies else stable
    if since is None:
        raise NightlyError("no earlier nightly or stable tag to compare with; fetch tags first")
    version = f"{base_version(found.group(1), tags)}-nightly.{date}"
    return {
        "schema": SCHEMA,
        "version": version,
        "build": f"{version}+{commit[:12]}",
        "tag": f"nightly-{date}-{commit[:12]}",
        "commit": commit,
        "date": f"{date[:4]}-{date[4:6]}-{date[6:]}",
        "source_date_epoch": int(git("show", "-s", "--format=%ct", commit).strip()),
        "workspace_version": found.group(1),
        "since": since,
        "latest_stable": stable,
        "compare_url": f"https://github.com/{REPO}/compare/{since}...{commit}",
    }


def read_plan(path: Path) -> dict:
    data = json.loads(path.read_text(encoding="utf-8"))
    check_identity(data)
    return data


def check_identity(data: dict) -> None:
    version, commit, tag = data.get("version", ""), data.get("commit", ""), data.get("tag", "")
    match = TAG_RE.match(tag)
    if (
        data.get("schema") != SCHEMA
        or not VERSION_RE.match(version)
        or not SHA_RE.match(commit)
        or not match
        or match.group(2) != commit[:12]
        or match.group(1) != version.rsplit(".", 1)[1]
        or data.get("build") != f"{version}+{commit[:12]}"
    ):
        raise NightlyError("the nightly identity is inconsistent: version, build, tag and commit must agree")


def fragments_since(since: str, commit: str) -> list:
    changelog = load("compile_changelog", "scripts/release/compile-changelog.py")

    def tree(ref: str) -> dict[str, str]:
        entries = {}
        for line in git("ls-tree", ref, "changes/").splitlines():
            meta, path = line.split("\t", 1)
            if path.endswith(".md") and Path(path).name not in changelog.IGNORED:
                entries[path] = meta.split()[2]
        return entries

    def released_entries(ref: str) -> Counter:
        entries = Counter()
        if not git("ls-tree", ref, "CHANGELOG.md"):
            return entries
        section = None
        released = False
        for line in git("show", f"{ref}:CHANGELOG.md").splitlines():
            if line.startswith("## "):
                released = bool(re.match(r"## \[\d+\.\d+\.\d+", line))
                section = None
            elif released and line.startswith("### "):
                section = line[4:].strip()
            elif section in changelog.SECTIONS and line.startswith("- "):
                entries[section, line] += 1
        return entries

    before = tree(since)
    folded = {}
    releases = git(
        "log", "--first-parent", "--reverse", "--format=%H", "--diff-filter=D",
        f"{since}..{commit}", "--", "changes/",
    )
    for release in releases.splitlines():
        additions = released_entries(release) - released_entries(f"{release}^")
        if not additions:
            continue
        previous, remaining = tree(f"{release}^"), tree(release)
        for path, blob in previous.items():
            if path not in remaining and before.get(path) != blob:
                folded.setdefault((path, blob), set()).update(additions)
    pending = {(path, blob) for path, blob in tree(commit).items() if before.get(path) != blob}
    fragments = []
    with tempfile.TemporaryDirectory() as temp:
        for key in sorted(pending | folded.keys()):
            path, blob = key
            copy = Path(temp) / Path(path).name
            copy.write_text(git("cat-file", "blob", blob), encoding="utf-8")
            try:
                fragment = changelog.parse_fragment(copy)
            except changelog.FragmentError:
                if key in pending:
                    raise
                continue
            if key in pending or (fragment.section, fragment.render()) in folded[key]:
                fragments.append(fragment)
    return fragments


def contributors(since: str, commit: str, fragments: list) -> list[str]:
    credit = load("check_contributor_credit", "scripts/check-contributor-credit.py")
    if git("rev-parse", "HEAD").strip() != commit:
        raise NightlyError("check out the planned commit before writing its changelog")
    names = {handle: handle for handle in credit.expected(since, credit.reverted_shas(since))}
    for fragment in fragments:
        for handle in fragment.credit:
            names.setdefault(handle.lstrip("@"), handle.lstrip("@"))
    unique: dict[str, str] = {}
    for name in names:
        unique.setdefault(name.lower(), name)
    return sorted(unique.values(), key=str.lower)


def mention(name: str) -> str:
    if re.fullmatch(r"[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}", name):
        return f"[{name}](https://github.com/{name})"
    return name


def write_changelog(data: dict, output: Path) -> dict:
    changelog = load("compile_changelog", "scripts/release/compile-changelog.py")
    since, commit = data["since"], data["commit"]
    fragments = fragments_since(since, commit)
    people = contributors(since, commit, fragments)
    commits = int(git("rev-list", "--count", "--no-merges", f"{since}..{commit}").strip())
    highlights: dict[str, list[str]] = {}
    for fragment in fragments:
        for locale, text in fragment.highlights.items():
            highlights.setdefault(locale, []).append(text)

    lines = [
        f"# Codewhale nightly {data['version']}",
        "",
        f"Built from [`{commit[:12]}`](https://github.com/{REPO}/commit/{commit}). "
        f"[{commits} commits since {since}]({data['compare_url']}).",
        "",
        "**This is an unsigned pre-release, not a stable version.** Nightlies are automatic snapshots "
        "of `main` for testing. They install beside the stable release under the name "
        "`codewhale-nightly` and keep their own settings and sessions.",
        "",
    ]
    if highlights:
        for locale in sorted(highlights, key=lambda name: (name != "en", name)):
            lines += ["## Highlights" if locale == "en" else f"## Highlights ({locale})", ""]
            lines += [f"- {text}" for text in highlights[locale]] + [""]
    lines += [f"## Changes since {since}", ""]
    for section in changelog.SECTIONS:
        entries = [fragment.render() for fragment in fragments if fragment.section == section]
        if entries:
            lines += [f"### {section}", ""] + entries + [""]
    if not fragments:
        lines += ["No user-visible change was recorded in this range.", ""]
    lines += ["## Contributors", ""]
    if people:
        lines += [f"Thank you to {', '.join(mention(name) for name in people)}.", ""]
    else:
        lines += ["This range holds maintainer work only.", ""]
    lines += [
        "## Install, update and roll back",
        "",
        "Download `install-nightly.sh` (macOS and Linux) from this release, then:",
        "",
        "```bash",
        f"bash install-nightly.sh --version {data['tag']} --allow-unsigned",
        "codewhale-nightly --version",
        "codewhale-nightly update",
        "codewhale-nightly rollback",
        "codewhale-nightly uninstall",
        "```",
        "",
        "On Windows download `install-nightly.ps1` and run "
        f"`.\\install-nightly.ps1 -Version {data['tag']} -AllowUnsigned`. See "
        f"[the nightly guide](https://github.com/{REPO}/blob/main/docs/CI_AND_RELEASES.md#the-nightly-channel).",
        "",
    ]
    output.mkdir(parents=True, exist_ok=True)
    (output / NOTES).write_text("\n".join(lines), encoding="utf-8")
    summary = {
        "commits": commits,
        "fragments": len(fragments),
        "contributors": people,
        "highlights": highlights,
    }
    (output / "changes.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return summary


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def published_names() -> list[str]:
    return sorted([name for _, name in PLATFORMS.values()] + [*INSTALLERS, NOTES, MANIFEST])


def write_manifest(data: dict, directory: Path, qualification: str, run: str, dry_run: bool) -> dict:
    missing = [name for _, name in PLATFORMS.values() if not (directory / name).is_file()]
    if missing:
        raise NightlyError(
            f"incomplete nightly: no {', '.join(missing)}. The channel publishes all six platforms or none; "
            "rerun the failed build jobs"
        )
    for name in (*INSTALLERS, NOTES, "changes.json"):
        if not (directory / name).is_file():
            raise NightlyError(f"{name} is missing from {directory}")
    changes = json.loads((directory / "changes.json").read_text(encoding="utf-8"))
    (directory / "changes.json").unlink()
    manifest = {
        **data,
        "channel": "nightly",
        "dry_run": dry_run,
        "profile": "release, LTO off",
        "qualification": qualification or "none",
        "workflow_run": run or "local",
        "signature_status": "unsigned: nightlies are not signed",
        "signature_asset": SIGNATURE,
        "provenance_status": "not attested: nightlies carry no build attestation",
        "changes": changes,
        "artifacts": [
            {
                "platform": platform,
                "target": target,
                "name": name,
                "sha256": sha256(directory / name),
                "size": (directory / name).stat().st_size,
            }
            for platform, (target, name) in PLATFORMS.items()
        ],
    }
    (directory / MANIFEST).write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    sums = "".join(f"{sha256(directory / name)}  {name}\n" for name in published_names())
    (directory / CHECKSUMS).write_text(sums, encoding="utf-8")
    return manifest


def verify(directory: Path, binary_version: str | None = None) -> dict:
    manifest = json.loads((directory / MANIFEST).read_text(encoding="utf-8"))
    check_identity(manifest)
    expected = {*published_names(), CHECKSUMS}
    found = {path.name for path in directory.iterdir()}
    if found - {SIGNATURE} != expected:
        raise NightlyError(
            f"unexpected inventory: missing {sorted(expected - found) or 'none'}, extra {sorted(found - expected - {SIGNATURE}) or 'none'}"
        )
    sums = {}
    for line in (directory / CHECKSUMS).read_text(encoding="utf-8").splitlines():
        digest, _, name = line.partition("  ")
        sums[name] = digest
    if sorted(sums) != published_names():
        raise NightlyError(f"{CHECKSUMS} does not list exactly the published files")
    for name, digest in sums.items():
        if sha256(directory / name) != digest:
            raise NightlyError(f"{name} does not match {CHECKSUMS}")
    listed = {(a["platform"], a["target"], a["name"]) for a in manifest["artifacts"]}
    if listed != {(platform, *entry) for platform, entry in PLATFORMS.items()} or len(manifest["artifacts"]) != len(PLATFORMS):
        raise NightlyError(f"{MANIFEST} does not list exactly the six platforms")
    for artifact in manifest["artifacts"]:
        path = directory / artifact["name"]
        if artifact["sha256"] != sums[artifact["name"]] or artifact["size"] != path.stat().st_size:
            raise NightlyError(f"{MANIFEST} disagrees with {artifact['name']}")
    if binary_version is not None:
        want = f"codewhale {manifest['version']} ({manifest['commit'][:12]})"
        if binary_version.strip() != want:
            raise NightlyError(f"the binary reports {binary_version.strip()!r}, not {want!r}")
    return manifest


def publish_plan(directory: Path, accepted: str, allow_unsigned: bool = False) -> tuple[list[str], list[str]]:
    manifest = verify(directory)
    blocked = []
    if manifest["dry_run"]:
        blocked.append("this is a dry run")
    if not manifest["qualification"].startswith("https://"):
        blocked.append("the commit has no green full CI receipt")
    if not accepted.startswith("https://"):
        blocked.append("no run is named whose install acceptance passed (--accepted URL)")
    if not (directory / SIGNATURE).is_file() and not allow_unsigned:
        blocked.append(f"{SIGNATURE} is absent; signing needs approval")
    files = [str(directory / name) for name in [*published_names(), CHECKSUMS]]
    if (directory / SIGNATURE).is_file():
        files.append(str(directory / SIGNATURE))
    command = [
        "gh", "release", "create", manifest["tag"], "--repo", REPO, "--target", manifest["commit"],
        "--prerelease", "--latest=false", "--title", f"Nightly {manifest['version']}",
        "--notes-file", str(directory / NOTES), *files,
    ]
    return blocked, [shlex.join(command)]


def prune(releases: list[dict], keep: int) -> list[str]:
    if keep < 1:
        raise NightlyError("--keep must be at least 1")
    nightlies = [r for r in releases if TAG_RE.match(r["tagName"]) and r.get("isPrerelease") is True and not r.get("isDraft")]
    nightlies.sort(key=lambda r: (TAG_RE.match(r["tagName"]).group(1), r.get("createdAt", "")), reverse=True)
    return [
        shlex.join(["gh", "release", "delete", r["tagName"], "--repo", REPO, "--cleanup-tag", "--yes"])
        for r in nightlies[keep:]
    ]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("plan")
    p.add_argument("--sha", default="HEAD")
    p.add_argument("--date", default=dt.datetime.now(dt.timezone.utc).strftime("%Y%m%d"))
    p.add_argument("--output", type=Path, required=True)
    p = sub.add_parser("changelog")
    p.add_argument("--plan", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p = sub.add_parser("manifest")
    p.add_argument("--plan", type=Path, required=True)
    p.add_argument("--dir", type=Path, required=True)
    p.add_argument("--qualification", default="")
    p.add_argument("--run", default="")
    p.add_argument("--dry-run", action="store_true")
    p = sub.add_parser("verify")
    p.add_argument("--dir", type=Path, required=True)
    p.add_argument("--binary-version")
    p = sub.add_parser("publish-plan")
    p.add_argument("--dir", type=Path, required=True)
    p.add_argument("--accepted", default="", help="URL of the run whose acceptance jobs passed for this set")
    p.add_argument("--allow-unsigned", action="store_true", help="publishing an unsigned set has been approved")
    p.add_argument("--command-file", type=Path, help="write the command here, only when nothing blocks it")
    p = sub.add_parser("prune")
    p.add_argument("--releases", type=Path, required=True)
    p.add_argument("--keep", type=int, default=14)
    args = parser.parse_args(argv)
    try:
        if args.command == "plan":
            data = plan(args.sha, args.date)
            args.output.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
            print(json.dumps(data, indent=2))
        elif args.command == "changelog":
            summary = write_changelog(read_plan(args.plan), args.output)
            print(f"{summary['fragments']} changes, {summary['commits']} commits, {len(summary['contributors'])} contributors")
        elif args.command == "manifest":
            manifest = write_manifest(read_plan(args.plan), args.dir, args.qualification, args.run, args.dry_run)
            verify(args.dir)
            print(f"{manifest['build']}: {len(manifest['artifacts'])} platforms, {manifest['signature_status']}")
        elif args.command == "verify":
            print(f"verified {verify(args.dir, args.binary_version)['build']}")
        elif args.command == "publish-plan":
            blocked, commands = publish_plan(args.dir, args.accepted, args.allow_unsigned)
            if args.command_file and not blocked:
                args.command_file.write_text("\n".join(commands) + "\n", encoding="utf-8")
            print("This step published nothing. The command that publishes this set is:")
            print("\n".join(commands))
            for reason in blocked:
                print(f"BLOCKED: {reason}")
            return 1 if blocked else 0
        else:
            commands = prune(json.loads(args.releases.read_text(encoding="utf-8")), args.keep)
            print("\n".join(commands) if commands else "# Nothing to prune.")
    except (NightlyError, OSError, ValueError, KeyError) as error:
        print(f"nightly: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
