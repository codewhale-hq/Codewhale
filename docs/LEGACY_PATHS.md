# Legacy `.deepseek/` compatibility paths

> 阅读简体中文版：[zh_hans/LEGACY_PATHS.md](zh_hans/LEGACY_PATHS.md)。

For upgrade and recovery steps, see [moving from DeepSeek TUI](REBRAND.md).
Codewhale reads existing state for users who upgraded in place. New state
belongs under the selected Codewhale home.

## The canonical resolver (use this for new code)

[Home selection](../crates/paths/src/lib.rs) and
[state directory resolution](../crates/config/src/state_dirs.rs) own these
rules. Set `CODEWHALE_HOME` to an absolute path to isolate an installation.

| Symbol | Purpose |
|---|---|
| `CODEWHALE_APP_DIR` / `LEGACY_APP_DIR` | Default directory names from `codewhale-paths`. |
| `codewhale_home()` | Selected primary home, defaulting to `~/.codewhale`. |
| `legacy_deepseek_home()` | Selected legacy home, defaulting to `~/.deepseek`. |
| `resolve_state_dir(subdir)` | Read the primary directory; fall back only if it is absent and no explicit primary home was selected. |
| `ensure_state_dir(subdir)` | Prefer the primary home. If moving or copying owned state fails, keep using the legacy directory and retry on the next call. |

Compatible harness roots are read-only discovery inputs, not owned migration
or deletion targets.

## Checking a change

Exercise the primary-only, legacy-only and mixed cases. Check an explicit
home separately. A read must leave both trees alone. Before changing writes,
check the subsystem's migration policy for existing destination files and
recovery after interruptions. Keep discovery of
[compatible skills](../crates/skills/src/roots.rs) separate from migration.
