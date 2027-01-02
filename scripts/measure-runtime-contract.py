#!/usr/bin/env python3
"""Measure the provider-free model-facing runtime contract.

Combines the serialized tool catalog and the rendered system prompt into a
single reproducible receipt. No API keys or live providers are required.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys


METRIC_TEST_MODULE = "core::engine::tests"


def metric_test_name(test_name: str) -> str:
    return f"{METRIC_TEST_MODULE}::{test_name}"


def metric_command(test_name: str) -> list[str]:
    exact_test_name = metric_test_name(test_name)
    return [
        "cargo",
        "test",
        "--locked",
        "-p",
        "codewhale-engine",
        "--lib",
        exact_test_name,
        "--",
        "--ignored",
        "--exact",
        "--nocapture",
        "--test-threads=1",
    ]


def run_metric(test_name: str, marker: str) -> dict:
    cmd = metric_command(test_name)
    proc = subprocess.run(cmd, text=True, capture_output=True, check=False)
    sys.stderr.write(proc.stderr)
    if proc.returncode != 0:
        sys.stdout.write(proc.stdout)
        proc.check_returncode()

    combined = proc.stdout.splitlines() + proc.stderr.splitlines()
    if re.search(r"\brunning\s+0\s+tests?\b", "\n".join(combined)):
        sys.stdout.write(proc.stdout)
        raise RuntimeError(
            f"exact library metric test {metric_test_name(test_name)} ran zero tests"
        )
    for line in combined:
        if marker in line:
            return json.loads(line.split(marker, 1)[1])

    sys.stdout.write(proc.stdout)
    raise RuntimeError(
        f"missing {marker.rstrip()} marker from exact library metric test "
        f"{metric_test_name(test_name)}"
    )


def write_tool_facts(metrics: dict, root: Path) -> None:
    inputs = metrics["public_inputs"]
    schemas = inputs["schemas"]
    defaults = inputs["schemaDefaults"]
    expected = set(metrics["modes"]["act"]["active"]["tool_names"]) | {
        "get_goal", "update_goal", "task_shell_wait", "tool_search", "execute_tools"
    }
    if set(schemas) != expected:
        raise ValueError("incomplete runtime schema measurement")
    facts_path = root / "docs/public-surface-facts.json"
    doc_path = root / "docs/TOOL_SURFACE.md"
    facts = json.loads(facts_path.read_text())
    surface = facts["toolSurface"]
    surface["schemas"] = dict(sorted(schemas.items()))
    surface["schemaDefaults"] = dict(sorted(defaults.items()))
    doc = doc_path.read_text()
    for name, fields in schemas.items():
        values = defaults.get(name, {})
        parts = []
        for field in fields:
            key = field.removesuffix("?")
            suffix = f" = {json.dumps(values[key])}" if key in values else ""
            parts.append(f"`{field}{suffix}`")
        summary = ", ".join(parts) or "none"
        doc, count = re.subn(
            rf"^\| `{re.escape(name)}` \| [^|\n]* \|",
            lambda _: f"| `{name}` | {summary} |",
            doc, flags=re.MULTILINE,
        )
        if count != 1:
            raise ValueError(f"expected one input row for {name}, found {count}")
    web_path = root / "web/data/tool-schemas.generated.json"
    web = {
        "version": facts["sourceCandidate"]["version"],
        "schemas": {name: schemas[name] for name in ("read", "write", "edit", "bash")},
    }
    web_path.write_text(json.dumps(web, indent=2, ensure_ascii=False) + "\n")
    facts_path.write_text(json.dumps(facts, indent=2, ensure_ascii=False) + "\n")
    doc_path.write_text(doc)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write-tool-facts", action="store_true",
                        help="Refresh the source tool facts, reference table and website inputs")
    args = parser.parse_args()
    tool_metrics = run_metric(
        "print_mode_tool_catalog_metrics",
        "TOOL_CATALOG_METRICS ",
    )
    prompt_metrics = run_metric(
        "print_mode_runtime_contract_metrics",
        "RUNTIME_CONTRACT_METRICS ",
    )
    representative_context_metrics = run_metric(
        "print_representative_runtime_context_metrics",
        "REPRESENTATIVE_CONTEXT_METRICS ",
    )
    skill_discovery_metrics = run_metric(
        "print_skill_discovery_turn_metrics",
        "SKILL_DISCOVERY_METRICS ",
    )

    receipt = {
        "document_kind": "codewhale.runtime_contract_receipt",
        "schema_version": 1,
        "representative_context": representative_context_metrics,
        "skill_discovery": skill_discovery_metrics,
        "tool_catalog": tool_metrics,
        "system_prompt": prompt_metrics,
    }
    if args.write_tool_facts:
        write_tool_facts(tool_metrics, Path(__file__).resolve().parents[1])
    print(json.dumps(receipt, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
