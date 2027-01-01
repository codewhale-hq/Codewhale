# Using Codewhale in Rex

Codewhale detects when it is running inside a [Rex](https://www.superlogical.com/rex/docs/what-is-rex) pane and speaks Rex's native status, resume, and notification protocols automatically. Outside Rex, terminal behavior is unchanged.

## What works automatically

- **Status badges ([OSC 7501](https://www.superlogical.com/rex/docs/build/program-status)):** When `REX_BLOCK` is set, Codewhale writes `idle`, `working`, `blocked` (`kind=permission` for tool/elevation approvals, `kind=question` for user-input prompts), `done`, and `error` through the TUI's own output path between frames, and sends `state=clear` when you quit.
- **Per-session resume ([OSC 7577](https://www.superlogical.com/rex/docs/build/program-resume)):** When `REX_BLOCK` and `OSC7577_TOKEN` are set, Codewhale reports `codewhale --resume <full session id>` (along with the workspace path) once a local session is active, and updates the report whenever you start, switch, or resume a session. Two Codewhale panes in the same directory each restore their own conversation after a Rex server restart. On a normal quit, Codewhale clears the resume record; on `SIGTERM`/`SIGHUP` (server restart), the record stays so Rex can restore the session.
- **Notifications:** With `[notifications] method = "auto"` (the default), `TERM_PROGRAM=rex` automatically selects `osc9`.

## Required Rex trust rule for resume

Rex only executes OSC 7577 resume commands that match a trust rule in `~/.config/rex/init.lua`. Add a rule for `codewhale` (and the `codew` alias if you use it):

```lua
rex.set("resume.trust.codewhale", {
  command = { { "codewhale", "codew" }, "--resume", rex.match.uuid },
})
```

Optionally restrict automatic resume to specific project directories:

```lua
rex.set("resume.trust.codewhale", {
  command = { { "codewhale", "codew" }, "--resume", rex.match.uuid },
  dir = "~/code",
})
```

If you start Codewhale with a custom `HOME`, `CODEWHALE_HOME`, or `PATH`,
keep those variables in the rule so the resumed command finds the same binary
and sessions:

```lua
rex.set("resume.trust.codewhale", {
  command = { { "codewhale", "codew" }, "--resume", rex.match.uuid },
  env = { HOME = "keep", CODEWHALE_HOME = "keep", PATH = "keep" },
})
```

Validate and reload your Rex configuration:

```bash
rex config check && rex config reload
```

## Upgrading from hook-based Rex badges

If you previously added `rex-*` badge hooks (`rex-start`, `rex-busy`, `rex-wait`, `rex-idle`, `rex-error`, `rex-end`) to `~/.codewhale/config.toml`, remove those entries once you upgrade so they do not duplicate Codewhale's native OSC 7501 reports.

## Security and scope

- Codewhale uses `OSC7577_TOKEN` only in memory to compute the SHA-256 MAC required by OSC 7577. It never logs or persists the token, and Codewhale's sanitized child environment never passes `OSC7577_TOKEN` or `REX_*` variables into the agent's shell or sub-processes.
- Letting the agent control Rex panes directly is intentionally out of scope, because doing so would require exposing local sockets in the sandbox and giving sandboxed commands access to unsandboxed Rex panes.
