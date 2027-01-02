# Runtime and terminal boundaries

Use the [workspace crate index](../reference/crates.md) for package names and
the [architecture guide](../ARCHITECTURE.md) for the complete dependency map.

| Change | Start here |
| --- | --- |
| Run a turn, call a tool, log a model input | [Engine](../../crates/engine/src/core/engine.rs) owns execution for every client. |
| Share headless behavior across clients | [Runtime](../../crates/runtime/src/lib.rs) exposes modules directly. Keep terminal types out of its API. |
| Request an effect from the terminal | [Host terminal port](../../crates/runtime/src/host_terminal.rs) carries the request across the boundary. |
| Render, handle keys or project progress | [Terminal UI](../../crates/tui/src/tui/ui) owns view state. See [command dispatch](../architecture/command-dispatch.md) and [delegation](../architecture/delegated-coordination.md). |
| Render scrolling output and pointer feedback | [Hot tail](../../crates/tui-support/src/hot_tail.rs), [hover targets](../../crates/tui-support/src/hover_hit.rs) and [hover layer](../../crates/tui-support/src/hover_layer.rs) live in terminal support. |
| Review an installed plugin | [Plugin pages](../PLUGINS.md) separate trust decisions from `/plugin show <name> details`. Show configuration keys without their values. |
| Expose an operation to other clients | [Runtime API](../RUNTIME_API.md) describes the interface in `crates/app-server`. |

The model can call `create_goal` and the user can set an explicit objective
with `/goal`. The host never promotes a task to a goal based on wording.
Keep goal state, cancellation, approvals and spending authority with the
existing runtime owners.

## Launch screen

The launch screen shows the version and workspace. Show the branch when
available and the `(dev)` marker on developer builds when space permits.
Give controls room before growing the mark. On first use, [starter tasks](../../crates/tui/src/tui/discovery.rs)
fill the composer without sending. Keep them visible on short screens
ahead of extra spacing, import notices and release notes. The composer
uses the same input and permission handling as an open session.

## Coordinating checkout writes

The [Git tool](../../crates/engine/src/tools/git_writer.rs) can show checkout
registrations with `{"action":"status"}` and no path. It lists the current
checkout and up to 12 others. Use `git worktree list` for a complete list.
Only the active checkout is checked for changes. Behind counts use local
tracking information.

Native writes, edits and patches queue by checkout. Processes sharing a
private state directory also take a [writer lock](../../crates/runtime/src/workspace_lease.rs)
separate from the session drive lease. Patches lock checkouts in sorted
order. Locks cover the write or rollback even when a caller cancels.
If locking fails, reread the files before retrying. The last writer record
is diagnostic and may outlive a lock. Leave lock files and checkouts intact.

Shell commands, Git staging, external editors, non-Git directories and
clients with separate state directories can still race. Use separate
worktrees for independent writers and stage only your own hunks.

## Check a move

Move private tests with their code. Preserve the model-visible tool catalog,
prompt prefix, recorded events and public commands across a mechanical move.
Exercise the affected interaction through its client, including cancellation
and recovery where applicable.

Run `python3 scripts/check-command-crate-boundaries.py`. The
[module graph](../../scripts/split/module_graph.py) reports paths back into the
UI and compares them to the [baseline](../../scripts/runtime-boundary-baseline.json).
Move shared types down or route effects through the terminal port. After
removing a counted dependency, `python3 scripts/split/module_graph.py --update`
can lower the baseline. It refuses increases.

For build cost, [measure the same edit and test](../BUILD_PERFORMANCE.md)
before and after the move.
