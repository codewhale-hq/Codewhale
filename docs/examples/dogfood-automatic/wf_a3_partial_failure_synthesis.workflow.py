import json


def _demo_failure():
    raise RuntimeError("Demonstration: scout B could not produce a result")


async def main(_args):
    phase("Parallel scouts")
    slots = await parallel([
        task(description="Return the string READY_A. Read-only.", label="scout-a", type="explore"),
        _demo_failure,
        task(description="Return the string READY_C. Read-only.", label="scout-c", type="explore"),
    ])

    phase("Synthesize")
    surviving = [s for s in slots if s is not None]
    summary = await task(
        label="synthesizer",
        type="review",
        description="\n".join([
            "Build one operator-facing summary from the surviving scout results.",
            "Explicitly note which parallel slot failed or returned None.",
            f"slot_count={len(slots)} surviving={len(surviving)}",
            "slots_json:",
            json.dumps(slots),
        ]),
    )
    return {
        "scenario": "WF-A3",
        "slots": slots,
        "surviving_count": len(surviving),
        "summary": summary,
    }
