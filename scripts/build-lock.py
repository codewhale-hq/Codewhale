#!/usr/bin/env python3
"""Run one command while holding one of this machine's Codewhale build slots.

    scripts/build-lock.py <lock-file> -- <command> [args...]

Several agents share one checkout and one machine. Cargo's own lock is per
target directory, so builds into different target dirs still run concurrently
and can exhaust memory. This holds an exclusive flock on one of
CODEWHALE_BUILD_SLOTS lock files (default 2: `<lock-file>`, `<lock-file>.1`,
...) under the persistent cache root for the lifetime of the command, and says
who holds every slot while waiting. Slot 0 is `<lock-file>` itself, so an older
single-slot copy of this script still excludes the build in that slot.

The command runs as a child, never via exec: a daemon it spawns (an sccache
server, say) must not inherit the descriptor and pin the lock after the build
exits. Nested invocations see CODEWHALE_BUILD_LOCK_HELD and run unlocked.

Known limitation: advisory only. Cargo started outside scripts/dev-cargo.sh
does not take the lock, and on a platform without fcntl (Windows) the
command runs unlocked after a warning.
"""

import os
import signal
import subprocess
import sys
import tempfile
import time


META_ONLY_VALUE_FLAGS = {"--manifest-path"}
META_BUILD_VALUE_FLAGS = {"-Z"}
META_BUILD_RUN_VALUE_FLAGS = {"--config"}
META_BUILD_BOOL_FLAGS = {"--frozen", "--locked", "--offline"}
BUILD_ONLY_VALUE_FLAGS = {
    "-p",
    "--package",
    "--exclude",
    "--bin",
    "--example",
    "--test",
    "--bench",
    "-F",
    "--features",
    "--build-jobs",
    "--cargo-profile",
    "--target",
    "--target-dir",
}
BUILD_ONLY_BOOL_FLAGS = {
    "--workspace",
    "--all",
    "--lib",
    "--bins",
    "--examples",
    "--tests",
    "--benches",
    "--all-targets",
    "--all-features",
    "--no-default-features",
    "-r",
    "--release",
    "--cargo-quiet",
    "--cargo-verbose",
    "--ignore-rust-version",
    "--future-incompat-report",
}
BUILD_RUN_VALUE_FLAGS = {
    "-P",
    "--profile",
    "--config-file",
    "--user-config-file",
    "--tool-config-file",
    "--color",
}
BUILD_RUN_BOOL_FLAGS = {"--no-pager", "-v", "--verbose"}
RUN_ONLY_VALUE_FLAGS = {
    "-E",
    "--filterset",
    "--run-ignored",
    "--partition",
    "--platform-filter",
    "-j",
    "--test-threads",
    "--jobs",
    "--retries",
    "--flaky-result",
    "--status-level",
    "--final-status-level",
    "--failure-output",
    "--success-output",
    "--max-fail",
    "--message-format",
    "--message-format-version",
    "--no-tests",
    "--show-progress",
    "--workspace-remap",
    "--target-dir-remap",
    "--build-dir-remap",
}
RUN_ONLY_BOOL_FLAGS = {
    "--ignore-default-filter",
    "--fail-fast",
    "--no-fail-fast",
    "--no-capture",
    "--nocapture",
    "--hide-progress-bar",
}
REUSE_FLAGS = {"--archive-file", "--binaries-metadata", "--cargo-metadata"}
SHORT_VALUE_FLAGS = {"-p", "-F", "-P", "-E", "-j", "-Z"}


def run_child(command, env=None, stdout=None) -> int:
    use_pgrp = os.name == "posix"
    child = subprocess.Popen(
        command,
        env=env,
        stdout=stdout,
        start_new_session=use_pgrp,
    )
    previous = {}

    def forward_signal(signum, _frame):
        try:
            if use_pgrp:
                os.killpg(child.pid, signum)
            else:
                child.send_signal(signum)
        except ProcessLookupError:
            pass

    signals = [signal.SIGTERM, signal.SIGINT]
    if hasattr(signal, "SIGHUP"):
        signals.append(signal.SIGHUP)
    for forwarded in signals:
        previous[forwarded] = signal.signal(forwarded, forward_signal)
    try:
        status = child.wait()
    finally:
        for forwarded, handler in previous.items():
            signal.signal(forwarded, handler)
    return 128 - status if status < 0 else status


def acquire_lock(lock_path: str, command: list[str]):
    try:
        import fcntl
    except ImportError:
        print(
            "build-lock: fcntl unavailable; running without the machine build lock",
            file=sys.stderr,
        )
        return None

    try:
        slots = max(1, int(os.environ.get("CODEWHALE_BUILD_SLOTS", "2")))
    except ValueError:
        print("build-lock: CODEWHALE_BUILD_SLOTS must be a positive integer", file=sys.stderr)
        sys.exit(2)
    os.makedirs(os.path.dirname(lock_path) or ".", exist_ok=True)
    fds = [
        os.open(lock_path if slot == 0 else f"{lock_path}.{slot}", os.O_RDWR | os.O_CREAT, 0o600)
        for slot in range(slots)
    ]

    def try_slots():
        for slot_fd in fds:
            try:
                fcntl.flock(slot_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return slot_fd
            except BlockingIOError:
                continue
        return None

    fd = try_slots()
    if fd is None:
        holders = "; ".join(
            os.pread(slot_fd, 512, 0).decode(errors="replace").strip() or "holder unknown"
            for slot_fd in fds
        )
        print(
            f"build-lock: all {slots} build slots are busy ({holders}); "
            "set CODEWHALE_BUILD_LOCK=0 to skip",
            file=sys.stderr,
            flush=True,
        )
        started = time.monotonic()
        if slots == 1:
            fd = fds[0]
            fcntl.flock(fd, fcntl.LOCK_EX)
        else:
            while fd is None:
                time.sleep(1)
                fd = try_slots()
        print(
            f"build-lock: acquired after {time.monotonic() - started:.0f}s",
            file=sys.stderr,
            flush=True,
        )
    for slot_fd in fds:
        if slot_fd != fd:
            os.close(slot_fd)
    os.ftruncate(fd, 0)
    summary = " ".join(command[:5])
    os.pwrite(fd, f"pid {os.getpid()} in {os.getcwd()}: {summary}\n".encode(), 0)
    return fd


def insert_no_run(command: list[str]) -> list[str]:
    if "--" in command:
        idx = command.index("--")
        return command[:idx] + ["--no-run"] + command[idx:]
    return command + ["--no-run"]


def split_nextest_run_args(command: list[str]):
    if len(command) < 3:
        return ("fallback", None)
    cargo_bin = command[0]
    idx = 1
    toolchain = []
    if idx < len(command) and command[idx].startswith("+"):
        toolchain = [command[idx]]
        idx += 1
    if idx + 1 >= len(command) or command[idx] != "nextest" or command[idx + 1] not in ("run", "r"):
        return ("fallback", None)
    subcmd = command[idx + 1]
    rest = command[idx + 2 :]

    meta_args = []
    build_args = []
    run_args = []

    i = 0
    while i < len(rest):
        arg = rest[i]
        if arg == "--":
            run_args.extend(rest[i:])
            break
        if not arg.startswith("-") or arg == "-":
            run_args.append(arg)
            i += 1
            continue

        if "=" in arg:
            flag, value = arg.split("=", 1)
            pair = [arg]
            if flag in REUSE_FLAGS:
                return ("reuse", None)
            if flag == "--timings":
                build_args.append(arg)
                i += 1
                continue
            if flag in META_ONLY_VALUE_FLAGS:
                meta_args.extend(pair)
            elif flag in META_BUILD_VALUE_FLAGS:
                meta_args.extend(pair)
                build_args.extend(pair)
            elif flag in META_BUILD_RUN_VALUE_FLAGS:
                meta_args.extend(pair)
                build_args.extend(pair)
                run_args.extend(pair)
            elif flag in BUILD_ONLY_VALUE_FLAGS:
                build_args.extend(pair)
            elif flag in BUILD_RUN_VALUE_FLAGS:
                build_args.extend(pair)
                run_args.extend(pair)
            elif flag in RUN_ONLY_VALUE_FLAGS:
                run_args.extend(pair)
            else:
                return ("fallback", None)
            i += 1
            continue

        if arg in REUSE_FLAGS:
            return ("reuse", None)
        if arg == "--timings":
            build_args.append(arg)
            i += 1
            continue
        if arg in META_BUILD_BOOL_FLAGS:
            meta_args.append(arg)
            build_args.append(arg)
            i += 1
            continue
        if arg in BUILD_ONLY_BOOL_FLAGS:
            build_args.append(arg)
            i += 1
            continue
        if arg in BUILD_RUN_BOOL_FLAGS:
            build_args.append(arg)
            run_args.append(arg)
            i += 1
            continue
        if arg in RUN_ONLY_BOOL_FLAGS:
            run_args.append(arg)
            i += 1
            continue

        short_attached = None
        if len(arg) > 2 and arg[:2] in SHORT_VALUE_FLAGS:
            short_attached = arg[:2]

        flag = short_attached or arg
        if short_attached is not None:
            pair = [arg]
            step = 1
        elif (
            flag in META_ONLY_VALUE_FLAGS
            or flag in META_BUILD_VALUE_FLAGS
            or flag in META_BUILD_RUN_VALUE_FLAGS
            or flag in BUILD_ONLY_VALUE_FLAGS
            or flag in BUILD_RUN_VALUE_FLAGS
            or flag in RUN_ONLY_VALUE_FLAGS
        ):
            if i + 1 >= len(rest):
                return ("fallback", None)
            pair = [arg, rest[i + 1]]
            step = 2
        else:
            return ("fallback", None)

        if flag in META_ONLY_VALUE_FLAGS:
            meta_args.extend(pair)
        elif flag in META_BUILD_VALUE_FLAGS:
            meta_args.extend(pair)
            build_args.extend(pair)
        elif flag in META_BUILD_RUN_VALUE_FLAGS:
            meta_args.extend(pair)
            build_args.extend(pair)
            run_args.extend(pair)
        elif flag in BUILD_ONLY_VALUE_FLAGS:
            build_args.extend(pair)
        elif flag in BUILD_RUN_VALUE_FLAGS:
            build_args.extend(pair)
            run_args.extend(pair)
        elif flag in RUN_ONLY_VALUE_FLAGS:
            run_args.extend(pair)
        i += step

    return ("split", (cargo_bin, toolchain, subcmd, meta_args, build_args, run_args))


def run_nextest_split(lock_path: str, command: list[str]) -> int:
    kind, parts = split_nextest_run_args(command)
    unlocked_env = dict(os.environ, CARGOWHALE="off")
    unlocked_env.pop("CODEWHALE_BUILD_LOCK_HELD", None)

    if kind == "reuse":
        return run_child(command, env=unlocked_env)

    locked_env = dict(os.environ, CARGOWHALE="off", CODEWHALE_BUILD_LOCK_HELD="1")
    if kind == "fallback":
        compile_cmd = insert_no_run(command)
        fd = acquire_lock(lock_path, compile_cmd)
        try:
            rc = run_child(compile_cmd, env=locked_env)
        finally:
            if fd is not None:
                os.close(fd)
        if rc != 0:
            return rc
        return run_child(command, env=unlocked_env)

    cargo_bin, toolchain, subcmd, meta_args, build_args, run_args = parts
    with tempfile.TemporaryDirectory(prefix="cw-nextest-") as tmp_dir:
        meta_path = os.path.join(tmp_dir, "cargo-metadata.json")
        bins_path = os.path.join(tmp_dir, "binaries-metadata.json")
        meta_cmd = [cargo_bin, *toolchain, "metadata", "--format-version", "1", *meta_args]
        list_cmd = [
            cargo_bin,
            *toolchain,
            "nextest",
            "list",
            "--list-type",
            "binaries-only",
            "--message-format",
            "json",
            "--cargo-metadata",
            meta_path,
            *build_args,
        ]
        run_cmd = [
            cargo_bin,
            *toolchain,
            "nextest",
            subcmd,
            "--cargo-metadata",
            meta_path,
            "--binaries-metadata",
            bins_path,
            *run_args,
        ]
        fd = acquire_lock(lock_path, list_cmd)
        try:
            with open(meta_path, "wb") as meta_file:
                rc = run_child(meta_cmd, env=locked_env, stdout=meta_file)
            if rc != 0:
                return rc
            with open(bins_path, "wb") as bins_file:
                rc = run_child(list_cmd, env=locked_env, stdout=bins_file)
            if rc != 0:
                return rc
        finally:
            if fd is not None:
                os.close(fd)
        return run_child(run_cmd, env=unlocked_env)


def main() -> int:
    nextest_split = False
    argv = sys.argv[1:]
    if argv and argv[0] == "--nextest-split":
        nextest_split = True
        argv = argv[1:]
    if len(argv) < 3 or argv[1] != "--":
        print(
            "usage: build-lock.py [--nextest-split] <lock-file> -- <command> [args...]",
            file=sys.stderr,
        )
        return 2
    lock_path, command = argv[0], argv[2:]
    if os.environ.get("CODEWHALE_BUILD_LOCK_HELD") or os.environ.get(
        "CODEWHALE_BUILD_LOCK", "1"
    ) in ("0", "false", "no", "off", "never", "disabled"):
        return run_child(command)
    if nextest_split:
        return run_nextest_split(lock_path, command)
    env = dict(os.environ, CODEWHALE_BUILD_LOCK_HELD="1")
    fd = acquire_lock(lock_path, command)
    try:
        return run_child(command, env=env)
    finally:
        if fd is not None:
            os.close(fd)


if __name__ == "__main__":
    sys.exit(main())
