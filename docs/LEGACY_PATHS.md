# Legacy `.deepseek/` compatibility paths — audit & migration status (#3068)

> 阅读简体中文版：[zh_hans/LEGACY_PATHS.md](zh_hans/LEGACY_PATHS.md)。

## v0.10.6 migration decision

Codewhale was renamed from DeepSeek-TUI. Since 0.10.6, the first normal
startup relocates legacy `~/.deepseek/` state into the canonical
`~/.codewhale/` tree once and tells the user what moved. Normal reads and
writes use only `~/.codewhale/` (or an explicit `CODEWHALE_HOME`); the earlier
keep-as-fallback policy is superseded. The legacy directory is never deleted:
moved entries leave `~/.deepseek/`, while copied entries and entries that
collided with existing primary data stay there for the user to review and
remove.

### What moves and how

- Owner: `crates/config/src/legacy_migration.rs` (`migrate_legacy_home_once()`,
  `migrate_legacy_home_and_report()`, `migrate_project_legacy_entry()`). The CLI,
  TUI, and app-server call the one-time home migration at startup; read-only
  diagnostics such as `codewhale doctor` and `codewhale setup --status` do not
  migrate.
- Every top-level legacy entry is considered except `skills` (compatible-root
  discovery input) and OS metadata (`.DS_Store`, `Thumbs.db`). A free
  destination receives the legacy directory or file by rename (or an atomic
  copy when rename is unavailable). When the destination exists, missing
  directory entries are copied without overwriting primary data; merging an
  existing `sessions/` directory skips checkpoint internals.
- Symlinked legacy directories are not transplanted; a linked regular file is
  copied as real content. A primary entry that is a symlink is kept as-is and
  the legacy copy stays available. Copied files keep their permissions, so
  owner-only secret files stay owner-only.
- Partial failures stay on the legacy side and retry on the next launch; when
  entries move or copy, the notice also lists kept-primary entries. An
  incomplete move never creates an empty primary directory that hides legacy
  data.
- Explicit `CODEWHALE_HOME` is an isolation boundary: no migration or fallback
  happens outside that root.
- Project-local legacy copies (`<workspace>/.deepseek/...`) are migrated or
  ignored per entry when that entry is accessed; new writes target
  `<workspace>/.codewhale/...`. Symlinked project legacy entries are refused.
- Secret and private-path protections for `.deepseek` remain in place because
  old key files may stay on disk: `sandbox::read_guard`, credential guards, and
  workspace sandbox policies continue to block access.
- Company-managed system files use `/etc/codewhale/` on Unix and
  `%ProgramData%\Codewhale` on Windows. Legacy `/etc/deepseek/` is no longer
  read; administrators move those files themselves. The platform config-dir
  `deepseek/settings.toml` copy is still migrated on first settings load.
- New homes: `~/.codewhale/mcp_server.toml` for the stdio MCP server settings
  and `~/.codewhale/execpolicy.toml` for shell execpolicy rules. Both are
  covered by the home migration.
- `codewhale doctor` retains a read-only legacy audit (`legacy_state`): it
  compares known state paths and session filenames under `~/.deepseek/` with
  `~/.codewhale/` and never migrates, rewrites, or deletes either tree.
- Compatible harness roots are read-only discovery inputs, not owned migration
  or deletion targets. `~/.deepseek/skills` remains a compatible skills root;
  the home migration skips the `skills` directory.

## v0.9.10 cleanse ledger

This is the release-window decision record for residue that can otherwise look
interchangeable in a text search. A compatibility entry must name the contract
that still requires it; new production code must use a current path.

| Class | Surface | Decision / contract |
|---|---|---|
| DELETE | Retired underwater build-version test override | Removed in `1cc4d1d1b`; the owner test was already deleted and the production-only build version remains authoritative. |
| MIGRATE | Cross-task Agent Mail | `bd998495a` and managed-app `4ff7bc50d` replace guessed event aliases and same-session mailbox conflation with one durable typed runtime protocol. |
| MIGRATE | TUI `status_message` writes | Active residue; touched flows must move to the typed toast/current-state owner. No new writes are allowed. |
| MIGRATE | `.deepseek/` state | Since 0.10.6 startup moves the legacy tree into `~/.codewhale/` once with a user notice. Stored provider aliases remain compatibility decoding. Details are above and below. |
| COMPATIBILITY | `agent_message` transcript/protocol decoding | Persisted transcripts and tool wire values require decoding; it is not the cross-task Agent Mail transport. |
| COMPATIBILITY | Managed runtime envelope schema 1 | Previously persisted/enrolled runner replay; current local Codewhale Agent Mail producer is schema 2 and both normalize to the managed envelope. |
| CURRENT | DeepSeek provider support | A real selectable provider, not product branding; provider-scoped names and configuration remain. |
| CURRENT | Same-session subagent mailbox | Start/status/peek/message/followup/interrupt/wait/cancel stays scoped to a parent runtime session. |
| CURRENT | Web locale dictionaries | The application and documentation routes have no page-local `isZh` branches; new copy continues through dictionaries. |
| CURRENT | Safety, authorization, protocol, persistence, migration, and data-integrity tests | These protect external or durable contracts and are not copy/layout cleanup candidates. |

Snapshot on 2026-08-19: `10,954` Rust `#[test]` attributes under
`crates/tui`, `523` TUI `status_message` source lines, and zero page-local
`isZh` files under `apps/web/app` in the paired managed-app candidate. Counts
are inventory signals, not deletion targets.

## The canonical resolver (use this for new code)

State-dir APIs are exported by `codewhale-config`; their implementation is
`crates/config/src/state_dirs.rs`, migration lives in
`crates/config/src/legacy_migration.rs`, and root selection is in
`crates/paths/src/lib.rs`. The paths in this audit show defaults.
`CODEWHALE_HOME` selects the primary home and prevents migration or fallback
outside that root.

| Symbol | Purpose |
|---|---|
| `CODEWHALE_APP_DIR` / `LEGACY_APP_DIR` | Default directory names from `codewhale-paths`. |
| `codewhale_home()` | Selected primary home, defaulting to `~/.codewhale`. |
| `legacy_deepseek_home()` | Selected legacy home, defaulting to `~/.deepseek`; use only for migration, the read-only doctor audit, and secret/private-path guards. |
| `migrate_legacy_home_once()` / `migrate_legacy_home_and_report()` | One-time startup migration of the legacy home; the reporting form prints the user notice. |
| `migrate_project_legacy_entry(workspace, subdir)` | Migrate one project-local legacy entry when it is accessed; returns the canonical `<workspace>/.codewhale/<subdir>` path. |
| `resolve_state_dir(subdir)` | Read only the canonical primary directory. |
| `ensure_state_dir(subdir)` | Write under the primary home; guarded on-demand relocation still moves an owned legacy subdirectory and reports what moved for direct or headless callers. |
| `system_config_dir()` | Managed policy directory: `/etc/codewhale` on Unix, `%ProgramData%\Codewhale` on Windows. |

Compatible harness roots are read-only discovery inputs, not owned migration
or deletion targets.

## Per-path decisions

| Reference | Routed through the canonical resolver? | Decision |
|---|---|---|
| `crates/config/src/legacy_migration.rs` | n/a (migration owner) | MIGRATE — one-time startup home migration, preserving primary data and retrying partial failures. |
| `config::resolve_state_dir` / `ensure_state_dir` | n/a (the resolver itself) | CURRENT — canonical read/write paths; on-demand relocation stays for direct callers. |
| `crates/skills/src/roots.rs` (`~/.deepseek/skills`) | no — compatible-root enumeration | Keep read-only compatible-root discovery; the home migration skips top-level `skills`. |
| `crates/engine/src/prompts.rs` (`handoff.md`) | yes — `migrate_project_legacy_entry` | MIGRATE — legacy `.deepseek/handoff.md` is copied to `.codewhale/handoff.md` on access; reads use only the canonical file. |
| `crates/engine/src/project_context.rs` | yes — `migrate_project_legacy_entry` | MIGRATE — project `instructions.md` and global `AGENTS.md`/`instructions.md` read only `.codewhale`/`.agents`; root `instructions.md` migrates on load. |
| `crates/runtime/src/workspace_trust.rs` | yes — `ensure_state_dir` | CURRENT — writes under `~/.codewhale`; an old `workspace-trust.json` moves with the home migration. |
| `crates/engine/src/session_manager.rs` | yes — `ensure_state_dir` | CURRENT — canonical session store; missing legacy session files are copied without overwriting primary data, and the home migration moves the legacy directory. |
| `crates/runtime/src/skill_state.rs` | yes — `codewhale_home()` | CURRENT — canonical `~/.codewhale/skills_state.toml`; the legacy file moves with the home migration. |
| `crates/engine/src/tools/skill.rs` | implementation uses skills roots | CURRENT — messages name canonical roots; `~/.deepseek/skills` remains compatible discovery. |
| `crates/snapshot/src/paths.rs` | yes — `resolve_state_dir("snapshots")` | CURRENT — canonical `~/.codewhale/snapshots`; legacy snapshots move with the home migration. |
| `crates/runtime/src/workspace_discovery.rs` | no — workspace file discovery | CURRENT — `.deepseek` stays an always-discoverable workspace dot-directory for `@`-mention/file discovery. |
| `crates/secrets/src/lib.rs` | own one-shot import marker | MIGRATE — legacy secret entries are copied once into the canonical store without replacing existing entries; the legacy store is never read as a normal path. |
| `crates/sandbox/src/read_guard.rs`, `crates/engine/src/tools/credential_paths.rs`, `crates/engine/src/extension_host/supervisor.rs` | no — security guards | KEEP — continue blocking reads of legacy secret/credential/private paths and homes. |
| `crates/tui/src/lib.rs` doctor `legacy_state` | read-only audit | KEEP — reports legacy vs canonical presence and session filename recovery without migrating, rewriting, or deleting. |
| `/etc/deepseek/` managed files | replaced by `system_config_dir()` | MIGRATE — canonical path is `/etc/codewhale/` (`%ProgramData%\Codewhale` on Windows); administrators move system files. |
| `<workspace>/.deepseek/` project state | yes — `migrate_project_legacy_entry` | MIGRATE — project config/notes/anchors/handoff/instructions/commands/state migrate or are ignored per entry; writes always target `.codewhale`. |

## Follow-up source changes

When touching a legacy reference, confirm its current owner and reuse the
canonical resolver or migration helper. Preserve explicit-home isolation,
primary-data precedence, symlink refusal, secret permissions, and security
guards. This document does not authorize moving or deleting another harness's
roots.
