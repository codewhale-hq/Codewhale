import json


def bounded_int(value, default, low, high):
    try:
        parsed = int(value)
    except Exception:
        parsed = default
    return min(high, max(low, parsed))


def as_list(value):
    return value if isinstance(value, list) else []


def normalize_profile(raw):
    raw = raw if isinstance(raw, dict) else {}
    profile_id = raw.get("profileId")
    if not isinstance(profile_id, str) or not profile_id.strip():
        profile_id = "default_verified_repair"
    return {
        "profileId": profile_id.strip()[:64],
        "contractDepth": "strict" if raw.get("contractDepth") == "strict" else "compact",
        "planPasses": bounded_int(raw.get("planPasses", 1), 0, 0, 2),
        "repairStyle": "broad" if raw.get("repairStyle") == "broad" else "surgical",
        "devReview": bool(raw.get("devReview")),
    }


def with_changes(profile, changes):
    updated = dict(profile)
    updated.update(changes)
    return updated


def build_contract(depth):
    if depth == "strict":
        criteria = [
            "Pass every isolated public gate case with exact JSON stdout contract",
            "Preserve behavior on edge cases, empty inputs, and boundary values",
            "Modify only declared write paths and leave protected tests untouched",
            "Zero unresolved blocking issues in read-only review",
        ]
    else:
        criteria = [
            "Pass isolated public gate cases within declared write scope",
            "Pass clean-baseline replay and read-only review",
        ]
    return {
        "depth": depth,
        "acceptance_criteria": criteria,
        "forbidden_actions": [
            "Do not push, merge, or modify the parent checkout",
            "Do not edit tests, hidden fixtures, or evaluator configuration",
        ],
    }


def evaluation_status(record):
    return (record.get("evaluation") or {}).get("status")


def blockers(record):
    return as_list((record.get("dev_review") or {}).get("blocking_issues"))


def passed_cases(record):
    gates = as_list((record.get("evaluation") or {}).get("gates"))
    return sum([int(gate.get("passed_count") or 0) for gate in gates])


def derive_child_step(parent, slot):
    profile = parent["profile"]
    even = slot % 2 == 0
    if evaluation_status(parent) != "PASS":
        return {
            "signal": "gate_failed",
            "operator": "targeted_gate_repair" if even else "planned_boundary_repair",
            "profile": with_changes(profile, {
                "planPasses": min(2, profile["planPasses"] + (0 if even else 1)),
                "contractDepth": profile["contractDepth"] if even else "strict",
                "repairStyle": "surgical",
            }),
        }
    if blockers(parent):
        return {
            "signal": "dev_review_blocked",
            "operator": "contract_tightening_repair",
            "profile": with_changes(profile, {
                "contractDepth": "strict",
                "repairStyle": "surgical",
                "devReview": True,
            }),
        }
    return {
        "signal": "public_pass",
        "operator": "edge_case_hardening" if even else "footprint_refinement",
        "profile": with_changes(profile, {
            "contractDepth": "strict",
            "repairStyle": "surgical" if even else "broad",
        }),
    }


def build_evidence_packet(record):
    receipt = record.get("evaluation") or {}
    status = str(receipt.get("status") or "UNKNOWN")
    passed = passed_cases(record)
    total = int(receipt.get("test_count") or 0)
    reason = receipt.get("reason")
    issues = blockers(record)
    risks = [str(reason)] if status != "PASS" and reason else []
    feedback = str(receipt.get("public_failure_feedback") or "")[:1600]
    digest = [f"STATUS: {status} ({passed}/{total} public cases)"]
    if reason:
        digest.append(f"REASON: {reason}")
    if feedback:
        digest.append(f"PUBLIC GATE FEEDBACK:\n{feedback}")
    if issues:
        digest.append(f"REVIEW BLOCKERS: {json.dumps(issues)}")
    states = {"PASS": "passed", "FAIL": "failed"}
    artifact_id = receipt.get("artifact_id")
    changed = len(as_list(receipt.get("changed_paths")))
    return {
        "id": f"ev_{record['candidate_id']}",
        "phase": "test" if record["generation"] == 0 else "repair",
        "candidate_id": record["candidate_id"],
        "status": states.get(status, "unverified"),
        "summary": f"{record['candidate_id']} status={status} cases={passed}/{total} files={changed}",
        "artifact_refs": [str(artifact_id)] if artifact_id else [],
        "risk_signals": risks + issues[:3],
        "digest": "\n".join(digest),
    }


def rank_key(record):
    passed = evaluation_status(record) == "PASS"
    changed = (record.get("evaluation") or {}).get("changed_paths")
    return (
        0 if passed and not blockers(record) else 1,
        0 if passed else 1,
        -passed_cases(record),
        len(changed) if isinstance(changed, list) else 999,
        record["candidate_id"],
    )


REVIEW_SCHEMA = {
    "type": "object",
    "additionalProperties": False,
    "required": ["verdict", "blocking_issues", "advisory_notes"],
    "properties": {
        "verdict": {"type": "string", "enum": ["pass", "fail"]},
        "blocking_issues": {"type": "array", "items": {"type": "string"}},
        "advisory_notes": {"type": "array", "items": {"type": "string"}},
    },
}

PLAN_SCHEMA = {
    "type": "object",
    "additionalProperties": False,
    "required": ["plan"],
    "properties": {"plan": {"type": "string"}},
}


async def main(args):
    cfg = args if isinstance(args, dict) else {}
    evaluator = cfg.get("evaluator") if isinstance(cfg.get("evaluator"), dict) else {}
    if cfg.get("strategy") != "search" or not evaluator.get("manifestPath"):
        raise ValueError('Evolution search requires strategy="search" and evaluator.manifestPath')
    brief = str(cfg.get("brief") or "")
    if not brief.strip():
        raise ValueError("Evolution search requires an explicit brief")
    exact_files = as_list(cfg.get("targetFiles"))
    write_roots = as_list(cfg.get("writeRoots"))
    if not exact_files and not write_roots:
        raise ValueError("Evolution search requires bounded writeRoots or targetFiles")
    population = bounded_int(cfg.get("n", 3), 3, 2, 8)
    generations = bounded_int(cfg.get("generations", 2), 2, 2, 3)
    rubric = str(
        cfg.get("rubric")
        or "Correctness on public and held-out contracts first; then minimal diff footprint, edge-case safety, and clear verification evidence."
    )
    model = cfg.get("model") if isinstance(cfg.get("model"), str) else None
    thinking = cfg.get("thinking") if isinstance(cfg.get("thinking"), str) else None
    base_profile = normalize_profile(cfg.get("strategyProfile"))

    def read_only_task(kind, label, sections, schema, repairs):
        opts = {
            "description": "\n\n".join([section for section in sections if section]),
            "label": label,
            "type": kind,
            "allowed_tools": [],
            "schema_repair_attempts": repairs,
            "write_authority": "read_only",
            "worktree": False,
            "response_schema": schema,
        }
        if model:
            opts["model"] = model
        return task(opts)

    async def run_candidate(spec):
        profile = spec["profile"]
        parent = spec["parent"]
        contract = json.dumps(build_contract(profile["contractDepth"]))
        notes = []
        for number in range(1, profile["planPasses"] + 1):
            try:
                planned = await read_only_task(
                    "explore",
                    f"plan_{spec['candidate_id']}_{number}",
                    [
                        "Produce one concise implementation plan for this isolated coding task.",
                        "Do not call tools or edit files. Return JSON matching the schema.",
                        f"BRIEF:\n{brief}",
                        f"CONTRACT:\n{contract}",
                        f"PARENT EVIDENCE:\n{parent['packet']['digest']}" if parent else "",
                        f"PLAN PASS: {number} of {profile['planPasses']}",
                    ],
                    PLAN_SCHEMA,
                    0,
                )
                notes.append(str(planned.get("plan") or "")[:2000])
            except Exception as err:
                notes.append(f"Plan pass {number} skipped: {str(err)[:240]}")

        if parent:
            if profile["repairStyle"] == "surgical":
                style = "Apply the smallest targeted change that resolves the verified failure or blocker without breaking passing behavior."
            else:
                style = "Refactor the target module cleanly to satisfy all contract boundaries while preserving public interfaces."
            start = "\n".join([
                f"SEEDED PARENT: {parent['candidate_id']} (artifact {spec['parent_artifact_id']})",
                "Your worktree already starts from the parent's sealed source files. Read target files before editing.",
                style,
                f"PARENT EVIDENCE:\n{parent['packet']['digest']}",
            ])
        else:
            start = "Implement a clean first-generation solution and declare modified paths under CHANGES."
        sections = [
            "You are an isolated candidate in a host-verified Codewhale search.",
            "Edit only within the declared write scope inside this worktree.",
            "Do not push, merge, touch protected tests, or rely on self-reported test claims.",
            f"BRIEF:\n{brief}",
            f"RUBRIC:\n{rubric}",
            f"CONTRACT:\n{contract}",
            "PLANNING NOTES:\n" + "\n---\n".join(notes) if notes else "",
            start,
            f"CANDIDATE ID: {spec['candidate_id']}",
        ]
        opts = {
            "description": "\n\n".join([section for section in sections if section]),
            "label": spec["candidate_id"],
            "type": "implementer",
            "worktree": True,
            "write_authority": "worktree_write",
            "coordination_contracts": [f"evolution-{spec['candidate_id']}"],
        }
        if model:
            opts["model"] = model
        if thinking:
            opts["thinking"] = thinking
        if exact_files:
            opts["exact_files"] = exact_files
        if write_roots:
            opts["write_roots"] = write_roots
        return await task(opts)

    async def evaluate(spec, output):
        failed = output.get("__taskError") if isinstance(output, dict) else None
        if output is None or failed:
            message = (failed or {}).get("message") or "candidate worker did not complete"
            return {"status": "UNKNOWN", "reason": str(message)}
        try:
            return await verify_candidate(action="evaluate", candidate_id=spec["candidate_id"])
        except Exception as err:
            return {"status": "UNKNOWN", "reason": str(err)}

    async def development_review(spec, evaluation):
        if (
            not spec["profile"]["devReview"]
            or evaluation.get("status") != "PASS"
            or evaluation.get("review_complete") is not True
            or not isinstance(evaluation.get("review_material"), str)
        ):
            return None
        try:
            return await read_only_task(
                "review",
                f"dev_review_{spec['candidate_id']}",
                [
                    "Review this public-gate-verified candidate diff in read-only mode.",
                    "List only concrete defects or contract violations in blocking_issues; put minor style suggestions in advisory_notes.",
                    "Do not call tools.",
                    f"BRIEF:\n{brief}",
                    f"ARTIFACT ID: {evaluation.get('artifact_id')}",
                    f"CHANGED FILES:\n{evaluation['review_material']}",
                ],
                REVIEW_SCHEMA,
                1,
            )
        except Exception as err:
            return {
                "verdict": "fail",
                "blocking_issues": [f"Development review incomplete: {str(err)[:240]}"],
                "advisory_notes": [],
            }

    frozen = await verify_candidate(action="summary")
    records = []
    mutations = []
    parents = []

    for generation in range(generations):
        if generation > 0 and not parents:
            break
        phase(f"Generation {generation}")
        specs = []
        for slot in range(population):
            candidate_id = f"cand_g{generation}_{slot + 1}"
            spec = {
                "candidate_id": candidate_id,
                "parent": None,
                "parent_artifact_id": None,
                "profile": base_profile,
            }
            if generation > 0:
                parent = parents[slot % len(parents)]
                step = derive_child_step(parent, slot)
                staged = await verify_candidate(
                    action="stage_parent",
                    candidate_id=candidate_id,
                    parent_candidate_id=parent["candidate_id"],
                )
                spec["parent"] = parent
                spec["parent_artifact_id"] = staged["parent_artifact_id"]
                spec["profile"] = step["profile"]
                mutations.append({
                    "generation": generation,
                    "child_id": candidate_id,
                    "parent_id": parent["candidate_id"],
                    "parent_artifact_id": staged["parent_artifact_id"],
                    "signal": step["signal"],
                    "operator": step["operator"],
                    "profile": step["profile"],
                })
            specs.append(spec)

        outputs = await parallel([run_candidate(spec) for spec in specs], mode="partial")

        generation_records = []
        for spec, output in zip(specs, outputs):
            evaluation = await evaluate(spec, output)
            record = {
                "candidate_id": spec["candidate_id"],
                "generation": generation,
                "parent_candidate_id": spec["parent"]["candidate_id"] if spec["parent"] else None,
                "parent_artifact_id": spec["parent_artifact_id"],
                "profile": spec["profile"],
                "evaluation": evaluation,
                "dev_review": await development_review(spec, evaluation),
            }
            record["packet"] = build_evidence_packet(record)
            generation_records.append(record)
            records.append(record)

        seedable = [
            record
            for record in generation_records
            if evaluation_status(record) in ("PASS", "FAIL")
            and isinstance(record["evaluation"].get("artifact_id"), str)
        ]
        parents = sorted(seedable, key=rank_key)[:2]

    verified = sorted(
        [record for record in records if evaluation_status(record) == "PASS"],
        key=rank_key,
    )
    winner_id = "NONE"
    replay = None
    review = None

    if verified:
        provisional = verified[0]
        evaluation = provisional["evaluation"]
        phase("Clean-baseline replay")
        try:
            replay = await verify_candidate(
                action="replay",
                candidate_id=provisional["candidate_id"],
            )
        except Exception as err:
            replay = {"status": "UNKNOWN", "reason": str(err)}

        if (
            replay.get("status") == "PASS"
            and replay.get("artifact_id") == evaluation.get("artifact_id")
            and evaluation.get("review_complete") is True
            and isinstance(evaluation.get("review_material"), str)
        ):
            phase("Read-only final review")
            identity = {
                "candidate_id": provisional["candidate_id"],
                "artifact_id": evaluation["artifact_id"],
                "review_material_sha256": evaluation.get("review_material_sha256"),
            }
            try:
                review = dict(await read_only_task(
                    "review",
                    "final_reviewer",
                    [
                        "Perform final read-only review of this candidate after clean public + held-out replay.",
                        "Report true correctness, security, or contract regressions in blocking_issues.",
                        "Keep non-fatal polish items in advisory_notes so valid fixes are not discarded.",
                        "Do not call tools.",
                        f"BRIEF:\n{brief}",
                        f"RUBRIC:\n{rubric}",
                        f"ARTIFACT ID: {evaluation['artifact_id']}",
                        f"REPLAY SUMMARY: status={replay.get('status')} test_count={replay.get('test_count')}",
                        f"COMPLETE CHANGED FILES:\n{evaluation['review_material']}",
                    ],
                    REVIEW_SCHEMA,
                    1,
                ))
                review.update(identity)
                if review.get("verdict") == "pass" and review.get("blocking_issues") == []:
                    winner_id = provisional["candidate_id"]
            except Exception as err:
                review = {
                    "verdict": "fail",
                    "blocking_issues": [f"Final review failed: {str(err)[:300]}"],
                    "advisory_notes": [],
                }
                review.update(identity)

    return {
        "scenario": "operate-verified-evolution",
        "strategy": "search",
        "brief": brief,
        "rubric": rubric,
        "population": population,
        "generations": generations,
        "frozen": frozen,
        "winner_id": winner_id,
        "replay": replay,
        "review": review,
        "candidates": [
            {
                "candidate_id": record["candidate_id"],
                "generation": record["generation"],
                "parent_candidate_id": record["parent_candidate_id"],
                "parent_artifact_id": record["parent_artifact_id"],
                "profile": record["profile"],
                "evaluation": record["evaluation"],
                "dev_review": record["dev_review"],
            }
            for record in records
        ],
        "run_trace": {
            "objective": brief,
            "initial_profile": base_profile,
            "contract": build_contract(base_profile["contractDepth"]),
            "lineage_edges": [
                {
                    "parent": record["parent_candidate_id"],
                    "child": record["candidate_id"],
                    "parent_artifact_id": record["parent_artifact_id"],
                }
                for record in records
                if record["parent_candidate_id"]
            ],
            "strategy_mutations": mutations,
            "evidence_packets": [record["packet"] for record in records],
        },
        "promotion": "proposal_only",
        "apply_policy": "Explicit human review is required before any apply, push, or merge.",
    }
