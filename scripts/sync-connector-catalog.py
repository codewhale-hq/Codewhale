#!/usr/bin/env python3
"""Write the connector catalog that ships inside the Engine.

The marketplace owns the list of remote MCP servers (connections/catalog.json)
and what the last live check of each one found (connections/qualification). The
Platform serves it at GET /api/connectors/catalog. This copy has the same shape,
plus the date of the marketplace commit, and is what the Engine shows until it
has read that address. `sharedClient` is not served: it names the services that
connections/shared-client-review.json allows to use the hosted client document
without promising to name themselves, and the sign-in service each was checked
with.

  python3 scripts/sync-connector-catalog.py --marketplace <checkout> [--revision <ref>]
      Rewrite the copy from <ref> (default HEAD).
  python3 scripts/sync-connector-catalog.py --check [--marketplace <checkout>]
      Compare the copy with the commit it names. Without a checkout, only its
      own form and digest are verified.

A server whose last check failed is named in `withheld` and never offered.
`qualified` needs a live check of the same address. Only committed files are
read; nothing is fetched, installed or run.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import ipaddress
import json
from pathlib import Path
import re
import subprocess
import unicodedata
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "crates/engine/assets/connector-catalog.json"
REPOSITORY = "https://github.com/codewhale-hq/codewhale-plugin-marketplace"
OFFERED = {"qualified", "needs-sign-in", "needs-read", "documented"}
AUTH = {"none", "oauth", "bearer"}
REFUSED_TOKEN_HEADERS = {
    "host", "cookie", "set-cookie", "content-type", "content-length",
    "content-encoding", "accept", "accept-encoding", "user-agent",
    "connection", "keep-alive", "transfer-encoding", "te", "trailer",
    "upgrade", "expect", "origin", "referer", "forwarded", "via",
}
REFUSED_TOKEN_HEADER_PREFIXES = ("mcp-", "proxy-", "sec-", "x-forwarded-", "cf-")


def token_of(entry, label):
    raw = entry.get("token")
    if raw is None:
        return None
    if entry.get("auth") != "bearer" or not isinstance(raw, dict):
        raise SystemExit(f"{label} describes a key it does not take")
    url = address(raw.get("url"), f"{label} token page")
    raw_headers = raw.get("headers")
    if raw_headers is None:
        return {"url": url}
    if not isinstance(raw_headers, list) or not (1 <= len(raw_headers) <= 4):
        raise SystemExit(f"{label} names a header a key cannot be sent in")
    seen, headers = set(), []
    for item in raw_headers:
        if not isinstance(item, dict) or set(item) - {"name", "scheme", "label"}:
            raise SystemExit(f"{label} names a header a key cannot be sent in")
        name = item.get("name")
        scheme = item.get("scheme", "")
        header_label = item.get("label", "")
        if not all(isinstance(v, str) for v in (name, scheme, header_label)):
            raise SystemExit(f"{label} names a header a key cannot be sent in")
        lower = name.lower()
        if (not re.fullmatch(r"[A-Za-z][A-Za-z0-9-]{0,63}", name)
                or lower in REFUSED_TOKEN_HEADERS
                or lower.startswith(REFUSED_TOKEN_HEADER_PREFIXES)
                or lower in seen
                or (scheme and not re.fullmatch(r"[A-Za-z][A-Za-z0-9._-]{0,31}", scheme))
                or (header_label and (len(header_label) > 40 or hidden(header_label)))):
            raise SystemExit(f"{label} names a header a key cannot be sent in")
        seen.add(lower)
        headers.append({
            "name": name,
            **({"scheme": scheme} if scheme else {}),
            **({"label": header_label.strip()} if header_label.strip() else {}),
        })
    if len(headers) == 1 and headers[0]["name"].lower() == "authorization" and headers[0].get("scheme", "").lower() == "bearer":
        return {"url": url}
    if len(headers) > 1 and any("label" not in header for header in headers):
        raise SystemExit(f"{label} takes several keys and does not say which is which")
    return {"url": url, "headers": headers}


def hidden(value):
    return any(unicodedata.category(char) in {"Cc", "Cf", "Zl", "Zp"} for char in value)


def text(value, label, limit):
    clean = value.strip() if isinstance(value, str) else ""
    if not clean or len(clean) > limit or hidden(clean):
        raise SystemExit(f"{label} is missing, too long, or carries hidden characters")
    return clean


def is_local(host):
    host = (host or "").rstrip(".").lower()
    try:
        return not ipaddress.ip_address(host).is_global
    except ValueError:
        return "." not in host or host.endswith(".localhost")


def address(value, label):
    parsed = urlsplit(value) if isinstance(value, str) else urlsplit("")
    if (parsed.scheme != "https" or not parsed.hostname or parsed.username is not None
            or parsed.password is not None or parsed.fragment or re.search(r"\s", value)
            or not value.isascii() or is_local(parsed.hostname)):
        raise SystemExit(f"{label} is not a plain public https address")
    return value


def utc(value):
    moment = datetime.fromisoformat(value.replace("Z", "+00:00")).astimezone(timezone.utc)
    return f"{moment:%Y-%m-%dT%H:%M:%S}.{moment.microsecond // 1000:03d}Z"


def digest(entries):
    canonical = json.dumps(entries, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(canonical.encode()).hexdigest()


def shared_clients(review, entries, withheld):
    listed = {entry["id"]: entry for entry in entries}
    records = review.get("list") if isinstance(review, dict) else {}
    if not isinstance(records, dict):
        raise SystemExit("the shared client record has no list")
    clients = []
    for name, record in sorted(records.items()):
        if name in withheld:
            continue
        entry = listed.get(name)
        if not entry or not isinstance(record, dict) or entry["url"] != record.get("url"):
            raise SystemExit(f"the shared client record for {name} is not for a listed address")
        if entry["auth"] != "oauth":
            raise SystemExit(f"the shared client record for {name} is not for an OAuth service")
        text(record.get("reason"), f"shared client {name} reason", 1000)
        issuer = address(record.get("issuer"), f"shared client {name} issuer")
        if "?" in issuer or "#" in issuer:
            raise SystemExit(f"shared client {name} issuer has a query or fragment")
        clients.append({"id": name, "url": record["url"], "issuer": issuer})
    return clients


def document(catalog, receipts, commit, committed_at, review=None):
    entries, withheld, seen = [], [], set()
    for entry in catalog["connections"]:
        name = entry.get("id")
        if not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9-]{1,63}", name):
            raise SystemExit(f"connection {name!r} is not a lower-case id")
        if name in seen:
            raise SystemExit(f"connection {name} is listed twice")
        seen.add(name)
        if entry.get("status") == "failed":
            withheld.append(name)
            continue
        for field, allowed in (("status", OFFERED), ("auth", AUTH)):
            if entry.get(field) not in allowed:
                raise SystemExit(f"connection {name} has {field} {entry.get(field)!r}")
        tools = entry.get("enabledTools") or []
        if len(tools) > 64 or not all(isinstance(tool, str) and re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", tool) for tool in tools):
            raise SystemExit(f"connection {name} names an invalid tool")
        url = address(entry.get("url"), f"connection {name} url")
        token = token_of(entry, f"connection {name}")
        receipt = receipts.get(name)
        if receipt and receipt.get("url") != url:
            receipt = None
        if entry["status"] == "qualified" and (not receipt or receipt.get("kind") != "live"):
            raise SystemExit(f"connection {name} is called qualified without a live check of its address")
        entries.append({
            "id": name,
            "name": text(entry.get("name"), f"connection {name} name", 80),
            "url": url,
            "auth": entry["auth"],
            **({"token": token} if token else {}),
            "status": entry["status"],
            **({"checkedAt": utc(receipt["ran_at"])} if receipt else {}),
            "category": text(entry.get("category"), f"connection {name} category", 32),
            "summary": text(entry.get("summary"), f"connection {name} summary", 280),
            "docs": address(entry.get("docs"), f"connection {name} docs"),
            **({"note": text(entry["note"], f"connection {name} note", 400)} if entry.get("note") else {}),
            **({"enabledTools": tools} if tools else {}),
            "featured": entry.get("featured") is True,
        })
    if not entries:
        raise SystemExit("the marketplace lists no connection to offer")
    entries.sort(key=lambda entry: entry["id"])
    return {
        "schema": 1,
        "revision": digest(entries),
        "source": {"repository": REPOSITORY, "commit": commit, "committedAt": utc(committed_at)},
        "sharedClient": shared_clients(review, entries, withheld),
        "connections": entries,
        "withheld": sorted(withheld),
    }


def git(checkout, *arguments):
    return subprocess.run(["git", *arguments], cwd=checkout, check=True, capture_output=True, text=True).stdout


def from_marketplace(checkout, revision):
    try:
        commit = git(checkout, "rev-parse", "--verify", f"{revision}^{{commit}}").strip()
    except subprocess.CalledProcessError:
        raise SystemExit(f"{checkout} does not have commit {revision}; fetch it and retry") from None
    receipts = {}
    for path in git(checkout, "ls-tree", "-r", "--name-only", commit, "connections/qualification/").splitlines():
        if path.endswith(".json"):
            receipt = json.loads(git(checkout, "show", f"{commit}:{path}"))
            if receipt.get("id") and receipt.get("ran_at"):
                receipts[receipt["id"]] = receipt
    catalog = json.loads(git(checkout, "show", f"{commit}:connections/catalog.json"))
    review = json.loads(git(checkout, "show", f"{commit}:connections/shared-client-review.json"))
    return document(catalog, receipts, commit, git(checkout, "show", "-s", "--format=%cI", commit).strip(), review)


def render(value):
    return json.dumps(value, indent=2, ensure_ascii=False) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--marketplace", type=Path)
    parser.add_argument("--revision", default="HEAD")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    if args.check:
        written = OUTPUT.read_text()
        held = json.loads(written)
        commit = held["source"]["commit"]
        if held["revision"] != digest(held["connections"]) or render(held) != written:
            raise SystemExit("The bundled connector catalog was edited by hand: run scripts/sync-connector-catalog.py.")
        if not args.marketplace:
            print(f"Bundled connector catalog: form and digest verified; not compared with marketplace {commit}")
            return
        if render(from_marketplace(args.marketplace, commit)) != written:
            raise SystemExit(f"The bundled connector catalog does not match marketplace {commit}: run scripts/sync-connector-catalog.py, review, and rebuild.")
        print(f"Bundled connector catalog matches marketplace {commit}")
        return
    if not args.marketplace:
        parser.error("--marketplace is required to write the copy")
    catalog = from_marketplace(args.marketplace, args.revision)
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(render(catalog))
    commit = catalog["source"]["commit"]
    print(f"Wrote {len(catalog['connections'])} connections from marketplace {commit} to {OUTPUT}")
    if not git(args.marketplace, "branch", "-r", "--contains", commit).strip():
        print(f"{commit} is on no remote-tracking branch; push it before a release names it")


if __name__ == "__main__":
    main()
