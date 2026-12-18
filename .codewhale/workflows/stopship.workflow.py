def _require_approve(stage, output):
    first = (output or "").lstrip().splitlines()
    if not first or first[0].strip() != "APPROVE":
        raise RuntimeError(f"stopship stage `{stage}` did not return APPROVE")
    return output


async def main(_args):
    phase("Acceptance chain")

    explore = _require_approve(
        "explore-runtime",
        await task(
            label="explore-runtime",
            type="explore",
            role="explore",
            write_authority="read_only",
            prompt=(
                "Verify the runtime release-orchestration owners across .codewhale/fleets/stopship.toml, "
                "crates/cli/src/lib.rs, crates/workflow/src/role_resolve.rs, "
                "crates/engine/src/tools/workflow/mod.rs, and crates/lane/src/runtime.rs using `grep_files`. "
                "Return APPROVE or BLOCK on the first line followed by concise SOURCE EVIDENCE citations. Read-only."
            ),
        ),
    )

    plan = _require_approve(
        "plan-verification",
        await task(
            label="plan-verification",
            type="implement",
            role="implement",
            write_authority="read_only",
            allowed_tools=[],
            prompt=(
                "Using only the promoted explore evidence below, produce a no-edit verification PLAN. "
                "Return APPROVE or BLOCK on the first line.\n\n"
                f"SOURCE EVIDENCE:\n{explore}"
            ),
        ),
    )

    review = _require_approve(
        "review-contract",
        await task(
            label="review-contract",
            type="reviewer",
            role="reviewer",
            write_authority="read_only",
            allowed_tools=[],
            prompt=(
                "Review the promoted verification PLAN below against its citations. "
                "Return APPROVE or BLOCK on the first line followed by EVIDENCE REVIEW.\n\n"
                f"PLAN:\n{plan}"
            ),
        ),
    )

    verify = _require_approve(
        "verify-receipts",
        await task(
            label="verify-receipts",
            type="test",
            role="test",
            write_authority="read_only",
            allowed_tools=[],
            prompt=(
                "Statically verify the promoted review report below. "
                "Return APPROVE or BLOCK on the first line followed by EVIDENCE MATRIX.\n\n"
                f"REVIEW:\n{review}"
            ),
        ),
    )

    receipt = _require_approve(
        "release-receipt",
        await task(
            label="release-receipt",
            type="general",
            role="release_lead",
            write_authority="read_only",
            allowed_tools=[],
            prompt=(
                "Produce the final acceptance receipt from the verified evidence below. "
                "Return APPROVE or BLOCK on the first line followed by FINAL RECEIPT.\n\n"
                f"VERIFICATION:\n{verify}"
            ),
        ),
    )

    return {
        "id": "stopship-release-acceptance",
        "explore": explore,
        "plan": plan,
        "review": review,
        "verify": verify,
        "receipt": receipt,
    }
