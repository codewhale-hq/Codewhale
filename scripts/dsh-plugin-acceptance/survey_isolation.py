"""Launch browserless client probes offline in a read-only OS sandbox."""
from __future__ import annotations

import json
from pathlib import Path
import sys


def client_command(command: list[str], script: Path, frame: Path, driver: Path) -> list[str]:
    if not command[0]:
        raise OSError("client probe needs Node")
    node = Path(command[0]).resolve(strict=True)
    command = [str(node), *command[1:]]
    readable = [node, script, frame, driver / "client_probe.mjs", driver / "client_frame.json"]
    if sys.platform == "darwin":
        readable.extend(map(Path, ("/System", "/usr/lib", "/usr/share", "/dev/null", "/dev/urandom",
                                   "/usr/local/lib", "/usr/local/Cellar", "/opt/homebrew/lib", "/opt/homebrew/Cellar")))
        profile = [
            "(version 1)", "(deny default)", "(allow sysctl-read)",
            "(allow process-info* (target same-sandbox))", "(allow signal (target same-sandbox))",
            f"(allow process-exec (literal {json.dumps(str(node))}))",
            '(allow file-ioctl (literal "/dev/dtracehelper"))',
        ]
        for path in readable:
            predicate = "subpath" if path.is_dir() else "literal"
            profile.append(f"(allow file-read* ({predicate} {json.dumps(str(path))}))")
        for ancestor in sorted({parent for path in readable for parent in path.parents}):
            profile.append(f"(allow file-read* (literal {json.dumps(str(ancestor))}))")
        return ["/usr/bin/sandbox-exec", "-p", "\n".join(profile), "--", *command]
    if sys.platform == "linux":
        wrapper = ["/usr/bin/bwrap", "--unshare-all", "--new-session", "--die-with-parent",
                   "--cap-drop", "ALL", "--dev", "/dev", "--proc", "/proc", "--chdir", "/"]
        for path in ("/lib", "/lib64", "/usr/lib", "/usr/lib64", "/usr/share", "/etc/ld.so.cache", *readable):
            if Path(path).exists():
                wrapper.extend(["--ro-bind", str(path), str(path)])
        return [*wrapper, "--", *command]
    raise OSError("no supported OS sandbox for the client probe")
