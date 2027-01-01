#!/usr/bin/env python3
"""Run the terminal acceptance suite against one codewhale binary.

usage: terminal-acceptance.py {fast,extended} [--bin PATH] [--results FILE]
                              [--threads N] [FILTER ...]

The binary comes from --bin or QA_TUI_BIN. Exit status is 0 only when every
selected case passed and at least one ran.
"""

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PACKAGE = "codewhale-terminal-acceptance"
CASE = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)$")


def build(tier):
    command = ["cargo", "test", "-p", PACKAGE, "--test", tier, "--locked", "--no-run",
               "--message-format", "json-render-diagnostics"]
    result = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    if result.returncode:
        sys.exit(result.returncode)
    for line in result.stdout.splitlines():
        message = json.loads(line)
        if message.get("target", {}).get("name") == tier and message.get("executable"):
            return message["executable"]
    sys.exit(f"cargo built no {tier} test executable")


def remove_tree(path):
    for directory, _, _ in os.walk(path):
        os.chmod(directory, 0o700)
    shutil.rmtree(path, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("tier", choices=("fast", "extended"))
    parser.add_argument("--bin", default=os.environ.get("QA_TUI_BIN"))
    parser.add_argument("--results", type=Path)
    parser.add_argument("--diagnostics", type=Path)
    parser.add_argument("--threads", type=int, default=4)
    parser.add_argument("filters", nargs="*")
    options = parser.parse_intermixed_args()
    if options.threads < 1:
        parser.error("--threads must be positive")
    if not options.bin:
        parser.error("name the codewhale binary with --bin or QA_TUI_BIN")
    binary = Path(options.bin).resolve()
    if not os.access(binary, os.X_OK):
        parser.error(f"{binary} is not an executable file")

    suite = build(options.tier)
    scratch = tempfile.mkdtemp(prefix="cw-term-")
    environment = {**os.environ, "QA_TUI_BIN": str(binary), "TMPDIR": scratch}
    if options.diagnostics:
        environment["QA_PTY_DIAGNOSTICS_DIR"] = str(options.diagnostics.resolve())
    else:
        environment.setdefault("QA_PTY_DIAGNOSTICS_DIR",
                               os.path.join(tempfile.gettempdir(), "codewhale-pty-failures"))
    version = subprocess.run([binary, "--version"], text=True, capture_output=True,
                             env={"HOME": scratch, "USERPROFILE": scratch, "TMPDIR": scratch,
                                  "PATH": os.defpath, "DO_NOT_TRACK": "1",
                                  "CODEWHALE_NO_UPDATE_CHECK": "1"},
                             timeout=30, check=True).stdout.strip()
    command = [suite, f"--test-threads={options.threads}", "--skip", "binary::tests",
               "--skip", "qa_harness::", *options.filters]
    print(f"{options.tier} against {binary} ({version})", flush=True)
    cases = {}
    started = time.monotonic()
    process = subprocess.Popen(command, cwd=ROOT / "tests/terminal-acceptance",
                               env=environment, stdout=subprocess.PIPE, text=True,
                               errors="replace", start_new_session=True)
    try:
        for line in process.stdout:
            print(line, end="", flush=True)
            match = CASE.match(line.rstrip())
            if match:
                cases[match[1]] = {"ok": "pass", "FAILED": "fail"}.get(match[2], match[2])
        status = process.wait()
    finally:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
        subprocess.run(["pkill", "-KILL", "-f", scratch], check=False)
        remove_tree(scratch)
    seconds = round(time.monotonic() - started, 1)
    counts = {state: list(cases.values()).count(state) for state in ("pass", "fail")}
    print(f"{counts['pass']} passed, {counts['fail']} failed in {seconds} s")
    if options.results:
        options.results.parent.mkdir(parents=True, exist_ok=True)
        options.results.write_text(json.dumps(
            {"tier": options.tier, "binary": str(binary), "version": version,
             "seconds": seconds, **counts, "cases": dict(sorted(cases.items()))},
            indent=2) + "\n")
    if not cases:
        print("no case matched", file=sys.stderr)
        return 1
    return status


if __name__ == "__main__":
    sys.exit(main())
