# Workflow Authoring

> **Ordinary single-task delegation does not require a workflow.** Use `agent`
> for a bounded task or `/fleet` for coordinated multi-agent Swarm mode. Use a
> Workflow when the orchestration itself is code: parallel fan-outs, staged
> pipelines, retries, filtering, cross-checking, or candidate search.

Workflow scripts are **Python** programs executed inside `codewhale-workflow-py`
using Pydantic's pure-Rust **Monty** bytecode VM. The script is a pure
coordinator: it has **zero** filesystem, shell, network, environment, or C-FFI
access on every platform. All real work runs in the sub-agents it dispatches.

## Tool inputs

| Input | When to use |
|-------|-------------|
| `script` | Inline Python workflow source |
| `source_path` | Checked-in `.workflow.py` inside the workspace or `~/.codewhale/workflows` |

Exactly one of `script` or `source_path` is accepted.

## Python runtime surface

| Primitive | Purpose |
|-----------|---------|
| `args` | Invocation JSON arguments (dict, list, scalar, or `None`) |
| `await task(...)` | Dispatch a Fleet/sub-agent worker (`prompt`, `label`, `role`, `profile`, `type`, `model`, `thinking`, `cwd`, `worktree`, `write_authority`, `write_roots`, `exact_files`, `response_schema`, `schema_repair_attempts`, `phase`) |
| `await parallel(items, mode="settled")` | Concurrent fan-out over awaitables (`[task(...), ...]`) or zero-arg callables. Modes: `"settled"` (default, non-fatal failures become `None`), `"fail-fast"` (cancels siblings and raises), `"partial"` (`{"__taskError": ...}`) |
| `await asyncio.gather(...)` | Native concurrent awaiting over `task(...)` coroutines |
| `await pipeline(items, stages, mode="settled")` | Per-item staged async pipeline |
| `phase(title)` | Announce a named workflow phase in the UI and run journal |
| `log(...)` / `print(...)` | Emit progress lines to the run journal and UI |
| `await verify_candidate(...)` | Host-owned verified candidate evaluator (Linux bubblewrap) |

Safe pure-Rust stdlib modules (`json`, `re`, `asyncio`, `collections`,
`itertools`, `functools`, `dataclasses`, `math`, `statistics`, `csv`,
`tomllib`, `hashlib`, `base64`) are available. Any OS call (`os`, `pathlib`
I/O, `time.sleep`, `datetime.now`) fails closed with `PermissionError`.

Return a JSON-serializable value via top-level `return ...`, assigning
`result = ...`, or defining `async def main(args): return ...`.

## Example

```python
async def main(args):
    phase("Audit")
    code_audit, test_audit = await parallel([
        task(label="code-audit", type="review", prompt="Audit crates/ for regressions. Read-only."),
        task(label="test-audit", type="verifier", prompt="Check missing tests. Read-only."),
    ])

    phase("Synthesize")
    summary = await task(
        label="summary",
        type="review",
        prompt=f"Combine findings:\n\nCode:\n{code_audit}\n\nTests:\n{test_audit}",
    )
    return {"summary": summary}
```

## Running checked-in workflows

`codewhale workflow run <name>` resolves `workflows/<name>.workflow.py` and, in
a trusted workspace, `.codewhale/workflows/<name>.workflow.py` (trying both `-`
and `_`). Saved `~/.codewhale/workflows/*.workflow.py` and
`<workspace>/.codewhale/workflows/*.workflow.py` files also appear as `/<name>`
slash commands in the TUI.

## Verification

- `cargo test -p codewhale-workflow-py --locked`
- Checked-in examples: `.codewhale/workflows/*.workflow.py` and `docs/examples/dogfood-automatic/*.workflow.py`
