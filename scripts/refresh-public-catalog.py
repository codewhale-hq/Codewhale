#!/usr/bin/env python3
"""Refresh the built-in public model catalog compiled into Codewhale.

Downloads https://codewhale.net/api/models/catalog.json, validates that it is
a complete public list (the same minimums as check_public_catalog in
crates/engine/src/models_dev_live.rs), and writes the xz-compressed asset plus
its metadata beside crates/engine/src/models_dev_live.rs. The build itself
never uses the network; run this script before a release build.

Usage:
  python3 scripts/refresh-public-catalog.py
  python3 scripts/refresh-public-catalog.py --dry-run
  python3 scripts/refresh-public-catalog.py --input catalog.json \\
      --etag '"fixture"' --fetched-at 2026-12-27T20:00:00Z \\
      --updated-at 2026-12-27T17:45:40Z --dry-run
"""

from __future__ import annotations

import argparse
import hashlib
import json
import lzma
import os
import sys
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_URL = "https://codewhale.net/api/models/catalog.json"
DEFAULT_ASSET = ROOT / "crates" / "engine" / "src" / "models_dev_live" / "builtin_catalog.json.xz"
DEFAULT_META = ROOT / "crates" / "engine" / "src" / "models_dev_live" / "builtin_catalog.meta.json"
USER_AGENT = "CodeWhale-catalog-refresh/1.0 (+https://github.com/codewhale-hq/Codewhale)"
FETCH_TIMEOUT_SECS = 60
MAX_CATALOG_BYTES = 32 * 1024 * 1024
MIN_PUBLIC_PROVIDERS = 200
MIN_PUBLIC_OFFERINGS = 5_000
MIN_PUBLIC_MODELS = 400
XZ_PRESET = 9
UPDATED_HEADER = "x-codewhale-models-updated"


class CatalogError(Exception):
    pass


def parse_rfc3339(value: str, label: str) -> datetime:
    text = value.strip()
    if not text:
        raise CatalogError(f"{label} is empty")
    if text.endswith(("Z", "z")):
        text = text[:-1] + "+00:00"
    try:
        parsed = datetime.fromisoformat(text)
    except ValueError as exc:
        raise CatalogError(f"{label} is not RFC3339: {value!r} ({exc})") from exc
    if parsed.tzinfo is None:
        raise CatalogError(f"{label} has no timezone: {value!r}")
    return parsed.astimezone(timezone.utc).replace(microsecond=0)


def format_utc(moment: datetime) -> str:
    return moment.astimezone(timezone.utc).replace(microsecond=0).strftime("%Y-%m-%dT%H:%M:%SZ")


def fetch(url: str) -> tuple[bytes, str | None, datetime | None]:
    request = urllib.request.Request(
        url,
        headers={
            "User-Agent": USER_AGENT,
            "Accept": "application/json",
        },
        method="GET",
    )
    try:
        with urllib.request.urlopen(request, timeout=FETCH_TIMEOUT_SECS) as response:
            raw = response.read(MAX_CATALOG_BYTES + 1)
            if len(raw) > MAX_CATALOG_BYTES:
                raise CatalogError(f"{url}: response exceeds {MAX_CATALOG_BYTES} bytes")
            etag = response.headers.get("ETag")
            etag = etag.strip() if etag and etag.strip() else None
            updated_raw = response.headers.get(UPDATED_HEADER)
            updated = (
                parse_rfc3339(updated_raw, UPDATED_HEADER) if updated_raw and updated_raw.strip() else None
            )
            return raw, etag, updated
    except urllib.error.HTTPError as exc:
        raise CatalogError(f"{url}: HTTP {exc.code} {exc.reason}") from exc
    except urllib.error.URLError as exc:
        raise CatalogError(f"{url}: {exc.reason}") from exc


def _expect_mapping(value: Any, label: str) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise CatalogError(f"{label} must be an object")
    return value


def _string_field(row: dict[str, Any], field: str, label: str) -> str:
    value = row.get(field, "")
    if not isinstance(value, str):
        raise CatalogError(f"{label}.{field} must be a string")
    return value


def _supports_text_chat(row: dict[str, Any], label: str) -> bool:
    modalities = row.get("modalities")
    if modalities is None:
        return True
    modalities = _expect_mapping(modalities, f"{label}.modalities")
    values: list[bool] = []
    for side in ("input", "output"):
        items = modalities.get(side, [])
        if not isinstance(items, list) or any(not isinstance(item, str) for item in items):
            raise CatalogError(f"{label}.modalities.{side} must be a list of strings")
        values.append(not items or any(item.lower() == "text" for item in items))
    return all(values)


def validate_public_catalog(raw: bytes) -> dict[str, int]:
    try:
        document = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise CatalogError(f"catalog is not valid JSON: {exc}") from exc
    document = _expect_mapping(document, "catalog")
    models = _expect_mapping(document.get("models", {}), "catalog.models")
    providers = _expect_mapping(document.get("providers", {}), "catalog.providers")

    for key, model in models.items():
        _expect_mapping(model, f"catalog.models[{key!r}]")
        _string_field(model, "id", f"catalog.models[{key!r}]")

    provider_count = 0
    offering_count = 0
    for key, provider in providers.items():
        provider = _expect_mapping(provider, f"catalog.providers[{key!r}]")
        provider_id = _string_field(provider, "id", f"catalog.providers[{key!r}]")
        provider_models = _expect_mapping(
            provider.get("models", {}), f"catalog.providers[{key!r}].models"
        )
        for model_key, model in provider_models.items():
            _expect_mapping(model, f"catalog.providers[{key!r}].models[{model_key!r}]")
            _string_field(model, "id", f"catalog.providers[{key!r}].models[{model_key!r}]")
        if not key.strip() or key != provider_id:
            continue
        count = 0
        for model_key, model in provider_models.items():
            if (
                model_key.strip()
                and model_key == model.get("id", "")
                and _supports_text_chat(model, f"catalog.providers[{key!r}].models[{model_key!r}]")
            ):
                count += 1
        if count > 0:
            provider_count += 1
            offering_count += count

    model_count = sum(
        1
        for key, model in models.items()
        if key.strip() and key == model.get("id", "")
    )
    if (
        provider_count < MIN_PUBLIC_PROVIDERS
        or offering_count < MIN_PUBLIC_OFFERINGS
        or model_count < MIN_PUBLIC_MODELS
    ):
        raise CatalogError(
            "incomplete public catalog "
            f"({provider_count} providers, {offering_count} text offerings, "
            f"{model_count} base models; minimums {MIN_PUBLIC_PROVIDERS}/"
            f"{MIN_PUBLIC_OFFERINGS}/{MIN_PUBLIC_MODELS})"
        )
    return {
        "providers": provider_count,
        "offerings": offering_count,
        "models": model_count,
    }


def write_atomic(path: Path, payload: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.tmp-{os.getpid()}")
    temporary.write_bytes(payload)
    os.replace(temporary, path)


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--url", default=DEFAULT_URL, help="catalog URL to download")
    parser.add_argument("--input", type=Path, help="read catalog JSON from this local file")
    parser.add_argument("--etag", help="ETag for --input (defaults to sha256 of the input)")
    parser.add_argument("--fetched-at", help="RFC3339 fetch time for --input (defaults to now)")
    parser.add_argument("--updated-at", help="RFC3339 refresh time for --input")
    parser.add_argument("--asset", type=Path, default=DEFAULT_ASSET, help="compressed xz output path")
    parser.add_argument("--meta", type=Path, default=DEFAULT_META, help="metadata JSON output path")
    parser.add_argument("--dry-run", action="store_true", help="validate and print, do not write")
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    source_url = args.url
    try:
        if args.input is not None:
            raw = args.input.read_bytes()
            if len(raw) > MAX_CATALOG_BYTES:
                raise CatalogError(f"{args.input}: file exceeds {MAX_CATALOG_BYTES} bytes")
            etag = args.etag.strip() if args.etag and args.etag.strip() else None
            if etag is None:
                etag = f'"sha256-{hashlib.sha256(raw).hexdigest()}"'
            fetched_at = (
                parse_rfc3339(args.fetched_at, "--fetched-at")
                if args.fetched_at
                else datetime.now(timezone.utc).replace(microsecond=0)
            )
            updated_at = (
                parse_rfc3339(args.updated_at, "--updated-at") if args.updated_at else None
            )
        else:
            raw, etag, updated_at = fetch(source_url)
            if etag is None:
                raise CatalogError(f"{source_url}: response has no ETag")
            if updated_at is None:
                raise CatalogError(f"{source_url}: response has no {UPDATED_HEADER}")
            fetched_at = (
                parse_rfc3339(args.fetched_at, "--fetched-at")
                if args.fetched_at
                else datetime.now(timezone.utc).replace(microsecond=0)
            )
        counts = validate_public_catalog(raw)
        compressed = lzma.compress(
            raw, format=lzma.FORMAT_XZ, check=lzma.CHECK_CRC64, preset=XZ_PRESET
        )
        meta = {
            "compression": "xz",
            "compressed_bytes": len(compressed),
            "etag": etag,
            "fetched_at": format_utc(fetched_at),
            "fetched_at_unix": int(fetched_at.timestamp()),
            "models": counts["models"],
            "offerings": counts["offerings"],
            "providers": counts["providers"],
            "sha256": hashlib.sha256(raw).hexdigest(),
            "source_url": source_url,
            "uncompressed_bytes": len(raw),
            "updated_at": format_utc(updated_at) if updated_at else None,
            "updated_at_unix": int(updated_at.timestamp()) if updated_at else None,
        }
        metadata_bytes = (
            json.dumps(meta, indent=2, sort_keys=True, ensure_ascii=True) + "\n"
        ).encode("utf-8")
        print(f"source_url={source_url}")
        print(f"etag={etag}")
        print(f"fetched_at={meta['fetched_at']}")
        print(f"updated_at={meta['updated_at']}")
        print(
            "validated: "
            f"providers={counts['providers']} (min {MIN_PUBLIC_PROVIDERS}), "
            f"text_offerings={counts['offerings']} (min {MIN_PUBLIC_OFFERINGS}), "
            f"base_models={counts['models']} (min {MIN_PUBLIC_MODELS})"
        )
        print(
            f"catalog: uncompressed={len(raw)} bytes sha256={meta['sha256']} "
            f"compressed={len(compressed)} bytes"
        )
        if args.dry_run:
            print("dry-run: no files written")
            return 0
        write_atomic(args.asset, compressed)
        write_atomic(args.meta, metadata_bytes)
        print(f"wrote {args.asset}")
        print(f"wrote {args.meta}")
        return 0
    except CatalogError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
