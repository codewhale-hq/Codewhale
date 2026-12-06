async def main(args):
    cfg = args if isinstance(args, dict) else {}
    phase("Scout")
    crates, unsafe_hits, unwrap_hits = await parallel([
        task(
            label="map crates",
            type="explore",
            prompt="Read Cargo.toml workspace members and crates/*/Cargo.toml. Return a short bullet list of crate names and purposes. Read-only.",
        ),
        task(
            label="scan unsafe",
            type="explore",
            prompt="Search for `unsafe` in crates/**/*.rs (exclude target). Summarize count and notable hot paths. Read-only; no edits.",
        ),
        task(
            label="scan unwrap",
            type="explore",
            prompt="Search for `.unwrap(` and `.expect(` in crates/tui and crates/engine (if present). Note densest files. Read-only.",
        ),
    ])

    phase("Synthesize")
    summary = await task(
        label="audit summary",
        type="review",
        prompt="\n".join([
            "Synthesize a concise security/reliability audit from these scout results.",
            "Filter None/failed scouts. Group by severity. No file edits.",
            "",
            "crates:",
            str(crates or "(missing)"),
            "",
            "unsafe:",
            str(unsafe_hits or "(missing)"),
            "",
            "unwrap:",
            str(unwrap_hits or "(missing)"),
        ]),
    )
    return {
        "scenario": "WF-A1",
        "goal": cfg.get("goal", "read-only repo audit"),
        "summary": summary,
    }
