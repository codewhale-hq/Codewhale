"""Count literal DSH client slot registrations offline without evaluating any module."""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import dsh_survey as survey

HOST = survey.ROOT / "crates/engine/extension-host"
CATALOG = survey.ROOT / "crates/plugins/assets/dsh-slots.json"
REPORT = HERE / "dsh-client-seats.json"


def member(archive: tarfile.TarFile, path: str, limit: int) -> str:
    path = path.removeprefix("./")
    if any(part in ("", ".", "..") for part in path.split("/")) or "\\" in path:
        raise ValueError("invalid path in package")
    info = archive.getmember("package/" + path)
    if not info.isfile() or info.size > limit:
        raise ValueError("invalid package member")
    return archive.extractfile(info).read().decode("utf-8")


def dependency(folder: Path, name: str, version: str) -> Path:
    metadata = folder / "npm/metadata" / hashlib.sha256(name.encode()).hexdigest()
    registry = json.loads(metadata.read_text())
    if registry["name"] != name:
        raise ValueError("unexpected cached package")
    package = folder / "npm/tarballs" / hashlib.sha256(f"{name}@{version}".encode()).hexdigest()
    digest = "sha512-" + base64.b64encode(hashlib.sha512(package.read_bytes()).digest()).decode()
    if digest not in registry["versions"][version]["dist"]["integrity"].split():
        raise ValueError(f"cached client row digest mismatch for {name}@{version}")
    return package


def collect(path: Path, name: str, version: str, clients: list, sources: list, bundle: str) -> list:
    with tarfile.open(path, "r:gz") as archive:
        manifest = json.loads(member(archive, "package.json", 1024 * 1024))
        if (manifest["name"], manifest["version"]) != (name, version):
            raise ValueError(f"expected {name}@{version}")
        dsh = manifest.get("dsh", {})
        if "client" in dsh:
            entry = manifest["exports"]["./client"]
            if isinstance(entry, dict):
                entry = entry["default"]
            source = member(archive, entry, 8 * 1024 * 1024)
            sources.append({"owner": name, "source": source})
            clients.append({"bundle": bundle, "package": name, "version": version, "entry": entry,
                            "sha256": hashlib.sha256(source.encode()).hexdigest()})
        patch = dsh.get("bundle", {}).get("patch")
        if not patch or bundle != name:
            return []
        yaml = member(archive, patch, 1024 * 1024)
        rows = set(re.findall(r"""(?m)^\s*(?:-\s*)?name:\s*['"]?([@a-zA-Z0-9./_-]+)['"]?\s*(?:#.*)?$""", yaml))
        return [(key, value) for key, value in sorted(manifest.get("dependencies", {}).items())
                if key in rows and key.startswith("@deepseek-ai/")]


def summary(clients: list, table: dict) -> list:
    users = {}
    for client in clients:
        for key in client["registered"]:
            users.setdefault(key, set()).add(client["bundle"])
    rows = []
    for key, names in sorted(users.items(), key=lambda row: (-len(row[1]), row[0])):
        if key not in table["slots"]:
            raise ValueError(f"published client slot {key} has no decision")
        slot = table["slots"][key]
        seat = slot.get("seat")
        surfaces = table["renderers"][seat]["surfaces"] if slot["decision"] == "seat" else []
        rows.append({"slot": key, "count": len(names), "decision": slot["decision"],
                     "seat": seat, "renderer_surfaces": surfaces, "upstream_entries": slot.get("upstreamEntries"),
                     "bundles": sorted(names)})
    return rows


def generate(folder: Path, upstream: Path, app: Path) -> dict:
    commit, version, bundles, _ = survey.upstream_head(upstream)
    inputs = survey.verify_inputs(folder, commit, version, bundles)
    table = json.loads(CATALOG.read_text())
    if table["upstream"]["version"] != version:
        raise ValueError("refresh slot decisions for the current DSH release first")
    subprocess.run(["node", str(HOST / "scripts/gen-dsh-slots.mjs"), "--check", "--app", str(app)],
                   check=True, timeout=30)
    clients, sources = [], []
    for row in inputs["rows"]:
        name = row["package"]
        deps = collect(folder / "packages" / row["tarball"], name, row["version"], clients, sources, name)
        for key, release in deps:
            collect(dependency(folder, key, release), key, release, clients, sources, name)
    result = subprocess.run(["node", "--max-old-space-size=640", str(HOST / "scripts/scan-dsh-clients.mjs")],
                            input="".join(json.dumps(s) + "\n" for s in sources), text=True, stdout=subprocess.PIPE,
                            timeout=120, check=True)
    for client, line in zip(clients, result.stdout.splitlines(), strict=True):
        facts = json.loads(line)
        if facts.pop("owner") != client["package"]:
            raise ValueError("swapped package evidence")
        client.update(facts)
    return {"schema": "codewhale.dsh-client-seats/1", "upstream": inputs["upstream"],
            "marketplace": inputs["marketplace"], "bundles_checked": len(inputs["rows"]),
            "method": "Literal slots.register calls in published ./client entry files. Count one vote per bundle. Injection, dynamic arguments and relative imports are recorded separately. A renderer mount does not prove a plugin drew.",
            "usage": summary(clients, table), "clients": clients}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("inputs", "upstream", "app"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--out", type=Path, default=REPORT)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    report = generate(args.inputs, args.upstream, args.app)
    text = json.dumps(report, indent=2, ensure_ascii=False) + "\n"
    if args.check:
        if text != args.out.read_text():
            raise SystemExit("published DSH client usage has changed")
    else:
        args.out.write_text(text)
    print(f"{report['bundles_checked']} bundles, {len(report['clients'])} client entries, {len(report['usage'])} literal slot keys")


if __name__ == "__main__":
    main()
