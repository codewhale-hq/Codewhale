async def main(_args):
    phase("Long work")
    results = await parallel([
        task(
            label="slow-1",
            type="explore",
            prompt="If a foreground shell tool is available, first run `sleep 60`; otherwise state that limitation. Then thoroughly inventory crates/tui/src file names (read-only) and return a count.",
        ),
        task(
            label="slow-2",
            type="explore",
            prompt="If a foreground shell tool is available, first run `sleep 60`; otherwise state that limitation. Then thoroughly inventory crates/config/src file names (read-only) and return a count.",
        ),
        task(
            label="slow-3",
            type="explore",
            prompt="If a foreground shell tool is available, first run `sleep 60`; otherwise state that limitation. Then thoroughly inventory docs/ markdown titles (read-only) and return a count.",
        ),
    ])

    phase("Unreachable if cancelled")
    return {"scenario": "WF-A4", "results": results}
