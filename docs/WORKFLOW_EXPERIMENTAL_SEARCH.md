# Workflow experimental search

Workflow remains the scheduler; Fleet and Runtime still own child routing and
worktrees. The checked-in `.codewhale/workflows/operate_best_of_n.workflow.py` has an
optional host evaluator for completed search candidates. With no `evaluator`
argument, its existing Best-of-N generation and reviewer path runs as before.

## Verified candidate slice

The version 1 JSON spec freezes a clean Git HEAD, objective, write scope,
protected paths, trusted case bundles, Linux bubblewrap policy, and aggregate
evaluation wall-time bound. The clock counts candidate capture, gate execution,
and sealed replay. It pauses during model generation between candidates. Each
receipt records its execution start, remaining-budget deadline and stop reason.
Keep the spec and case bundles outside the candidate repository. A case
bundle is an array of `{"input": ..., "expected": ...}` objects. At least one
public and one held-out gate must each require a nonzero number of cases.

```json
{
  "version": 1,
  "objective": "Increment the input integer",
  "baseline_sha": "<full output of git rev-parse HEAD>",
  "allowed_write_roots": ["candidate.py"],
  "protected_paths": ["tests"],
  "isolation_backend": "linux-bwrap",
  "max_wall_secs": 60,
  "hard_gates": [
    {
      "candidate_argv": ["/usr/bin/python3", "candidate.py"],
      "cases_path": "/trusted/public.json",
      "timeout_secs": 10,
      "min_tests": 1,
      "holdout": false
    },
    {
      "candidate_argv": ["/usr/bin/python3", "candidate.py"],
      "cases_path": "/trusted/heldout.json",
      "timeout_secs": 10,
      "min_tests": 1,
      "holdout": true
    }
  ]
}
```

Invoke the existing `workflow` tool, or use the CLI `workflow-tool --input-json`
equivalent. For `source_path`, place the checked-in Workflow file inside the
active workspace or `~/.codewhale/workflows`; the host hashes the actual loaded
script bytes and compares them with the SHA-256 constants compiled in for the
two checked-in search Workflows, `operate_best_of_n.workflow.py` and
`operate_evolution_search.workflow.py`. The evaluator spec cannot authorize a
Workflow: a spec that tries to name one is refused as an unknown field.
Alternatively, pass that file's exact text as
`script`, as the native E2E below does.

When a checked-in search Workflow changes, calculate its `sha256sum`, update
`AUTHORIZED_WORKFLOW_SHA256` or `AUTHORIZED_EVOLUTION_WORKFLOW_SHA256` in
`verified_candidate/mod.rs`, and run the
repository-script identity test plus `cargo package -p codewhale-engine --locked`.
The repository script paths appear only in the test source, which is excluded
from the published crate.

```json
{
  "action": "run",
  "source_path": ".codewhale/workflows/operate_best_of_n.workflow.py",
  "args": {
    "strategy": "search",
    "brief": "Increment the input integer",
    "n": 2,
    "writeRoots": ["candidate.py"],
    "evaluator": {"manifestPath": "/trusted/evaluator.json"}
  }
}
```

The ordinary model and provider configuration still controls candidate writers.
The host freezes the evaluator before starting the Workflow. Once a candidate
task has terminated successfully, the host verifies its Git common directory
and starting HEAD, seals its complete tree difference, and runs the public
cases. A public PASS is independently materialized and replayed against public
and held-out cases. The Workflow returns each receipt with
`promotion: "proposal_only"`; it does not choose, apply, push, or merge code.

The case bundles are the trusted oracle. The candidate command receives one
JSON input on stdin and emits one JSON value on stdout. The host compares that
value with the frozen expected value and counts the cases it actually ran.
Candidate self-verdicts, shell output, and claimed test counts are never the
oracle. The oracle is read by the host, not imported into the candidate
process. Held-out gates run under `holdout_confidentiality: "feedback_only"`:
candidate-facing receipts report gate verdicts and counts without exposing
held-out case inputs or expected outputs, while per-case replay evidence stays
inside the private host-owned run directory.

## Isolation and retained evidence

Candidate commands run only on Linux with the strict bubblewrap backend.
The capability probe must establish a private network namespace, inaccessible
host marker and actual spec/case paths, writable private scratch, and read-only
sealed source mount.
The process owner applies CPU, address-space, file-size, descriptor and process
limits. The evaluator sets `RLIMIT_NPROC` to 4096, which the maintainer verified
with about 180 existing tasks for the ordinary user. Linux counts the user's
tasks outside the sandbox, so the previous value of 32 prevented bubblewrap
from creating its namespaces. This is a per-evaluator value, not a sandbox-local
process count. PID namespace isolation, `--die-with-parent`, cancellation and
timeout retain the descendant boundary. The probe reports `processes_rlimit:
4096` for the evaluator policy.
The evaluator clears the host environment and closes inherited file
descriptors before the sandbox starts. Missing bubblewrap or an unsuccessful
probe rejects the run.

The private run-owned directory (mode 0700 on Unix) is reported as `run_root` and named
`codewhale-evaluator-workflow_*` in the system temporary directory. It retains
the frozen baseline blobs, sealed artifact manifests and blobs, manifest,
receipts, and bounded stdout/stderr logs so evidence remains reviewable after
the writer worktree disappears. Fleet/Runtime own writer worktrees and their
normal cleanup; the evaluator never deletes them. Each evaluation's
materialized candidate and scratch directories use temporary directory
ownership and are removed when the evaluation ends, including on failure or
cancellation. An unsuccessful freeze removes the new run directory. After
archiving evidence, the operator
may delete that exact run directory; restart cleanup must identify the
`manifest.json` run id before removing anything. There is no automatic
cross-process replay API in this slice.

The sealed artifact records added, modified, deleted, binary, and
executable-mode source changes. Its frozen capture policy excludes untracked
files under the root `target/` directory and untracked files in any
`__pycache__/` directory; these generated paths are listed in artifact and
receipt provenance and are not materialized for replay. Tracked files and
protected paths are always captured, even in those directories. Other ignored
files, including out-of-scope writes, remain subject to the normal scope check.
Excluded generated files still pass file-type and hardlink checks before the
capture policy omits their content.
The candidate tree hash covers the included source tree; the artifact manifest
hash also covers the exclusion list. Receipts bind spec, baseline Git SHA and
tree identity, case bundle
hashes, artifact and candidate tree hashes, sandbox probe, and native binary
SHA256, plus bubblewrap and gate executable hashes. Per-case receipts include
the resolved sandbox command, exit/stop reason, and log paths. Replays compare
identities against the frozen spec and prior receipt.
Missing or conflicting evidence yields `UNKNOWN`, `REJECTED`, or an explicit
error, never a PASS.

Limits are 4 MiB per file, 64 MiB for the baseline or candidate tree, 8 MiB
of changed content, 4,096 included files, 36,864 scanned files, 256 cases per
gate, and at most 12 gates.
The sandbox has per-process and per-case bounds; there is no aggregate scratch
or host-memory quota. Windows, macOS, and Linux hosts without working
bubblewrap are unsupported for this evaluator. A candidate can run only an
absolute executable with one repo-relative program path argument in this
version. These restrictions deliberately keep the trusted execution surface
small.

Policy genomes, mutation, selection, strategy transfer, model-turn planning,
and promotion research remain separate from this evaluator.

## Repairing a candidate over several generations

`.codewhale/workflows/operate_evolution_search.workflow.py` runs the same
evaluator for two or three generations. Each later candidate starts from the
sealed files of an earlier one, together with that candidate's public gate
feedback, and repairs or hardens it. The recipe owns ranking, planning and
review; the host only checks and copies sealed files.

```json
{
  "action": "run",
  "source_path": ".codewhale/workflows/operate_evolution_search.workflow.py",
  "args": {
    "strategy": "search",
    "brief": "Increment the input integer",
    "n": 3,
    "generations": 2,
    "writeRoots": ["candidate.py"],
    "evaluator": {"manifestPath": "/trusted/evaluator.json"}
  }
}
```

`n` is 2 to 8 candidates per generation (default 3) and `generations` is 2 or 3
(default 2). The optional `strategyProfile` accepts `contractDepth`
(`compact` or `strict`), `planPasses` (0 to 2, default 1), `repairStyle`
(`surgical` or `broad`) and `devReview`. Every candidate is one writing agent,
plus one read-only agent per planning pass and one if `devReview` is on, so the
largest settings can start about a hundred agents.

The recipe calls `verify_candidate(action="stage_parent", candidate_id=...,
parent_candidate_id=...)` before it starts a child. Only an in-scope `PASS` or
`FAIL` parent qualifies. When the child's worktree is created, the host checks
that it is a clean worktree of the frozen repository at `baseline_sha`,
re-verifies the parent's sealed manifest, scope and file hashes, and copies the
parent's changes in before the agent starts. A link in the path stops the copy.
A child whose parent was staged but never copied, or that was evaluated from a
different worktree, is refused. Evaluation and replay receipts record
`parent_artifact_ids`.

A candidate is named in `winner_id` only after a public PASS, a clean public
and held-out replay of the same artifact, and a final read-only review with no
blocking issue. Otherwise it is `NONE`. Every outcome stays `proposal_only`.

For a repeatable Linux run using a local scripted provider, a synthetic Git
workspace, both public and held-out cases, and the real CLI entry:

```sh
python3 scripts/e2e/verified-candidate-native-e2e.py \
  --codewhale target/debug/codewhale \
  --workflow-source .codewhale/workflows/operate_best_of_n.workflow.py \
  --source-sha "$(git rev-parse HEAD)" \
  --output /tmp/codewhale-evaluator-native-e2e-new
```

The output directory must be absent before the run. Its `receipt.json`, CLI
logs, provider request ledger, and copied `sealed-evidence/` allow the result
to be inspected and repeated with a fresh output path.
