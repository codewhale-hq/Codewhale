#!/usr/bin/env python3
"""Activation survey of the current DeepSeek Harness (DSH) packages (suite `dsh-activation`).

fetch     download the packages, their npm dependencies and the client test modules into a fresh directory
run       install, review, enable and start every package in a real Engine, offline, one isolated home each
all       fetch, then run
head      measure the exact DSH origin/master release with isolated homes and no window change
advance   name the surveyed version in the supported window, if the survey allows it
selftest  prove the verdicts, the cause names and the window rule on made-up results

The packages are every bundle the DSH installation offers a person (its optional,
on-demand and connector lists), the DSH packages in the first-party marketplace at
their pinned versions, and the newest version of each of those as a second set.
Nothing here loads plugin code: the Engine does, in its sandbox, with the plugin
host flag on. A client half runs in a separate Node process without file writes,
child processes or network. No model provider, real home or credential is used.
"""
from __future__ import annotations

import argparse
import base64
import concurrent.futures
import copy
import hashlib
import json
import os
import platform
import re
import shutil
import ssl
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.parse
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE))

import dsh_acceptance as acceptance  # noqa: E402
from survey_isolation import client_command  # noqa: E402

SUITE = "dsh-activation"
INPUTS_SCHEMA = "codewhale.dsh-survey-inputs/1"
REGISTRY = "https://registry.npmjs.org"
UPSTREAM = "deepseek-ai/deepseek-harness"
UPSTREAM_GIT = f"https://github.com/{UPSTREAM}.git"
MARKETPLACE = ROOT / "crates/plugins/assets/first-party-marketplace.json"
WINDOW = ROOT / "crates/engine/extension-host/src/dsh/compatibility.json"
WINDOW_COPY = ROOT / "crates/plugins/assets/dsh-compatibility.json"
CLIENT_PROBE = HERE / "client_probe.mjs"
FRAME_MODULES = {"react": "19.3.1", "react-dom": "19.3.1", "scheduler": None}
BUNDLE_LISTS = (("OPTIONAL_BUNDLES", "optional"), ("ON_DEMAND_BUNDLES", "on-demand"), ("CONNECTOR_BUNDLES", "connector"))
MAIN_SETS = ("upstream", "marketplace")
NPM_CACHE_ENV = "CODEWHALE_PLUGIN_NPM_CACHE"
SETTLED = {"active", "failed", "faulted", "revoked"}
CAUSES = (
    ("version", r"incompatible-version"),
    ("platform", r"unsupported-platform"),
    ("npm-approval", r"network approval required|requires explicit approval|network access denied"),
    ("npm-dependency", r"cannot find (package|module)|no npm version|npm (package|tarball|metadata)|resolved npm dependencies"),
    ("host-module", r"requires `@deepseek-ai/|which the codewhale plugin host does not provide"),
    ("host-export", r"does not provide an export named"),
    ("missing-row", r"unsupported or missing row|absent from the reviewed module closure|nothing to import"),
    ("row-policy", r"unsupported entry policy"),
    ("reserved-name", r"is reserved: the approval policy"),
    ("service", r"not provided by the codewhale plugin host|waiting on services|waits on|unavailable in this scope|is not projected|service_refused"),
    ("core-authority", r"may not provide core service|published shared-root services|belong[s]? to the codewhale core"),
    ("timeout", r"exceeded \d+ ms|timed out|did not settle"),
)


def cause_of(message: str | None) -> str | None:
    if not message:
        return None
    for name, pattern in CAUSES:
        if re.search(pattern, message, re.IGNORECASE):
            return name
    return "error"


def utc_now() -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


class RegistryOnly(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        require_registry(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def require_registry(url: str) -> None:
    if not url.startswith(REGISTRY + "/"):
        raise SystemExit("refusing a survey download outside the npm registry")


def http(url: str, accept: str = "*/*") -> bytes:
    require_registry(url)
    request = urllib.request.Request(url, headers={"Accept": accept, "User-Agent": "codewhale-dsh-survey"})
    context = ssl.create_default_context()
    if sys.platform == "darwin" and not context.cert_store_stats()["x509_ca"] and not os.environ.get("SSL_CERT_FILE"):
        context.load_verify_locations(cafile="/etc/ssl/cert.pem")
    opener = urllib.request.build_opener(RegistryOnly, urllib.request.HTTPSHandler(context=context))
    for attempt in range(3):
        try:
            with opener.open(request, timeout=60) as response:
                data = response.read(128 * 1024 * 1024 + 1)
                if len(data) > 128 * 1024 * 1024:
                    raise SystemExit("npm survey download exceeded 128 MiB")
                return data
        except OSError:
            if attempt == 2:
                raise
            time.sleep(1 + attempt)
    raise AssertionError("unreachable")


def manifest_of(name: str, version: str) -> dict:
    if not re.fullmatch(r"(?:@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]*", name) or not re.fullmatch(r"[\w.+-]+", version):
        raise SystemExit("invalid npm package name or version")
    manifest = json.loads(http(f"{REGISTRY}/{name.replace('/', '%2f')}/{version}"))
    resolved = manifest["version"]
    if (manifest.get("name") != name or not re.fullmatch(r"\d+\.\d+\.\d+[\w.+-]*", resolved)
            or (version != "latest" and resolved != version)):
        raise SystemExit(f"npm did not return {name}@{version}")
    return manifest


def verified_tarball(manifest: dict, target: Path) -> str:
    raw = http(manifest["dist"]["tarball"])
    digests = [part[7:] for part in manifest["dist"]["integrity"].split() if part.startswith("sha512-")]
    if base64.b64encode(hashlib.sha512(raw).digest()).decode() not in digests:
        raise SystemExit(f"{manifest['name']}@{manifest['version']}: the tarball fails its sha512 integrity")
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(raw)
    return hashlib.sha256(raw).hexdigest()


def tag_commit(version: str) -> str | None:
    try:
        out = subprocess.run(["git", "-c", "credential.helper=", "ls-remote", "--tags", UPSTREAM_GIT, f"dsh-v{version}*"],
                             capture_output=True, text=True, timeout=60, check=True).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    refs = dict(reversed(line.split("\t")) for line in out.splitlines() if "\t" in line)
    return refs.get(f"refs/tags/dsh-v{version}^{{}}") or refs.get(f"refs/tags/dsh-v{version}")


def static_list(source: str, name: str) -> list[str]:
    found = re.search(rf"\b{name}\s*=\s*\[(.*?)\]", source, re.DOTALL)
    if not found:
        raise SystemExit(f"@deepseek-ai/dsh-official-bundles no longer has a static {name} list")
    return re.findall(r"[\"'`](@?[a-z0-9][^\"'`\s]*)[\"'`]", found.group(1))


def official_bundles(version: str, scratch: Path) -> list[tuple[str, str]]:
    archive = scratch / "official-bundles.tgz"
    verified_tarball(manifest_of("@deepseek-ai/dsh-official-bundles", version), archive)
    with tarfile.open(archive) as tar:
        source = "\n".join(tar.extractfile(member).read().decode() for member in tar.getmembers()
                           if member.isfile() and re.fullmatch(r"package/lib/[^/]+\.js", member.name))
    return [(name, kind) for variable, kind in BUNDLE_LISTS for name in static_list(source, variable)]


def marketplace_rows(path: Path) -> list[dict]:
    document = json.loads(path.read_text())
    catalog = document.get("catalog", document)
    rows = []
    for entry in catalog["plugins"]:
        match = re.fullmatch(rf"{re.escape(REGISTRY)}/(@[^/]+/[^/]+|[^/@]+)/-/[^/]+-(\d[^/]*)\.tgz", str(entry.get("source", "")))
        if match:
            rows.append({"package": match.group(1), "version": match.group(2), "sha256": entry.get("sha256")})
    return rows


def cmd_fetch(args) -> int:
    into = Path(args.into).resolve()
    if into.exists() and any(into.iterdir()):
        raise SystemExit(f"{into} is not empty; fetch writes only into a fresh directory")
    into.mkdir(parents=True, exist_ok=True)
    version = args.dsh_version
    if version in ("latest", "next", "alpha"):
        version = json.loads(http(f"{REGISTRY}/-/package/@deepseek-ai%2fdsh/dist-tags"))[version]
    rows = []
    with tempfile.TemporaryDirectory(prefix="dsh-survey-") as scratch:
        released = official_bundles(version, Path(scratch))
        if args.command == "head" and released != args.bundles:
            raise SystemExit("the published bundle list differs from origin/master")
        for name, kind in released:
            rows.append({"set": "upstream", "kind": kind, "package": name, "version": version})
    pinned = marketplace_rows(Path(args.marketplace))
    rows += [{"set": "marketplace", "kind": "pinned", **row} for row in pinned]
    if args.newest:
        rows += [{"set": "newest", "kind": "newest", "package": row["package"], "version": "latest"} for row in pinned]

    def download(row: dict) -> dict:
        manifest = manifest_of(row["package"], row["version"])
        name = f"{row['package'].replace('/', '+')}@{manifest['version']}.tgz"
        digest = verified_tarball(manifest, into / "packages" / name)
        if row.get("sha256") and row["sha256"] != digest:
            raise SystemExit(f"{row['package']}@{manifest['version']}: sha256 differs from the marketplace pin")
        return {**row, "version": manifest["version"], "sha256": digest, "tarball": name}

    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        rows = list(pool.map(download, rows))
    frame = into / "frame" / "node_modules"
    wanted = dict(FRAME_MODULES)
    for name in FRAME_MODULES:
        manifest = manifest_of(name, (wanted[name] or "latest").lstrip("^~"))
        for dependency, spec in (manifest.get("dependencies") or {}).items():
            if dependency in wanted and wanted[dependency] is None:
                wanted[dependency] = spec
        archive = into / "frame" / f"{name}.tgz"
        verified_tarball(manifest, archive)
        with tempfile.TemporaryDirectory(dir=into) as extracted:
            source = acceptance.extract_tarball(archive, Path(extracted))
            shutil.copytree(source, frame / name)
        archive.unlink()
    inputs = {"schema": INPUTS_SCHEMA, "fetched_at": utc_now(),
              "upstream": {"repository": UPSTREAM, "version": version, "commit": args.commit if args.command == "head" else tag_commit(version)},
              "marketplace": {key: json.loads(Path(args.marketplace).read_text()).get(key) for key in ("repository", "revision")},
              "frame_modules": {name: json.loads((frame / name / "package.json").read_text())["version"] for name in FRAME_MODULES},
              "rows": rows}
    write_json(into / "inputs.json", inputs)
    print(f"fetched {len(rows)} packages of DSH {version} ({inputs['upstream']['commit']}) into {into}")
    warm_dependencies(args, into, inputs)
    return 0


def warm_dependencies(args, into: Path, inputs: dict) -> None:
    cache = into / "npm"
    cache.mkdir(exist_ok=True)

    def warm(row: dict) -> tuple[str, str | None]:
        label = f"{row['package']}@{row['version']}"
        with Workbench(args, into, row, online=True, cache=cache) as bench:
            code, answer = bench.preview()
            return label, None if code == 200 else error_text(answer)

    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for label, problem in pool.map(warm, inputs["rows"]):
            if problem and cause_of(problem) in ("npm-dependency", "npm-approval", "timeout"):
                print(f"  {label}: dependencies not fetched: {problem[:200]}")
    size = sum(path.stat().st_size for path in cache.rglob("*") if path.is_file())
    print(f"npm dependency cache: {size / 1e6:.1f} MB")


def error_text(answer: dict) -> str:
    error = answer.get("error")
    if isinstance(error, dict):
        return str(error.get("message") or error)
    return str(error or answer.get("raw") or answer)[:2000]


def remove_tree(root: Path) -> None:
    for folder, _, _ in os.walk(root):
        os.chmod(folder, 0o700)
    shutil.rmtree(root, ignore_errors=True)


class Workbench:
    def __init__(self, args, inputs: Path, row: dict, online: bool, cache: Path):
        self.args, self.inputs, self.row, self.online, self.cache = args, inputs, row, online, cache

    def __enter__(self) -> "Workbench":
        self.work = Path(tempfile.mkdtemp(prefix="dsh-survey-", dir=self.args.work_dir)).resolve()
        self.home, self.workspace = self.work / "home", self.work / "workspace"
        self.home.mkdir()
        self.workspace.mkdir()
        self.package = acceptance.extract_tarball(self.inputs / "packages" / self.row["tarball"], self.work / "package")
        binary = Path(self.args.engine).expanduser().resolve()
        token = "dsh-survey-" + hashlib.sha256(os.urandom(16)).hexdigest()
        self.engine = SurveyEngine(binary, self.home, self.workspace, ["extension_host"], token)
        self.engine.npm_cache = self.cache.resolve()
        config = ["[network]", 'allow = ["registry.npmjs.org"]' if self.online else 'default = "deny"']
        if self.args.node:
            config += ["", "[extension_host]", f"node = {json.dumps(str(Path(self.args.node).resolve()))}"]
        (self.home / "config.toml").write_text("\n".join(config) + "\n")
        subprocess.run([str(binary), "config", "set", "telemetry", "false"], env=self.engine.env(), capture_output=True, timeout=60)
        for attempt in range(3):
            try:
                self.engine.start()
                break
            except RuntimeError:
                self.engine.stop()
                if attempt == 2:
                    raise
        return self

    def __exit__(self, *_exc) -> None:
        self.engine.stop()
        if self.args.keep:
            shutil.copytree(self.work, Path(self.args.keep) / self.row["tarball"], dirs_exist_ok=True)
        remove_tree(self.work)

    def preview(self) -> tuple[int, dict]:
        return self.engine.request("POST", "/v1/apps/plugins/import/dsh/preview", {"path": str(self.package)}, timeout=300 if self.online else 90)


class SurveyEngine(acceptance.Engine):
    npm_cache: Path

    def env_for_home(self) -> dict:
        kept = {key: value for key, value in os.environ.items() if key in ("PATH", "LANG", "TMPDIR", "SYSTEMROOT", "TEMP", "TMP", "COMSPEC")}
        kept.update({"CODEWHALE_HOME": str(self.home), "HOME": str(self.home), "USERPROFILE": str(self.home),
                     "CODEWHALE_TELEMETRY_ENDPOINT": ""})
        return kept

    def env(self) -> dict:
        return {**self.env_for_home(), NPM_CACHE_ENV: str(self.npm_cache), "CODEWHALE_RUNTIME_TOKEN": self.token}

    def request(self, method: str, path: str, body: dict | None = None, timeout: float = 60, headers: dict | None = None):
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(f"http://127.0.0.1:{self.port}{path}", data=data, method=method)
        request.add_header("Authorization", "Bearer " + self.token)
        for name, value in (headers or {}).items():
            request.add_header(name, value)
        if data is not None:
            request.add_header("Content-Type", "application/json")
        try:
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=timeout) as response:
                raw = response.read()
                if "json" not in response.headers.get("Content-Type", ""):
                    return response.status, {"raw": raw.decode("utf-8", "replace")}
                return response.status, (json.loads(raw) if raw else {})
        except urllib.error.HTTPError as error:
            raw = error.read()
            try:
                return error.code, json.loads(raw)
            except ValueError:
                return error.code, {"raw": raw.decode("utf-8", "replace")[:500]}
        except (OSError, ValueError) as error:
            return 0, {"error": {"message": f"no answer from the Engine: {error}"}}


def survey(args, inputs: Path, row: dict) -> dict:
    started = time.time()
    record = {key: row[key] for key in ("package", "version", "set", "kind")}
    record.update({"installed": False, "activated": False, "stage": "import", "reason": None, "cause": None})
    try:
        with Workbench(args, inputs, row, online=args.online, cache=inputs / "npm") as bench:
            drive(args, bench, record)
    except Exception as error:
        record["reason"] = record["reason"] or f"the survey stopped: {error}"
    record["cause"] = None if record["activated"] else cause_of(record["reason"])
    record["seconds"] = round(time.time() - started, 1)
    return portable_result(record)


def portable_result(record):
    if isinstance(record, dict):
        return {key: portable_result(value) for key, value in record.items()}
    if isinstance(record, list):
        return [portable_result(value) for value in record]
    if not isinstance(record, str):
        return record
    value = record
    temp = Path(tempfile.gettempdir())
    for root in sorted({str(temp), str(temp.resolve()), str(HERE), str(Path.home())}, key=len, reverse=True):
        if len(root) > 1:
            value = value.replace(root + "/", "<local>/")
    return re.sub(r"(?:(?:/private)?/tmp/|<local>/)(dsh-survey|codewhale-dsh-npm)-[A-Za-z0-9_-]+/", r"<local>/\1/", value)


def drive(args, bench: Workbench, record: dict) -> None:
    engine = bench.engine
    code, preview = bench.preview()
    if code != 200:
        record["reason"] = error_text(preview)
        return
    conversion = preview["conversion"]
    record["rows"] = conversion.get("native_rows", [])
    record["dependencies"] = conversion.get("npm_dependencies", [])
    record["not_converted"] = [{"row": item.get("row"), "package": item.get("package"), "reason": item.get("reason")}
                               for item in conversion.get("outcomes", []) if item.get("outcome") == "skipped"]
    record["stage"] = "install"
    code, answer = engine.request("POST", "/v1/apps/plugins/install",
                                  {"source": preview["install_source"], "expected_content_hash": preview["content_hash"]}, timeout=120)
    if code != 201:
        record["reason"] = error_text(answer)
        return
    record["installed"] = True
    name = conversion["plugin_name"]
    base = f"/v1/apps/plugins/{name}"
    record["stage"] = "review"
    if args.command == "head":
        code, policy = engine.request("GET", base)
        if code != 200 or policy.get("native_isolation") != "per-plugin-sandbox-required":
            record["reason"] = "the Engine does not report mandatory per-plugin sandboxing"
            return
    trust, enable = acceptance.trust_and_enable(engine, name)
    if trust["status"] != "PASS" or enable["status"] != "PASS":
        record["reason"] = f"{trust['detail']}; {enable['detail']}"
        return
    record["stage"] = "activate"
    detail = started_detail(engine, bench.workspace, base, args.activation_timeout)
    record["host_services"] = detail.get("host_services", [])
    record["refused_services"] = (detail.get("review") or {}).get("refused_services", [])
    service = detail.get("native_service") or {}
    state = detail.get("native_service_state")
    record["state"] = state or "no-code"
    for field in ("tools", "commands", "hooks", "mcp_servers", "inactive"):
        if service.get(field):
            record[field] = service[field]
    record["client"] = survey_client(args, bench, base, detail)
    if state is None and (record["rows"] or (detail.get("inventory") or {}).get("native", 0)):
        record["reason"] = "the Engine did not report activation for native code"
        return
    if state in ("active", None):
        record["partial"] = bool(service.get("inactive") or record["not_converted"])
        record["activated"] = not record["partial"]
        record["contributes"] = contributes(record, detail)
        if record["partial"]:
            skipped = [f"{item['row']}: {item['reason']}" for item in record["not_converted"]]
            stopped = [f"{item['part']}: {item['reason']}" for item in service.get("inactive", [])]
            record["reason"] = "; ".join(skipped + stopped)[:4000]
        return
    record["reason"] = service.get("reason") or service_reason(engine, base, detail) or f"the plugin host reports `{state}` and no reason"


def contributes(record: dict, detail: dict) -> bool:
    inventory = detail.get("inventory") or {}
    return bool(any(record.get(field) for field in ("tools", "commands", "hooks", "mcp_servers"))
                or (record.get("client") or {}).get("seats_rendered")
                or any(inventory.get(field) for field in ("skills", "mcp_servers", "commands", "agents")))


def started_detail(engine: SurveyEngine, workspace: Path, base: str, limit: float) -> dict:
    code, thread = engine.request("POST", "/v1/threads", {"workspace": str(workspace)})
    if code == 201:
        engine.request("GET", "/v1/commands?" + urllib.parse.urlencode({"thread_id": thread["id"]}), timeout=limit)
    deadline = time.time() + limit
    while True:
        _, detail = engine.request("GET", base)
        if detail.get("native_service_state") in SETTLED | {None} or time.time() > deadline:
            return detail
        time.sleep(0.5)


def service_reason(engine: SurveyEngine, base: str, detail: dict) -> str | None:
    for slot in detail.get("ui_slots", []):
        code, grant = engine.request("GET", base + "/ui?" + urllib.parse.urlencode(slot_query(slot)))
        if code == 200:
            _, state = engine.request("GET", base + "/service", headers={"If-Match": grant["revision"]})
            return state.get("reason")
    return None


def slot_query(slot: dict) -> dict:
    return {key: slot[key] for key in ("slot", "dsh_slot") if slot.get(key)}


def survey_client(args, bench: Workbench, base: str, detail: dict) -> dict | None:
    manifest = json.loads((bench.package / "package.json").read_text())
    closures = json.loads((bench.home / "plugins" / detail["name"] / "CONVERSION.json").read_text()).get("client_closures", [])
    if not closures and not (manifest.get("dsh") or {}).get("client"):
        return None
    unavailable = (detail.get("ui_slots_unavailable") or {}).get("message")
    slots = detail.get("ui_slots", [])
    client = {"declared": True, "seats_offered": sorted({slot["slot"] for slot in slots}), "seats_rendered": [],
              "slots_without_seat": [], "modules_missing": [], "services_missing": [], "problems": []}
    if unavailable:
        client["problems"].append(unavailable)
    probed = [slot for slot in slots if slot.get("dsh_slot")]
    for slot in probed:
        code, grant = bench.engine.request("GET", base + "/ui?" + urllib.parse.urlencode(slot_query(slot)))
        code, asset = bench.engine.request("GET", base + "/ui/" + urllib.parse.quote(grant.get("entry", "")), headers={"If-Match": grant.get("revision", "")}) if code == 200 else (code, grant)
        if code != 200:
            client["problems"].append(f"{slot['dsh_slot']}: {error_text(asset)}"[:300])
            continue
        merge_probe(client, slot, run_probe(args, bench, asset["raw"], slot))
    for field in ("seats_rendered", "slots_without_seat", "modules_missing", "services_missing", "problems"):
        client[field] = sorted(set(client[field]))
    return client


def run_probe(args, bench: Workbench, bootstrap: str, slot: dict) -> dict:
    script = bench.work / "bootstrap.js"
    script.write_text(bootstrap)
    frame = bench.inputs / "frame"
    node = args.node or shutil.which("node")
    command = [node, "--permission", f"--allow-fs-read={script}", f"--allow-fs-read={frame}", f"--allow-fs-read={HERE}", str(CLIENT_PROBE),
               str(script), str(frame), slot["slot"], slot["dsh_slot"]]
    env = {key: os.environ[key] for key in ("PATH", "SYSTEMROOT") if key in os.environ}
    try:
        wrapped = client_command(command, script, frame, HERE)
        out = subprocess.run(wrapped, capture_output=True, text=True, timeout=30, env=env, cwd=bench.workspace)
        return json.loads(out.stdout) if out.stdout.strip() else {"problems": [f"the client test stopped: {out.stderr.strip()[-300:]}"]}
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        return {"problems": [f"the client test stopped: {error}"[:300]]}


def merge_probe(client: dict, slot: dict, probe: dict) -> None:
    if probe.get("rendered"):
        client["seats_rendered"].append(slot["slot"])
    for field in ("slots_without_seat", "modules_missing", "services_missing"):
        client[field].extend(probe.get(field, []))
    client["problems"].extend(f"{slot['dsh_slot']}: {problem}" for problem in probe.get("problems", []))


def complete_activation(row):
    if not row.get("activated") or row.get("refused_services") or row.get("partial"):
        return False
    client = row.get("client")
    if client is None:
        return True
    rendered = set(client.get("seats_rendered", []))
    return bool(rendered) and set(client.get("seats_offered", [])) <= rendered and not any(
        client.get(field) for field in ("slots_without_seat", "modules_missing", "services_missing", "problems")
    )


def metrics_of(rows: list[dict]) -> dict:
    clients = [row["client"] for row in rows if row.get("client")]
    return {"total": len(rows), "installed": sum(row["installed"] for row in rows), "activated": sum(row["activated"] for row in rows),
            "partial": sum(bool(row.get("partial")) for row in rows),
            "contributing": sum(bool(row.get("contributes")) for row in rows),
            "complete": sum(complete_activation(row) for row in rows),
            "activated_without_refused_services": sum(row["activated"] and not row.get("refused_services") for row in rows),
            "with_client": len(clients), "clients_rendered": sum(bool(client["seats_rendered"]) for client in clients)}


def verdict(rows: list[dict]) -> dict:
    main = [row for row in rows if row["set"] in MAIN_SETS]
    metrics = metrics_of(main)
    causes: dict = {}
    for row in main:
        if not row["activated"]:
            causes[row["cause"] or "partial"] = causes.get(row["cause"] or "partial", 0) + 1
    return {"passed": metrics["total"] > 0 and metrics["complete"] == metrics["total"], "metrics": metrics,
            "by_set": {name: metrics_of([row for row in rows if row["set"] == name]) for name in sorted({row["set"] for row in rows})},
            "not_activated_by_cause": dict(sorted(causes.items(), key=lambda item: -item[1]))}


def write_json(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=1, ensure_ascii=False) + "\n")


def engine_version(binary: Path) -> str:
    with tempfile.TemporaryDirectory(prefix="dsh-version-") as home:
        env = SurveyEngine(binary, Path(home), Path(home), [], "").env_for_home()
        version = subprocess.run([str(binary), "--version"], capture_output=True, text=True, timeout=60, check=True,
                                 cwd=home, env=env).stdout.strip()
    if not version:
        raise SystemExit("the Engine did not report a version")
    return version


def git_data(repo: Path, *args: str) -> str:
    return subprocess.run(["git", "-C", str(repo), *args], text=True, capture_output=True, timeout=60, check=True).stdout.strip()


def upstream_head(repo: Path) -> tuple[str, str, list[tuple[str, str]], list[str]]:
    commit = git_data(repo, "rev-parse", "--verify", "refs/remotes/origin/master^{commit}")
    version = json.loads(git_data(repo, "show", f"{commit}:package.json"))["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[\w.-]+)?", version):
        raise SystemExit("DSH origin/master has an invalid version")
    source = git_data(repo, "show", f"{commit}:packages/util/official-bundles/src/bundles.ts")
    bundles = [(name, kind) for variable, kind in BUNDLE_LISTS for name in static_list(source, variable)]
    if not bundles or len({name for name, _ in bundles}) != len(bundles):
        raise SystemExit("the upstream bundle list is empty or contains duplicates")
    release = version.split("-")[0]
    paths = git_data(repo, "ls-tree", "-r", "--name-only", commit, "--", "docs/upgrade-guide/").splitlines()
    guides = [path for path in paths if re.fullmatch(rf"docs/upgrade-guide/v{re.escape(release)}(?:-[\w.-]+)?/[\w.-]+/guide.md", path)]
    return commit, version, bundles, guides


def verify_inputs(folder: Path, commit: str, version: str, bundles: list[tuple[str, str]]) -> dict:
    inputs = json.loads((folder / "inputs.json").read_text())
    if inputs.get("schema") != INPUTS_SCHEMA or inputs.get("upstream") != {"repository": UPSTREAM, "version": version, "commit": commit}:
        raise SystemExit("the survey inputs do not match DSH origin/master")
    catalog = json.loads(MARKETPLACE.read_text())
    if inputs.get("marketplace") != {key: catalog[key] for key in ("repository", "revision")}:
        raise SystemExit("the survey inputs do not match the pinned marketplace")
    rows = [row for row in inputs["rows"] if row["set"] in MAIN_SETS]
    expected = [("upstream", kind, name, version, None) for name, kind in bundles]
    expected += [("marketplace", "pinned", row["package"], row["version"], row["sha256"]) for row in marketplace_rows(MARKETPLACE)]
    if len(rows) != len(expected):
        raise SystemExit("incomplete survey inputs")
    for row, (source, kind, name, release, pinned) in zip(rows, expected):
        tarball = f"{name.replace('/', '+')}@{release}.tgz"
        if (row["set"], row["kind"], row["package"], row["version"], row["tarball"]) != (source, kind, name, release, tarball):
            raise SystemExit(f"expected {name}@{release} from {source}")
        if row["sha256"] != acceptance.sha256_file(folder / "packages" / tarball) or (pinned and row["sha256"] != pinned):
            raise SystemExit(f"{name}@{release}: survey input digest mismatch")
    return {**inputs, "rows": rows}


def cmd_head(args) -> int:
    args.commit, args.dsh_version, args.bundles, args.guides = upstream_head(args.upstream)
    args.replay = args.inputs
    with tempfile.TemporaryDirectory(prefix="dsh-head-", dir=args.work_dir) as work:
        folder = Path(work) / "inputs"
        args.inputs = args.into = str(folder)
        try:
            if args.replay:
                tag = git_data(args.upstream, "rev-parse", "--verify", f"refs/tags/dsh-v{args.dsh_version}^{{commit}}")
                if tag != args.commit:
                    raise SystemExit("the cached release tag does not match DSH origin/master")
                shutil.copytree(args.replay, folder)
            else:
                if tag_commit(args.dsh_version) != args.commit:
                    raise SystemExit("DSH origin/master is not the published release tag")
                cmd_fetch(args)
            checked = verify_inputs(folder, args.commit, args.dsh_version, args.bundles)
            write_json(folder / "inputs.json", checked)
            return cmd_run(args)
        except (SystemExit, OSError, KeyError, ValueError, subprocess.SubprocessError) as error:
            binary = Path(args.engine)
            result = {"suite": SUITE, "kind": "live", "ran_at": utc_now(), **verdict([]),
                      "revision": {"codewhale": engine_version(binary), "version": args.dsh_version,
                                   "upstream": f"{UPSTREAM}@{args.commit}", "commit": args.commit},
                      "measured_with": {"engine_sha256": acceptance.sha256_file(binary), "engine_kind": args.engine_kind},
                      "upgrade_guides": args.guides, "rows": [], "error": str(error)[:400]}
            write_json(Path(args.out), result)
            print(f"DSH activation unavailable: {error}", file=sys.stderr)
            return 1


def cmd_run(args) -> int:
    inputs_dir = Path(args.inputs).resolve()
    inputs = json.loads((inputs_dir / "inputs.json").read_text())
    if inputs.get("schema") != INPUTS_SCHEMA:
        raise SystemExit("unrecognized survey inputs")
    rows = [row for row in inputs["rows"] if not args.only or row["package"] in args.only]
    binary = Path(args.engine).expanduser().resolve()
    version = engine_version(binary)
    binary_digest = acceptance.sha256_file(binary)
    node = args.node or shutil.which("node")
    node_version = subprocess.run([node, "--version"], capture_output=True, text=True, timeout=60).stdout.strip() if node else None
    started = time.time()
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        results = []
        for record in pool.map(lambda row: survey(args, inputs_dir, row), rows):
            results.append(record)
            mark = "active " if record["activated"] else "partial" if record.get("partial") else "stopped"
            print(f"{mark} {record['set']:<11} {record['package']}@{record['version']}"
                  + (f"  [{record['cause']}] {record['reason'][:140]}" if record["reason"] else ""), flush=True)
    if binary_digest != acceptance.sha256_file(binary):
        raise SystemExit("the Engine executable changed during the survey")
    upstream = inputs["upstream"]
    result = {"suite": SUITE, "kind": "live", "ran_at": utc_now(),
              "revision": {"codewhale": version, "version": upstream["version"], "upstream": f"{upstream['repository']}@{upstream['commit']}"},
              "measured_with": {"engine_sha256": binary_digest, "engine_kind": args.engine_kind, "os": acceptance.os_name(),
                                "arch": platform.machine().lower(), "node": node_version, "network": "npm registry only" if args.online else "off",
                                "marketplace": inputs["marketplace"], "frame_modules": inputs["frame_modules"]},
              **verdict(results), "seconds": round(time.time() - started, 1), "rows": results}
    if args.command == "head":
        result["upgrade_guides"] = args.guides
        result["measured_with"]["source"] = "cached packages" if args.replay else "npm"
        result["revision"]["commit"] = args.commit
    write_json(Path(args.out), result)
    print_summary(result)
    return 0


def print_summary(result: dict) -> None:
    metrics = result["metrics"]
    print(f"\nDSH {result['revision']['version']} ({result['revision']['upstream']}) on {result['revision']['codewhale']}: "
          f"{metrics['activated']} of {metrics['total']} packages activated, {metrics['partial']} in part, {metrics['installed']} installed, {metrics['contributing']} add a tool, command, hook, skill, server or drawn view, "
          f"{metrics['clients_rendered']} of {metrics['with_client']} client halves drew in a seat ({result['seconds']} s)")
    for name, entry in result["by_set"].items():
        print(f"  {name:<11} {entry['activated']}/{entry['total']} activated, {entry['partial']} in part, {entry['installed']} installed, {entry['contributing']} contributing")
    for cause, count in result["not_activated_by_cause"].items():
        print(f"  not activated: {count} {cause}")


def cmd_all(args) -> int:
    work = Path(args.work).resolve()
    args.into = args.inputs = str(work / "inputs")
    return cmd_fetch(args) or cmd_run(args)


def activated_names(rows: list[dict]) -> set[str]:
    return {f"{row['package']}@{row['version']}" for row in rows if row["activated"]}


def window_with(table: dict, result: dict, accept_losses: bool = False) -> dict:
    version, upstream = result["revision"]["version"], result["revision"]["upstream"]
    built_for = [row for row in result["rows"] if row["set"] == "upstream" and complete_activation(row)]
    if not built_for:
        raise SystemExit(f"no package built for DSH {version} activated, so the window stays where it is")
    commit = upstream.rsplit("@", 1)[-1]
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise SystemExit("the survey does not name the upstream commit it measured")
    now = sorted(activated_names(result["rows"]))
    known = {f"{row['package']}@{row['version']}" for row in result["rows"]}
    for entry in table["supported_dsh_versions"]:
        lost = sorted((set(entry.get("survey", {}).get("activated", [])) & known) - set(now))
        if lost and not accept_losses:
            raise SystemExit(f"packages that activated in the survey behind {entry['version']} no longer do: {', '.join(lost)}")
    entry = {"version": version, "commit": commit,
             "survey": {"ran_at": result["ran_at"], "os": result["measured_with"]["os"], "total": result["metrics"]["total"], "activated": now}}
    updated = copy.deepcopy(table)
    rest = [old for old in updated["supported_dsh_versions"] if old["version"] != version]
    updated["supported_dsh_versions"] = [entry, *rest]
    updated["target_dsh_version"] = version
    return updated


def cmd_advance(args) -> int:
    result = json.loads(Path(args.result).read_text())
    if result.get("suite") != SUITE:
        raise SystemExit(f"not a {SUITE} result")
    text = json.dumps(window_with(json.loads(WINDOW.read_text()), result, args.accept_losses), indent=2, ensure_ascii=False) + "\n"
    for path in (WINDOW, WINDOW_COPY):
        path.write_text(text)
    print(f"DSH {result['revision']['version']} is now the target of the supported window")
    return 0


def made_up(package: str, activated: bool, reason: str | None = None, **extra) -> dict:
    return {"package": package, "version": "1.0.0", "set": "upstream", "kind": "optional", "installed": True, "activated": activated,
            "reason": reason, "cause": None if activated else cause_of(reason), **extra}


def cmd_selftest(_args) -> int:
    failures: list[str] = []

    def check(label: str, ok: bool) -> None:
        print(f"{'ok  ' if ok else 'FAIL'} {label}")
        if not ok:
            failures.append(label)

    def refused(call) -> bool:
        try:
            call()
        except SystemExit:
            return True
        return False

    samples = {
        "version": "DSH import refused: incompatible-version: this bundle requires DSH `^0.9.0`",
        "npm-approval": "Network approval required for registry.npmjs.org to fetch this package's declared npm dependencies",
        "npm-dependency": "Error: Cannot find package 'zod' imported from /x/index.js",
        "host-module": "requires `@deepseek-ai/dsh-x`, which the Codewhale plugin host does not provide",
        "host-export": "The requested module '@deepseek-ai/dsh-tools' does not provide an export named 'Y'",
        "service": "requires `approval`, not provided by the Codewhale plugin host in this phase",
        "missing-row": "Native composition contains an unsupported or missing row with no exact admitted module (x)",
        "row-policy": "`terminals` has unsupported entry policy or dependency fields; port its activation",
        "reserved-name": "tool `read_page` refused: tool name `read_page` is reserved: the approval policy classifies it by name",
        "timeout": "activation exceeded 5000 ms",
        "error": "TypeError: x is not a function",
    }
    for name, message in samples.items():
        check(f"cause `{name}` is read from its message", cause_of(message) == name)
    rows = [made_up("a", True, client={"seats_rendered": ["workpane.panel"]}), made_up("b", False, samples["service"]),
            made_up("c", False, "x: y", partial=True, client={"seats_rendered": []}),
            {**made_up("d", False, samples["version"]), "set": "newest", "installed": False}]
    outcome = verdict(rows)
    check("a partial package is not counted as activated", outcome["metrics"]["activated"] == 1 and outcome["metrics"]["partial"] == 1)
    check("the newest set stays out of the main numbers", outcome["metrics"]["total"] == 3 and outcome["by_set"]["newest"]["total"] == 1)
    check("one failure keeps the suite from passing", outcome["passed"] is False and verdict([rows[0]])["passed"] is True)
    check("a client that drew nothing is not counted as rendered", outcome["metrics"]["clients_rendered"] == 1)
    check("an empty survey does not pass", verdict([])["passed"] is False)
    check("package lists are read as data", static_list("const OPTIONAL_BUNDLES = [\n\t\"@x/a\",\n\t'b-c'\n];", "OPTIONAL_BUNDLES") == ["@x/a", "b-c"])
    table = {"target_dsh_version": "0.1.0", "supported_dsh_versions": [{"version": "0.1.0", "survey": {"activated": ["a@1.0.0"]}}]}
    result = {"revision": {"version": "0.2.0", "upstream": "x/y@" + "a" * 40}, "ran_at": "t", "measured_with": {"os": "macos"}, **verdict(rows[:1]), "rows": rows[:1]}
    moved = window_with(table, result)
    check("a passed survey moves the target and keeps the older version", moved["target_dsh_version"] == "0.2.0"
          and [entry["version"] for entry in moved["supported_dsh_versions"]] == ["0.2.0", "0.1.0"])
    lost = copy.deepcopy(result)
    lost["rows"] = [made_up("a", False, "x"), made_up("z", True)]
    check("a package that stopped activating holds the window back", refused(lambda: window_with(table, lost)))
    check("a named acceptance lets it move", window_with(table, lost, accept_losses=True)["target_dsh_version"] == "0.2.0")
    none = copy.deepcopy(result)
    none["rows"] = [{**made_up("a", True), "set": "marketplace"}]
    check("no package built for the version holds the window back", refused(lambda: window_with(table, none)))
    unnamed = copy.deepcopy(result)
    unnamed["revision"]["upstream"] = "x/y@None"
    check("an unnamed upstream commit holds the window back", refused(lambda: window_with(table, unnamed)))
    print(f"selftest: {len(failures)} failed")
    return 1 if failures else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    engine = argparse.ArgumentParser(add_help=False)
    engine.add_argument("--engine", required=True, help="path to the codewhale binary to measure")
    engine.add_argument("--engine-kind", choices=["installed", "source-build"], default="source-build")
    engine.add_argument("--node", help="Node binary for the plugin host and the client test (default: the first on PATH)")
    engine.add_argument("--jobs", type=int, default=4)
    engine.add_argument("--work-dir", help="parent of the throwaway homes")
    engine.add_argument("--keep", help="copy each package's throwaway home here afterwards")
    getting = argparse.ArgumentParser(add_help=False)
    getting.add_argument("--dsh-version", default="latest", help="an exact DSH version or a dist-tag")
    getting.add_argument("--marketplace", default=str(MARKETPLACE))
    getting.add_argument("--newest", action=argparse.BooleanOptionalAction, default=True, help="also take the newest version of each marketplace package")
    running = argparse.ArgumentParser(add_help=False)
    running.add_argument("--out", required=True)
    running.add_argument("--only", action="append", default=[], help="survey only this package (repeatable)")
    running.add_argument("--online", action="store_true", help="let each Engine fetch npm dependencies itself")
    running.add_argument("--activation-timeout", type=float, default=30)
    fetch = sub.add_parser("fetch", parents=[engine, getting])
    fetch.add_argument("--into", required=True, help="fresh directory for the inputs")
    run = sub.add_parser("run", parents=[engine, running])
    run.add_argument("--inputs", required=True)
    both = sub.add_parser("all", parents=[engine, getting, running])
    both.add_argument("--work", required=True, help="fresh directory; the inputs go in its `inputs` folder")
    head = sub.add_parser("head", parents=[engine])
    head.add_argument("--upstream", required=True, type=Path, help="DSH mirror with origin/master")
    head.add_argument("--out", required=True, help="Ops suite receipt")
    head.add_argument("--inputs", help="replay a matching fetch offline from a trusted local cache")
    head.set_defaults(online=False, activation_timeout=30, only=[], marketplace=str(MARKETPLACE), newest=False)
    advance = sub.add_parser("advance")
    advance.add_argument("--result", required=True)
    advance.add_argument("--accept-losses", action="store_true", help="move although a package that used to activate no longer does")
    sub.add_parser("selftest")
    args = parser.parse_args()
    if hasattr(args, "engine"):
        executable = shutil.which(os.path.expanduser(args.engine))
        if not executable:
            raise SystemExit(f"Engine executable unavailable: {args.engine}")
        args.engine = str(Path(executable).resolve())
    return {"head": cmd_head, "fetch": cmd_fetch, "run": cmd_run, "all": cmd_all, "advance": cmd_advance, "selftest": cmd_selftest}[args.command](args)


if __name__ == "__main__":
    sys.exit(main())
