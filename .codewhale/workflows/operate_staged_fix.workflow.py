async def main(args):
    cfg = args if isinstance(args, dict) else {}
    target = cfg.get("target") or "docs/AUTOMATIC_WORKFLOWS.md"
    change = (
        cfg.get("change")
        or "Add a one-line note that example scenarios live in docs/examples/dogfood-automatic/."
    )

    phase("Implement")
    implement = await task(
        label="implementer",
        type="implementer",
        worktree=True,
        write_authority="worktree_write",
        exact_files=[target],
        coordination_contracts=["wf-a2-doc-fix"],
        dependencies=["The parent workspace must remain unchanged."],
        acceptance=[
            f"Only {target} changes in the isolated worktree.",
            "The handoff reports the exact path and diff summary.",
        ],
        prompt="\n".join([
            f"Edit only {target}.",
            str(change),
            "Keep the change minimal and reversible. Do not push. Do not touch unrelated files.",
            "Return: path edited, unified-diff summary, worktree path if any.",
        ]),
    )

    phase("Verify")
    verify = await task(
        label="verifier",
        type="verifier",
        worktree=False,
        prompt="\n".join([
            "Read the implementer result and validate its reported path and diff summary.",
            "Confirm the intended one-line clarification was made only in the isolated worktree.",
            "Confirm the parent workspace remains unchanged until an explicit apply or merge.",
            "Do not implement further edits. Return PASS/FAIL with evidence.",
            "",
            "implementer_result:",
            str(implement or "(missing)"),
        ]),
    )

    return {
        "scenario": "WF-A2",
        "target": target,
        "implement": implement,
        "verify": verify,
    }
