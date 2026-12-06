# Run other agents in Codewhale

> [简体中文](zh_hans/OTHER_AGENTS.md)

An external-agent session runs on an agent CLI installed on the computer
hosting Codewhale. Codewhale keeps the thread, transcript and approval
history; the other agent runs the turn and uses its own account, model and
tools. Codewhale connects over [Agent Client Protocol (ACP)](https://agentclientprotocol.com/)
when available and can fall back to direct non-interactive CLI mode (`cli`) for
`antigravity` (`agy`), `claude`, `codex`, and `grok` (or custom CLI entries)
when no ACP adapter is installed.
This is not a Codewhale provider or sub-agent. To connect an editor **to**
Codewhale instead, see [Codewhale as an ACP agent](RUNTIME_API.md#acp-stdio-adapter-codewhale-serve---acp).

An interactive saved whale can set `whale.external_agent_id` and `whale.external_agent_transport = "acp"` in its personal profile. Omit the top-level `model` for the agent default, or save an offered model ID. Codewhale rechecks the model before the first prompt when opening or resuming the session. Fleet workers require enforceable delegated tool permissions, so use a native worker for those tasks.

## Install and sign in

1. Install an agent on the computer that runs Codewhale, not just on the
   device you connect from. See the
   [agent registry](../crates/engine/src/fleet/agents.rs) for recognized agents,
   minimum versions and upstream install links.
2. Sign in or configure a model in the agent's own CLI. For example, run
   `opencode auth login` for OpenCode. A provider key saved in Codewhale is
   not passed to the other agent.
3. Make sure the agent executable is on the server's `PATH`. For Claude Code,
   Codex or Muse Code, install the corresponding ACP adapter on `PATH` for full
   ACP transport. When an ACP adapter is not installed, `antigravity` (`agy`),
   `claude`, `codex`, and `grok` still run via direct CLI transport without
   downloading an adapter. Codewhale does not download either executable.

For Google personal accounts, use Antigravity CLI. The Gemini CLI entry can
discover an existing installation with supported access. [Google account migration](https://developers.google.com/gemini-code-assist/docs/deprecations/code-assist-individuals)

| Agent | Install the adapter |
| --- | --- |
| Claude Code | `npm i -g @agentclientprotocol/claude-agent-acp` |
| Codex | `npm i -g @agentclientprotocol/codex-acp` |
| Muse Code | `npm i -g @bex-co/muse-code-acp` |

## Start a session

### From the terminal

Open `/model` in the TUI to choose either a Codewhale model or an installed agent under **Agents**. Type `agents`, `Antigravity`, or `Devin` to find one. The route column shows ACP or direct CLI when discovery reports a transport. Sign in through the chosen agent’s own CLI. Agents that are installed but not ready show why (for example, a missing adapter or older version) alongside their sign-in command.

For scripts or direct launch, pass `--agent <id>` (and optionally
`--agent-transport <acp|cli>` to pin the transport):

```bash
codewhale --agent antigravity --agent-transport acp
codewhale --agent devin --agent-transport acp
codewhale --agent opencode
codewhale --agent claude --agent-transport cli
codewhale exec --agent opencode "Summarize this project without changing files."
codewhale exec --agent claude --agent-transport cli --output-format stream-json "Summarize this project."
```

## Configure custom external agents

In addition to `CODEWHALE_CUSTOM_ACP_AGENTS`, you can declare custom external
agents in `config.toml` using `[[external_agents]]`:

```toml
[[external_agents]]
id = "local-agent"
name = "Local agent"
binary = "local-agent"
args = ["acp"]
transport = "acp"
website = "https://example.com/local-agent"
```

Set `transport = "cli"` for a direct non-interactive CLI wrapper. Entries in
`CODEWHALE_CUSTOM_ACP_AGENTS` override `[[external_agents]]` entries with the
same `id`.

## Use external agents in Fleet workers

Fleet profiles (`[fleet.profiles.<name>]`) and Fleet task specs (`worker`) can
pin an external agent and optional transport:

```toml
[fleet.profiles.claude-reviewer]
slot = "reviewer"
role = "reviewer"
external_agent = "claude"
external_agent_transport = "cli"
```

Task-level `worker.external_agent` and `worker.external_agent_transport`
override profile-level values. External-agent workers bypass Codewhale's native
provider-model catalog check (the external agent owns its own models), honor
read-only authority via `--permission-mode plan`, and stream structured
`stream-json` progress and terminal receipts back into the Fleet ledger.

### From the Runtime API

You can also start the session directly through the Runtime API. In a Bash shell
inside the project folder, start the local server. Keep the token private.

```bash
export CODEWHALE_RUNTIME_TOKEN="$(openssl rand -hex 32)"
codewhale app-server --http --host 127.0.0.1 --port 7878 &
server_pid=$!

base=http://127.0.0.1:7878
api() { curl -sS --fail-with-body -H @<(printf 'Authorization: Bearer %s\n' "$CODEWHALE_RUNTIME_TOKEN") "$@"; }
# Run after the server has started.
api "$base/v1/agents/external"
```

The helper hands curl the header through a file descriptor, so the token never
appears in a command line that other users could read in the process list. It
needs bash or zsh and curl 7.55 or newer.

To list another installed ACP agent, export `CODEWHALE_CUSTOM_ACP_AGENTS`
in the shell that starts Codewhale. Give it a JSON array of commands. Each
entry needs a unique `id`, a display `name` and a `binary` on PATH or at an
absolute path. Put command arguments in `args` as separate strings.
For example, `[{"id":"local-agent","name":"Local agent","binary":"local-agent","args":["acp"]}]`
adds a local command to discovery. Keep credentials in the agent's own login.

Pick an `id` whose row says `"runnable": true`. This confirms discovery, not
sign-in. The example below uses OpenCode and `jq` to build the JSON safely,
including when the project path contains spaces.

```bash
agent=opencode
thread=$(api "$base/v1/threads" -H 'Content-Type: application/json' \
  -d "$(jq -n --arg workspace "$PWD" --arg agent "$agent" \
    '{workspace:$workspace, permission_posture:"ask", executor:{kind:"acp", agent_id:$agent}}')")
thread_id=$(jq -er .id <<< "$thread")
api "$base/v1/threads/$thread_id/turns" -H 'Content-Type: application/json' \
  -d '{"prompt":"Summarize this project without changing files."}'
api -N "$base/v1/threads/$thread_id/events"
```

The event stream stays open for updates. Stop watching with Ctrl+C; this does
not cancel the turn. Inspect the turn and any pending approvals at
`GET /v1/threads/{id}`. To answer a pending approval, send `{"decision":"allow"}`
or `{"decision":"deny"}` to `POST /v1/approvals/{approval_id}`. To cancel a
running turn, use `POST /v1/threads/{id}/turns/{turn_id}/interrupt`.
Stop the server when done with `kill "$server_pid"`. To reopen a session,
restart the server with the same Codewhale and agent state and call
`POST /v1/threads/{id}/resume` with the saved thread ID.

Leave the model unset to use the agent's default. To pick a model when an
agent offers that choice, query `GET /v1/agents/external/{id}/options?cwd=...`
with the URL-encoded absolute project path and set `executor.config.model`
to the agent's offered value when creating the thread. It is not a Codewhale
model ID.

## What Codewhale controls

- **Approvals:** Ask displays requests the agent sends through ACP. If an
  agent has its own allow rules, it may act without sending a request.
  Codewhale does not sandbox the agent's tools. Configure permissions in the
  agent itself and only run agents you trust.
- **Resume:** Codewhale reopens the same agent session when the agent supports
  ACP resume or load. Otherwise it reports that it cannot reopen the session;
  it does not start a replacement.
- **Limits:** External sessions do not support steering, compaction, forks,
  image input or per-turn model changes through Codewhale. Usage is shown only
  when the agent reports it; Codewhale does not know the cost.

## If the agent won't start

| Code | What to do |
| --- | --- |
| `not_installed` | Install the CLI and check the server's `PATH`. |
| `adapter_missing` | Install the required ACP adapter and check the server's `PATH`. |
| `below_min_version` | Update the CLI to the version shown or newer. |
| `no_acp` | Check the CLI or adapter version and whether it can start in ACP mode. |
| `needs_sign_in` | Sign in through the agent's own CLI, then retry. |

For request fields, permission policies and events, see the
[Runtime API contract](RUNTIME_API.md#sessions-on-other-agents-external-agent-threads).
