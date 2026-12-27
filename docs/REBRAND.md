# Moving from DeepSeek TUI to Codewhale

[简体中文](zh_hans/REBRAND.md) · [Bahasa Indonesia](id/REBRAND.md)

The terminal command is `codewhale`. DeepSeek remains a [model provider](PROVIDERS.md).
Keep your `DEEPSEEK_API_KEY` and provider settings. Renaming the command
doesn’t require a new key or a new project.

## Migrating in practice

1. Close other sessions and back up the state you want to keep, including
   `~/.deepseek/` and `~/.codewhale/` if present. Check whether your shell
   sets `CODEWHALE_HOME` before choosing where to run the new command.
2. Use the [current installer](INSTALL.md) for your platform. For npm the
   package is `codewhale`. For Cargo it is `codewhale-cli`. Use the manager
   that owns your installation for upgrades.
3. Run `codewhale --version` and `codewhale doctor --installs`. Check the
   selected path and the other copies before removing an old installation.
4. Replace `deepseek` or `deepseek-tui` in scripts with `codewhale`. Some distributions also provide
   `codew`. The `codewhale-tui-*` downloads keep older updaters working.
   They do not add a third command.

### Homebrew

The [Homebrew instructions](INSTALL.md#6-homebrew-on-linux-and-nix)
include the full formula name. Check the installed formula and its tap
before upgrading.

### If sessions appear missing after an upgrade

Run `codewhale doctor` in the same environment. The
`legacy_state.session_recovery` section of `codewhale doctor --json`
compares top-level session filenames and metadata. An explicit
`CODEWHALE_HOME` disables fallback to the ambient legacy home.

After backing up both directories, run `codewhale sessions`. When only
the legacy sessions directory exists, the resolver may **move** it to
the primary home. If both exist, the [session manager](../crates/engine/src/session_manager.rs)
copies missing entries, skipping `checkpoints` and existing files and
subdirectories. Check the
result with `codewhale doctor` and confirm the expected sessions are present.

If sessions are still missing, keep both backups. Report the version,
installation method and redacted diagnostic details. Leave chat contents,
keys and private paths out of public issues. See the [path rules](LEGACY_PATHS.md)
for the distinction between migration and read-only discovery.
