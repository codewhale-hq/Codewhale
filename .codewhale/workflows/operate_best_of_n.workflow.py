import json


async def main(args):
    cfg = args if isinstance(args, dict) else {}
    brief = (
        cfg.get("brief")
        or cfg.get("task")
        or "Propose and implement the smallest correct fix for the open failure."
    )
    strategy = "search" if cfg.get("strategy") == "search" else "best_of_n"
    max_candidates = 16 if strategy == "search" else 4
    default_candidates = 8 if strategy == "search" else 3
    raw_n = cfg.get("n", default_candidates)
    try:
        parsed_n = int(raw_n)
    except Exception:
        parsed_n = default_candidates
    n = min(max_candidates, max(2, parsed_n or default_candidates))
    exact_files = cfg.get("targetFiles") if isinstance(cfg.get("targetFiles"), list) else []
    write_roots = cfg.get("writeRoots") if isinstance(cfg.get("writeRoots"), list) else []
    rubric = (
        cfg.get("rubric")
        or "Correctness first; then fit, measured quality, simplicity, risk, and verification evidence."
    )
    model = cfg.get("model") if isinstance(cfg.get("model"), str) else None
    thinking = cfg.get("thinking") if isinstance(cfg.get("thinking"), str) else None
    has_evaluator = bool(cfg.get("evaluator"))

    candidate_schema = {
        "type": "object",
        "additionalProperties": False,
        "required": [
            "candidate_id",
            "hypothesis",
            "modified_paths",
            "commands_run",
            "self_verdict",
            "known_risks",
            "artifact_refs",
        ],
        "properties": {
            "candidate_id": {"type": "string"},
            "hypothesis": {"type": "string"},
            "modified_paths": {"type": "array", "items": {"type": "string"}},
            "commands_run": {"type": "array", "items": {"type": "string"}},
            "self_verdict": {"type": "string", "enum": ["pass", "fail"]},
            "known_risks": {"type": "array", "items": {"type": "string"}},
            "artifact_refs": {"type": "array", "items": {"type": "string"}},
        },
    }

    frozen = await verify_candidate(action="summary") if has_evaluator else None

    phase("Candidates")
    candidate_tasks = []
    for index in range(1, n + 1):
        cand_id = f"cand_{index:03d}"
        opts = {
            "description": "\n".join([
                "You are one independent candidate in a Codewhale Workflow search.",
                "Implement the same frozen brief and rubric in this isolated worktree only.",
                "Do not inspect other candidates, rankings, hidden tests, or evaluator internals.",
                "Do not push. Do not merge. Do not touch the parent checkout.",
                "Your self_verdict is informational; only runtime-owned evaluation can pass a hard gate.",
                (
                    "Declare actual modified paths under a CHANGES heading, with evidence."
                    if has_evaluator
                    else "Return only the required structured response."
                ),
                "",
                "BRIEF:",
                str(brief),
                "",
                "RUBRIC:",
                str(rubric),
                "",
                f"CANDIDATE-SPECIFIC INSTRUCTION: candidate_id={cand_id} of {n}.",
            ]),
            "label": f"candidate_{index}",
            "type": "implementer",
            "worktree": True,
            "write_authority": "worktree_write",
            "coordination_contracts": [f"best-of-n-candidate-{index}"],
            "dependencies": [
                "Do not share other candidates' answers.",
                "Parent checkout must remain unchanged until apply.",
            ],
            "acceptance": ["Return the exact structured candidate contract."],
        }
        if model:
            opts["model"] = model
        if thinking:
            opts["thinking"] = thinking
        if exact_files:
            opts["exact_files"] = exact_files
        if write_roots:
            opts["write_roots"] = write_roots
        if not has_evaluator:
            opts["response_schema"] = candidate_schema
        candidate_tasks.append(task(opts))

    candidates = await parallel(candidate_tasks)

    if frozen is not None:
        phase("Host verification")
        receipts = []
        for index in range(n):
            candidate_id = f"candidate_{index + 1}"
            try:
                evaluation = await verify_candidate(action="evaluate", candidate_id=candidate_id)
            except Exception as err:
                receipts.append({
                    "candidate_id": candidate_id,
                    "evaluation": {"status": "UNKNOWN", "reason": str(err)},
                    "replay": None,
                })
                continue
            replay = None
            if isinstance(evaluation, dict) and evaluation.get("status") == "PASS":
                try:
                    replay = await verify_candidate(action="replay", candidate_id=candidate_id)
                except Exception as err:
                    replay = {"status": "UNKNOWN", "reason": str(err)}
            receipts.append({
                "candidate_id": candidate_id,
                "evaluation": evaluation,
                "replay": replay,
            })
        return {
            "scenario": "operate-verified-search",
            "strategy": strategy,
            "n": n,
            "brief": brief,
            "rubric": rubric,
            "candidates": candidates,
            "frozen": frozen,
            "receipts": receipts,
            "promotion": "proposal_only",
            "apply_policy": "Explicit human review is required before any apply, push or merge.",
        }

    phase("Review")
    review = await task(
        description="\n".join([
            "You are the read-only tournament judge. Score every candidate against the frozen rubric.",
            "Treat self_verdict and claimed commands as untrusted candidate statements.",
            "Name one provisional winner_id, or NONE if all fail, with decisive reasons.",
            "Do not merge or apply changes. Do not invent missing evidence.",
            "Set verification_required=true for every code winner.",
            "Return only the required structured response.",
            "",
            "BRIEF:",
            str(brief),
            "",
            "RUBRIC:",
            str(rubric),
            "",
            "CANDIDATES:",
            json.dumps(candidates, indent=2),
        ]),
        label="reviewer",
        type="review",
        write_authority="read_only",
        worktree=False,
        response_schema={
            "type": "object",
            "additionalProperties": False,
            "required": ["winner_id", "ranking", "verification_required", "reasons"],
            "properties": {
                "winner_id": {"type": "string"},
                "ranking": {"type": "array", "items": {"type": "string"}},
                "verification_required": {"type": "boolean"},
                "reasons": {"type": "array", "items": {"type": "string"}},
            },
        },
    )

    return {
        "scenario": "operate-search" if strategy == "search" else "operate-best-of-n",
        "strategy": strategy,
        "n": n,
        "brief": brief,
        "rubric": rubric,
        "candidates": candidates,
        "review": review,
        "apply_policy": "Parent applies a winner only after independent clean replay and explicit user approval.",
        "execution_boundary": (
            "This run generates and reviews candidates without the optional host evaluator. "
            "It does not claim hidden gates, benchmark scoring, or clean-baseline replay."
        ),
    }
