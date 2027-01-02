#!/usr/bin/env python3
"""Hermetic tests for the nightly channel tooling. No network, no compiler."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NEEDED = (
    "scripts/release/nightly.py",
    "scripts/release/nightly-decide.sh",
    "scripts/release/require-full-ci-receipt.sh",
    "scripts/release/compile-changelog.py",
    "scripts/release/install-nightly.sh",
    "scripts/release/install-nightly.ps1",
    "scripts/release/nightly-acceptance.sh",
    "scripts/check-contributor-credit.py",
)
ASSETS = (
    "codewhale-linux-x64", "codewhale-linux-arm64", "codewhale-macos-x64",
    "codewhale-macos-arm64", "codewhale-windows-x64.exe", "codewhale-windows-arm64.exe",
)


def fragment(body: str, extra: str = "") -> str:
    return f"---\nsection: Fixed\n{extra}---\n{body}\n"


class Repo:
    def __init__(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name) / "repo"
        for name in NEEDED:
            target = self.root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, target)
        (self.root / "changes").mkdir()
        (self.root / ".github").mkdir()
        (self.root / ".github/AUTHOR_MAP").write_text("")
        locales = self.root / "crates/localization/locales"
        locales.mkdir(parents=True)
        for locale in ("en", "zh-Hans"):
            (locales / f"{locale}.json").write_text("{}")
        self.version("1.2.3")
        self.git("init", "-q", "-b", "main")
        self.write("changes/old.md", fragment("Old fix."))
        self.commit("Release")
        self.git("tag", "v1.2.3")

    def close(self) -> None:
        self.temp.cleanup()

    def write(self, name: str, text: str) -> None:
        (self.root / name).write_text(text, encoding="utf-8")

    def version(self, value: str) -> None:
        self.write("Cargo.toml", f'[workspace.package]\nversion = "{value}"\n')

    def git(self, *args: str, author: str = "Ada <1+ada@users.noreply.github.com>") -> str:
        name, email = author[:-1].split(" <")
        env = {
            **os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_AUTHOR_NAME": name, "GIT_AUTHOR_EMAIL": email,
            "GIT_COMMITTER_NAME": name, "GIT_COMMITTER_EMAIL": email,
        }
        return subprocess.run(["git", *args], cwd=self.root, env=env, check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, message: str, **kwargs) -> str:
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", message, **kwargs)
        return self.git("rev-parse", "HEAD")

    def nightly(self, *args) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, "-B", str(self.root / "scripts/release/nightly.py"), *map(str, args)],
            capture_output=True, text=True,
        )

    def plan(self, *args) -> dict:
        path = Path(self.temp.name) / "plan.json"
        done = self.nightly("plan", "--date", "20270101", "--output", path, *args)
        assert done.returncode == 0, done.stderr
        return json.loads(path.read_text())

    def assemble(self, plan: dict, *flags) -> Path:
        output = Path(self.temp.name) / "set"
        shutil.rmtree(output, ignore_errors=True)
        path = Path(self.temp.name) / "plan.json"
        done = self.nightly("changelog", "--plan", path, "--output", output)
        assert done.returncode == 0, done.stderr
        stand_in = (
            "#!/bin/sh\ncase \"$1\" in\n"
            f"--version) echo 'codewhale {plan['version']} ({plan['commit'][:12]})' ;;\n"
            "update) echo 'update it with `codewhale-nightly update`' ;;\nesac\n"
        )
        for name in ASSETS:
            (output / name).write_text(stand_in)
        for name in ("install-nightly.sh", "install-nightly.ps1"):
            shutil.copyfile(self.root / "scripts/release" / name, output / name)
        done = self.nightly("manifest", "--plan", path, "--dir", output, *flags)
        assert done.returncode == 0, done.stderr
        return output


class NightlyTests(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = Repo()
        self.addCleanup(self.repo.close)

    def test_version_follows_the_next_unreleased_version(self) -> None:
        sha = self.repo.commit("Work after the release")
        plan = self.repo.plan()
        self.assertEqual(plan["version"], "1.2.4-nightly.20270101")
        self.assertEqual(plan["build"], f"1.2.4-nightly.20270101+{sha[:12]}")
        self.assertEqual(plan["tag"], f"nightly-20270101-{sha[:12]}")
        self.assertEqual(plan["since"], "v1.2.3")
        self.assertEqual(plan["commit"], sha)
        self.assertFalse(plan["tag"].startswith("v"), "a v* tag would start release.yml")
        self.repo.version("1.3.0")
        self.repo.commit("Prepare 1.3.0")
        self.assertEqual(self.repo.plan()["version"], "1.3.0-nightly.20270101")
        self.assertEqual(self.repo.git("status", "--porcelain"), "", "planning must not edit the tree")

    def test_plan_rejects_bad_input(self) -> None:
        for args in (("--date", "2027-01-01"), ("--date", "20271301"), ("--sha", "no-such-ref")):
            done = self.repo.nightly("plan", "--output", os.devnull, *args)
            self.assertEqual(done.returncode, 1, args)

    def test_changelog_covers_only_the_range_since_the_last_nightly(self) -> None:
        self.repo.write("changes/one.md", fragment("First new fix.", "credit: @reporter\n"))
        self.repo.commit("One", author="Grace <2+grace@users.noreply.github.com>")
        self.repo.git("tag", "nightly-20261231-" + self.repo.git("rev-parse", "HEAD")[:12])
        self.repo.write("changes/two.md", fragment(
            "Second new fix.",
            "issues: #7\ncredit: @helper\nhighlight: Faster start\nhighlight.zh-Hans: 启动更快\n",
        ))
        self.repo.commit(
            "Two\n\nCo-authored-by: Lin <3+lin@users.noreply.github.com>\nCo-Authored-By: Claude <noreply@anthropic.com>"
        )
        plan = self.repo.plan()
        self.assertTrue(plan["since"].startswith("nightly-20261231-"))
        notes = (self.repo.assemble(plan) / "NIGHTLY.md").read_text(encoding="utf-8")
        self.assertIn("Second new fix. Thanks [@helper]", notes)
        self.assertNotIn("First new fix", notes)
        self.assertNotIn("Old fix", notes)
        self.assertIn("## Highlights\n\n- Faster start", notes)
        self.assertIn("## Highlights (zh-Hans)\n\n- 启动更快", notes)
        thanks = notes.split("## Contributors", 1)[1].split("## Install", 1)[0]
        for name in ("ada", "helper", "lin"):
            self.assertIn(f"[{name}](https://github.com/{name})", thanks)
        for name in ("grace", "reporter", "Claude"):
            self.assertNotIn(name, thanks)

    def test_stable_release_preserves_new_fragments_only(self) -> None:
        self.repo.write("changes/dropped.md", fragment("Dropped before release."))
        self.repo.write("changes/new.md", fragment("Recovered fix.", "credit: @helper\nhighlight: Recovered highlight\n"))
        withdrawn = fragment("Recovered fix.", "credit: @helper\nhighlight: Withdrawn feature\n")
        self.repo.write("changes/withdrawn.md", withdrawn.replace("section: Fixed", "section: Added"))
        self.repo.commit("Add pending changes")
        self.repo.git("rm", "changes/withdrawn.md", "changes/dropped.md", "changes/old.md", "changes/new.md")
        section = "## [1.2.4] - 2027-01-01\n\n### Fixed\n\n- Recovered fix. Thanks [@helper](https://github.com/helper).\n"
        self.repo.write("CHANGELOG.md", section)
        self.repo.commit("Fold changes and withdraw a pending fragment")
        (self.repo.root / "changes").mkdir(exist_ok=True)
        self.repo.write("changes/second.md", fragment("Second fold.", "highlight: An extra fix\n"))
        self.repo.commit("Prepare an extra change")
        self.repo.git("rm", "changes/second.md")
        self.repo.write("CHANGELOG.md", section + "- Second fold.\n")
        self.repo.commit("Add to the existing release heading")
        (self.repo.root / "changes").mkdir(exist_ok=True)
        self.repo.write("changes/new.md", fragment("Later fix."))
        self.repo.commit("Reuse a fragment path")
        notes = (self.repo.assemble(self.repo.plan()) / "NIGHTLY.md").read_text(encoding="utf-8")
        self.assertIn("Recovered fix. Thanks [@helper]", notes)
        self.assertIn("Recovered highlight", notes)
        self.assertNotIn("Withdrawn feature", notes)
        self.assertEqual(notes.count("Recovered fix."), 1)
        self.assertIn("Second fold.", notes)
        self.assertIn("An extra fix", notes)
        self.assertIn("Later fix.", notes)
        self.assertNotIn("Old fix.", notes)
        self.assertNotIn("Dropped before release.", notes)

    def test_a_rebuild_of_a_tagged_nightly_compares_with_the_one_before(self) -> None:
        sha = self.repo.commit("Work")
        self.repo.git("tag", f"nightly-20270101-{sha[:12]}")
        self.assertEqual(self.repo.plan()["since"], "v1.2.3")

    def test_manifest_requires_every_platform_and_verify_catches_tampering(self) -> None:
        self.repo.commit("Work")
        plan = self.repo.plan()
        output = self.repo.assemble(plan, "--qualification", "https://example.invalid/run")
        manifest = json.loads((output / "nightly.json").read_text())
        self.assertEqual(len(manifest["artifacts"]), 6)
        self.assertTrue(manifest["signature_status"].startswith("unsigned"))
        version = f"codewhale {plan['version']} ({plan['commit'][:12]})"
        self.assertEqual(self.repo.nightly("verify", "--dir", output, "--binary-version", version).returncode, 0)
        self.assertEqual(self.repo.nightly("verify", "--dir", output, "--binary-version", "codewhale 1.2.3 (dev)").returncode, 1)
        (output / "extra").write_text("x")
        self.assertIn("extra ['extra']", self.repo.nightly("verify", "--dir", output).stderr)
        (output / "extra").unlink()
        (output / "codewhale-macos-x64").write_text("tampered")
        self.assertIn("does not match", self.repo.nightly("verify", "--dir", output).stderr)
        (output / "codewhale-macos-x64").unlink()
        done = self.repo.nightly("manifest", "--plan", Path(self.repo.temp.name) / "plan.json", "--dir", output)
        self.assertEqual(done.returncode, 1)
        self.assertIn("all six platforms or none", done.stderr)

    def test_publish_plan_prints_one_prerelease_command_and_stays_blocked(self) -> None:
        self.repo.commit("Work")
        plan = self.repo.plan()
        done = self.repo.nightly("publish-plan", "--dir", self.repo.assemble(plan, "--dry-run"))
        self.assertEqual(done.returncode, 1)
        self.assertIn(f"gh release create {plan['tag']} ", done.stdout)
        self.assertIn("--prerelease --latest=false", done.stdout)
        for reason in ("dry run", "no green full CI receipt", "signing needs approval", "install acceptance"):
            self.assertIn(reason, done.stdout)
        output = self.repo.assemble(plan, "--qualification", "https://example.invalid/run")
        (output / "codewhale-artifacts-sha256.txt.sig").write_text("signature")
        self.assertIn("BLOCKED: no run is named", self.repo.nightly("publish-plan", "--dir", output).stdout)
        done = self.repo.nightly("publish-plan", "--dir", output, "--accepted", "https://example.invalid/run")
        self.assertEqual((done.returncode, "BLOCKED" in done.stdout), (0, False), done.stdout)

    def test_an_approved_unsigned_set_writes_its_command_only_when_unblocked(self) -> None:
        self.repo.commit("Work")
        plan = self.repo.plan()
        command = Path(self.repo.temp.name) / "publish.sh"
        accepted = ("--accepted", "https://example.invalid/run", "--allow-unsigned", "--command-file", command)
        output = self.repo.assemble(plan)
        self.assertEqual(self.repo.nightly("publish-plan", "--dir", output, *accepted).returncode, 1)
        self.assertFalse(command.exists(), "a blocked set must leave nothing to run")
        output = self.repo.assemble(plan, "--qualification", "https://example.invalid/run")
        done = self.repo.nightly("publish-plan", "--dir", output, *accepted)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        written = command.read_text(encoding="utf-8")
        self.assertIn(f"gh release create {plan['tag']} ", written)
        self.assertIn(f"--target {plan['commit']} --prerelease --latest=false", written)
        self.assertNotIn(".sig", written)
        notes = (output / "NIGHTLY.md").read_text(encoding="utf-8")
        self.assertIn("unsigned pre-release, not a stable version", notes)
        self.assertIn(f"--version {plan['tag']} --allow-unsigned", notes)

    def test_prune_keeps_the_newest_and_never_names_a_stable_release(self) -> None:
        releases = [{"tagName": f"nightly-202701{day:02d}-{'a' * 12}", "isPrerelease": True} for day in range(1, 5)]
        releases += [
            {"tagName": "v1.2.3", "isPrerelease": False},
            {"tagName": "v1.3.0-beta.1", "isPrerelease": True},
            {"tagName": "nightly-20200101-" + "b" * 12, "isPrerelease": False},
            {"tagName": "nightly-20200102-" + "c" * 12, "isPrerelease": True, "isDraft": True},
        ]
        path = Path(self.repo.temp.name) / "releases.json"
        path.write_text(json.dumps(releases))
        out = self.repo.nightly("prune", "--releases", path, "--keep", "3").stdout.splitlines()
        self.assertEqual(len(out), 1)
        self.assertIn("nightly-20270101-", out[0])
        self.assertEqual(self.repo.nightly("prune", "--releases", path, "--keep", "0").returncode, 1)
        self.assertEqual(self.repo.nightly("prune", "--releases", path, "--keep", "4").stdout, "# Nothing to prune.\n")

    def decide(self, head: str, **env):
        fake = Path(self.repo.temp.name) / "gh"
        fake.write_text(
            "#!/usr/bin/env bash\n"
            "case \"$2\" in\n"
            "*ci.yml/runs*) sha=\"${2#*head_sha=}\"; sha=\"${sha%%&*}\"; [[ \"$CI\" == green || \" $GREEN \" == *\" $sha \"* ]] "
            "&& printf '5\\tsuccess\\thttps://x.invalid/ci/5\\n'; exit 0 ;;\n"
            "*runs/5/jobs*) echo full ;;\n"
            "*nightly.yml/runs*) [[ \"$RUNS\" == error ]] && exit 1; [[ \"$RUNS\" == yes ]] && printf '9\\thttps://x.invalid/nightly/9\\n'; exit 0 ;;\n"
            "*runs/9/artifacts*) [[ -z \"$BUILT\" ]] || echo \"codewhale-nightly-1.2.4-nightly.20270101-${BUILT:0:12}\" ;;\n"
            "*/releases?*) [[ \"$RELEASES\" == error ]] && exit 1; [[ -z \"$RELEASES\" ]] || printf '%s\\thttps://x.invalid/release\\n' \"${RELEASES:0:12}\" ;;\n"
            "*) echo unexpected \"$2\" >&2; exit 1 ;;\n"
            "esac\n"
        )
        fake.chmod(0o755)
        done = subprocess.run(
            ["bash", str(self.repo.root / "scripts/release/nightly-decide.sh"), "o/r", head],
            cwd=self.repo.root,
            env={**os.environ, "NIGHTLY_GH": str(fake), "CI": "red", "GREEN": "", "RUNS": "no", "BUILT": "",
                 "RELEASES": "", **env},
            capture_output=True, text=True,
        )
        return done.returncode, dict(line.split("=", 1) for line in done.stdout.splitlines() if "=" in line)

    @unittest.skipIf(os.name == "nt", "the fake gh is a shell script")
    def test_decide_builds_only_qualified_commits_once(self) -> None:
        sha = "c" * 40
        code, result = self.decide(sha)
        self.assertEqual((code, result["decision"], result["qualification"]), (0, "skip", ""))
        self.assertIn("no green full CI run", result["reason"])
        code, result = self.decide(sha, CI="green")
        self.assertEqual((code, result["decision"], result["sha"], result["qualification"]),
                         (0, "build", sha, "https://x.invalid/ci/5"))
        self.assertEqual(self.decide(sha, CI="green", RUNS="yes", BUILT=sha)[1]["decision"], "skip")
        self.assertEqual(self.decide(sha, CI="green", RUNS="yes")[1]["decision"], "build", "a plan-only run is not a build")
        self.assertEqual(self.decide(sha, CI="green", RUNS="yes", BUILT=sha, NIGHTLY_REBUILD="true")[1]["decision"], "build")
        code, result = self.decide(sha, NIGHTLY_UNQUALIFIED="true")
        self.assertEqual((code, result["decision"], result["qualification"]), (0, "build", ""))
        self.assertEqual(self.decide(sha, CI="green", RUNS="error")[0], 1, "an unreadable API answer must not build")

    @unittest.skipIf(os.name == "nt", "the fake gh is a shell script")
    def test_a_published_channel_ignores_unpublished_builds(self) -> None:
        sha = "c" * 40
        publish = {"CI": "green", "NIGHTLY_CHANNEL": "publish"}
        self.assertEqual(self.decide(sha, RUNS="yes", BUILT=sha, **publish)[1]["decision"], "build")
        self.assertEqual(self.decide(sha, RELEASES=sha, **publish)[1]["decision"], "skip")
        self.assertEqual(self.decide(sha, RELEASES="error", **publish)[0], 1)

    @unittest.skipIf(os.name == "nt", "the fake gh is a shell script")
    def test_decide_walks_back_to_the_newest_green_commit_and_never_further_back(self) -> None:
        older = self.repo.commit("Older work")
        green = self.repo.commit("Green work")
        head = self.repo.commit("Unqualified head")
        walk = {"GREEN": f"{older} {green}", "NIGHTLY_SEARCH": "10", "NIGHTLY_CHANNEL": "publish"}
        result = self.decide(head, **walk)[1]
        self.assertEqual((result["decision"], result["sha"]), ("build", green))
        self.assertEqual(self.decide(head, **{**walk, "NIGHTLY_SEARCH": "1"})[1]["decision"], "skip")
        for published in (green, head):
            result = self.decide(head, RELEASES=published, **walk)[1]
            self.assertEqual((result["decision"], result["sha"]), ("skip", head), published)
        self.assertEqual(self.decide(head, RELEASES=older, **walk)[1]["sha"], green)
        (self.repo.root / ".github/workflows").mkdir()
        self.repo.write(".github/workflows/other.yml", "changed\n")
        edits_workflows = self.repo.commit("Edit a workflow")
        head = self.repo.commit("Unqualified head")
        walk["GREEN"] = f"{green} {edits_workflows}"
        self.assertEqual(self.decide(head, **walk)[1]["sha"], green, "the workflow token cannot tag that commit")
        self.assertEqual(self.decide(head, **{**walk, "NIGHTLY_CHANNEL": "artifact"})[1]["sha"], edits_workflows)
        self.assertEqual(self.decide(edits_workflows, **walk)[1]["sha"], edits_workflows, "a branch head can be tagged")
        self.repo.write("scripts/release/nightly.py", "changed\n")
        newer = self.repo.commit("Change the nightly tooling")
        result = self.decide(newer, **walk)[1]
        self.assertEqual(result["decision"], "skip", "an older commit would run older scripts")
        self.assertIn("among the 1 newest eligible commits", result["reason"])

    @unittest.skipIf(os.name == "nt", "the shell installer is for macOS and Linux")
    def test_installer_acceptance_with_a_stand_in_binary(self) -> None:
        self.repo.commit("Work")
        output = self.repo.assemble(self.repo.plan())
        done = subprocess.run(
            ["bash", str(self.repo.root / "scripts/release/nightly-acceptance.sh"), str(output)],
            capture_output=True, text=True,
        )
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("nightly acceptance passed", done.stdout)

    @unittest.skipIf(os.name == "nt", "the shell installer is for macOS and Linux")
    def test_installer_finds_the_newest_published_nightly(self) -> None:
        self.repo.commit("Work")
        plan = self.repo.plan()
        output = self.repo.assemble(plan)
        base = Path(self.repo.temp.name)
        listing = base / "releases.json"
        tools = base / "tools"
        tools.mkdir()
        (tools / "curl").write_text(
            "#!/usr/bin/env bash\nout=; while [[ $# -gt 1 ]]; do [[ $1 == -o ]] && { out=$2; shift; }; shift; done\n"
            f"case \"$1\" in https://api.github.com/*) cat {listing} ;;\n"
            f"*/releases/download/{plan['tag']}/*) cp {output}/\"${{1##*/}}\" \"$out\" ;;\n*) exit 22 ;; esac\n"
        )
        (tools / "curl").chmod(0o755)
        home = base / "home"
        home.mkdir()
        env = {"HOME": str(home), "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}"}

        def install():
            return subprocess.run(
                ["bash", str(self.repo.root / "scripts/release/install-nightly.sh"), "--allow-unsigned"],
                env=env, capture_output=True, text=True,
            )

        listing.write_text(json.dumps([{"tag_name": "v1.2.3"}]))
        self.assertIn("no nightly has been published yet", install().stderr)
        listing.write_text(json.dumps(
            [
                {"tag_name": "v1.2.3", "created_at": "2027-01-02T00:00:00Z"},
                {"tag_name": "nightly-20261230-" + "a" * 12, "created_at": "2027-01-03T00:00:00Z"},
                {"tag_name": "nightly-20270101-" + "f" * 12, "created_at": "2027-01-01T01:00:00Z"},
                {"tag_name": plan["tag"], "created_at": "2027-01-01T02:00:00Z", "assets": [{"created_at": "2027-01-09T00:00:00Z"}]},
                {"tag_name": "nightly-20270101-" + "0" * 12, "created_at": "2027-01-01T00:30:00Z"},
            ]
        ))
        done = install()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(f"Installed {plan['build']}", done.stdout)
        self.assertNotIn("older", done.stderr)
        installed = home / ".codewhale-nightly/current/nightly.json"
        newer = json.loads(installed.read_text())
        newer["source_date_epoch"] += 60
        installed.write_text(json.dumps(newer, indent=2))
        (home / ".codewhale-nightly/current").unlink()
        (home / ".codewhale-nightly/versions" / plan["build"]).rename(home / ".codewhale-nightly/versions/newer")
        (home / ".codewhale-nightly/current").symlink_to("versions/newer")
        self.assertIn("is older than the installed newer", install().stderr)
        self.repo.assemble(plan, "--dry-run")
        shutil.rmtree(home / ".codewhale-nightly")
        self.assertIn("is a dry run, not a published nightly", install().stderr)


if __name__ == "__main__":
    unittest.main()
