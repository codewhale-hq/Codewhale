# Automatic Workflows

Use direct tools or `agent` for small or single-step work, `/fleet` for
coordinated multi-agent Swarm sessions, and `workflow` when orchestration
benefits from code (parallel fan-outs, staged pipelines, filtering, retries, or
candidate search).

Related docs:

- [Workflow Authoring](WORKFLOW_AUTHORING.md) — Python workflow runtime and `.workflow.py` examples
- [Configuration](CONFIGURATION.md) — `[workflow]` knobs
- [Sandbox](SANDBOX.md) — OS sandbox and VM isolation

## How workflows run

Workflows execute Python scripts inside Codewhale's embedded pure-Rust **Monty**
VM (`codewhale-workflow-py`). Scripts have **no** filesystem, shell, network,
env, or FFI access on any platform; they only call `task()`, `parallel()`,
`asyncio.gather()`, `pipeline()`, `phase()`, `log()`/`print()`, and
`verify_candidate()`. All real file/shell/network work happens inside the
dispatched sub-agents under normal role posture, write-scope claims, worktree
isolation, and parent approval policy.

## Controls & configuration

`[workflow]` in `config.toml`:

| Knob | Default | Meaning |
|------|---------|---------|
| `auto_start_read_only` | `true` | Read-only runs may start without an approval card |
| `require_approval_for_writes` | `true` | Gates elevated workflow launches with an approval card |
| `max_children` / `max_concurrent` / `max_depth` | `0` / `64` / `0` | Total children and depth uncapped at 0; up to 64 live children by default (max 128) |

`/workflow status [run_id]`, `/workflow cancel [run_id]`, `/workflow settings`,
and `/workflows` inspect and control live and completed runs directly from the
run journal (`.codewhale/workflow-runs.jsonl`) without spending a model turn.

## Example scenarios

Checked-in Python workflows live in `.codewhale/workflows/` and
`docs/examples/dogfood-automatic/`:

1. `wf_a1_read_only_audit.workflow.py` — parallel read-only scouts + synthesizer
2. `wf_a2_staged_bugfix.workflow.py` — worktree implementer + verifier
3. `wf_a3_partial_failure_synthesis.workflow.py` — settled partial-failure fan-out
4. `wf_a4_cancel_mid_run.workflow.py` — cancellation mid-run
