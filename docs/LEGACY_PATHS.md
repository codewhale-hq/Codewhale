# Legacy `.deepseek/` compatibility paths

> 阅读简体中文版：[zh_hans/LEGACY_PATHS.md](zh_hans/LEGACY_PATHS.md)。

For upgrade and recovery steps, see [moving from DeepSeek TUI](REBRAND.md).

## v0.10.6 migration decision

Codewhale was renamed from DeepSeek-TUI. After the 0.10.6 rename, the first normal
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

## Checking a change

Exercise the primary-only, legacy-only and mixed cases. Check an explicit
home separately. A read must leave both trees alone. Before changing writes,
check the subsystem's migration policy for existing destination files and
recovery after interruptions. Keep discovery of
[compatible skills](../crates/skills/src/roots.rs) separate from migration.
