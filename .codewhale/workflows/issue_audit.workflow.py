async def main(_args):
    phase("Parallel audit")
    code_audit, test_audit, docs_audit = await parallel([
        task(
            label="code-audit",
            type="review",
            write_authority="read_only",
            prompt="Inspect the implementation under crates/ for correctness and regression risk. Read-only.",
        ),
        task(
            label="test-audit",
            type="verifier",
            write_authority="read_only",
            prompt="Inspect targeted tests under crates/ and tests/ and identify missing verification. Read-only.",
        ),
        task(
            label="docs-audit",
            type="review",
            write_authority="read_only",
            prompt="Check whether docs/ or release notes should mention the change. Read-only.",
        ),
    ])

    phase("Synthesize")
    summary = await task(
        label="synthesize-release-risk",
        type="review",
        write_authority="read_only",
        prompt=(
            "Combine specialist findings into a release-ready risk summary.\n\n"
            f"code-audit:\n{code_audit or '(missing)'}\n\n"
            f"test-audit:\n{test_audit or '(missing)'}\n\n"
            f"docs-audit:\n{docs_audit or '(missing)'}"
        ),
    )
    return {
        "id": "issue-audit",
        "code_audit": code_audit,
        "test_audit": test_audit,
        "docs_audit": docs_audit,
        "summary": summary,
    }
