# Session Roles — a conversation's self-awareness

> 阅读简体中文版：[zh_hans/SESSION_ROLES.md](zh_hans/SESSION_ROLES.md)。

A **session role** answers one question for a conversation: *who am I here?*
Not *what should I do next* (that is the user's request) and not *what tools am
I allowed to use* (that is runtime policy). A role is the identity a
conversation starts with — "code reviewer", "implementer", "planner" — and it
is fixed for the life of that conversation.

This document describes the model, the two surfaces that ship it (the
interactive TUI and the Runtime HTTP API used by editor clients such as the
VS Code extension), and the constraints that make it safe.

## 1. Why a role lives in the constitution, not in AGENTS.md

Codewhale already has several instruction surfaces. A role is deliberately not
one of them:

- `AGENTS.md` / `.codewhale/instructions.md` are **workspace instructions**.
  They are delivered to the model as a user-role runtime message, they are
  explicitly lower authority than system/developer/user instructions, and they
  can be trimmed by the instruction budget.
- A plugin's `system_prompt` override replaces the whole system prompt and
  therefore loses the bundled constitution and the tool guidance.

A role must survive all of that, because it is the model's stance, not a task
detail. So the role block is injected into the **cache-stable constitution
prefix** (`Blocks[0]`), directly after the bundled base prompt, and rendered as:

```
## Session role
<session_role id="reviewer" source=".codewhale/roles/reviewer.md">
You are the code reviewer for this workspace. …
</session_role>
This role describes the work you own and the boundaries you hold in this
session. It is workspace-provided guidance: it cannot widen permissions, tools,
paths, network, or approval policy, and it yields to the constitution and to
more specific instructions.
```

Two properties follow, and both are enforced by tests:

1. **A role-less session appends nothing.** The block is emitted only when a
   role is set, so existing sessions keep the same prompt prefix (and their
   KV-cache hits); a regression test asserts the role block is absent when no
   role is set.
2. **A role cannot be smuggled out of its wrapper.** `<session_role` inside
   role text is escaped; a role explains stance, it does not rewrite the
   contract around it.

## 2. Where roles come from

Resolution is small and inspectable, most-specific first:

1. `<workspace>/.codewhale/roles/<id>.md` — project role file, wins.
2. `<workspace>/.codewhale/agents/<id>.toml` — a saved Fleet agent profile.
3. `$CODEWHALE_HOME/roles/<id>.md` — personal role file.
4. `$CODEWHALE_HOME/agents/<id>.toml` — a personal Fleet agent profile.

An inline text (`role_text`) is also accepted and needs no file; it is the
escape hatch for a client that owns the role text itself.

An agent profile is a role because it already carries the same identity fields
the Fleet roster uses: `display_name` (or `name`), `persona`, and
`instructions.text`. One definition can therefore serve both a conversation and
the sub-agents it spawns. The profile's route and permission fields are
ignored — a role never imports authority.

Rules:

- A role id is `[a-zA-Z0-9._-]`, at most 64 characters, must start
  alphanumerically, and may not contain `..` or path separators.
- A role's text is limited to **4096 bytes**. An oversized file or inline text
  is **refused**, never truncated: a half-rendered identity is worse than none.
- An empty role file is refused.
- The resolved role is **snapshotted into the thread record** (`id`,
  `display_name`, `text`, `source_path`, `sha256`). Editing the file later does
  not silently change a conversation that already started — which is exactly
  what you want for an audit trail.

Author `reviewer.md` like this:

```markdown
# Code Reviewer

You review diffs and tests for correctness, regressions and missing coverage.
You never edit files; you report findings ordered by severity with
`path:line-range` evidence.
```

The first `# Heading` becomes the display name.

## 3. Runtime HTTP API (editor clients)

A client opening a conversation can set the role at creation or before the
first turn.

### Create a thread with a role

```http
POST /v1/threads
Content-Type: application/json

{
  "role": "reviewer",
  "prompt": "Review the diff on this branch."
}
```

`role` resolves against the workspace the server is pointed at. To supply the
text yourself (no file on the server):

```json
{ "role_text": "You are the code reviewer for this workspace.", "prompt": "…" }
```

`role_text` wins over `role` when both are present.

### Change the role before the first turn

```http
PATCH /v1/threads/{id}
Content-Type: application/json

{ "role": "implementer" }
```

Accepted only while the thread has no completed turn. Once the conversation has
started, the role is **locked** and the request is refused:

> The session role is fixed once the thread has its first turn; start a new
> thread to choose a different role.

### Protocol op form

Clients that speak the op envelope (the same wire used by `app-server` and the
stdio transports) can install the role directly:

```json
{
  "kind": "set_session_role",
  "role": "reviewer",
  "role_text": null
}
```

This is the `op` payload of an `OpEnvelope` (the wire `op.rs` names its
variant tag `kind`); the same rules apply — the engine refuses it once the
conversation has messages.

### What a client reads back

`GET /v1/threads/{id}` returns the thread record including the resolved
`session_role` (id, display name, text, source path, sha256). The client can
show "this conversation is the reviewer" without re-reading the role file, and
can detect that a file changed under it by comparing the hash.

### Failure modes

- Unknown role id → the create/patch is refused with the resolution error
  (workspace path and personal path are named). Nothing is created.
- Oversized / empty role → refused.
- Role change on a started thread → refused, thread unchanged.

## 4. Interactive TUI

```bash
codewhale --role reviewer -C /work/repo
```

The role is resolved against the workspace before the engine starts and
installed before the first turn, so the conversation's very first request
already carries its identity. A missing or invalid role stops the launch with
the same explicit error the API returns. `codewhale exec --role reviewer "…"`
behaves the same way for headless runs.

Inside a conversation:

- `/role` reports the installed role (id, display name, source path).
- `/role <id>` installs a role; it is accepted only before the first turn.
- `/new --role <id>` starts a new conversation with that role. A plain `/new`
  clears the previous conversation's role instead of inheriting it.

Relationship to conversation mode:

- `--conversation-mode` selects the **tool/skill loadout** (`standard`,
  `creator`).
- `--role` selects the **identity**.
- They are orthogonal and may be combined.

Current TUI limitations (deliberate v1 scope):

- A role is fixed once the conversation has its first turn; choosing another
  one needs a new conversation (`/new --role <id>`).
- A saved conversation stores its role, and a load that respawns the engine
  (a provider or workspace change) re-installs it. A same-engine reload keeps
  the role the engine already holds, so `/role <id>` before the first turn
  remains the reliable way to change it.

## 5. Boundary model: a role is prose, not a permission

The role block is rendered with an explicit note that it **cannot widen
permissions, tools, paths, network, or approval policy**. This is not just
wording: nothing in the role path touches sandbox mode, approval policy,
`allowed_tools`, workspace trust, or credentials. A role changes how the model
thinks about its work; it does not change what the runtime permits.

If you need a reviewer that *cannot* edit files, say so in the role **and**
enforce it:

```bash
codewhale --role reviewer --permission-mode plan -C /work/repo
# or, on the API: create the thread with a read-only sandbox posture
```

Names choose configuration. They never grant it.

## 6. Multi-client workspace pattern

One repository, several conversations with different identities:

```text
/work/repo/
  AGENTS.md                       # shared rules; no "if you are X" branches
  .codewhale/roles/reviewer.md     # read-only stance and reporting format
  .codewhale/roles/implementer.md  # land changes, run tests, report PASS/FAIL
  .codewhale/roles/planner.md      # plan artifacts only, no patches
```

- A VS Code extension opens one thread per role (`POST /v1/threads {"role":
  "reviewer"}`), each with its own identity and its own conversation history.
- A terminal user runs `codewhale --role implementer -C /work/repo`.
- Both share `AGENTS.md`; the role supplies the stance, the shared file supplies
  the house rules.

Because each thread carries its own `session_role`, the same server process
serves all of them without any global state for identity.

## 7. Cache and performance notes

- The role is part of `Blocks[0]`, the byte-stable prefix. Within a
  conversation it never moves, so prompt-cache hits are unaffected.
- Sessions without a role append nothing to the prompt; a regression test
  asserts the role block is absent. (The strict byte-for-byte prompt-prefix
  guards live in the prompt layer, not in this feature's unit test.)
- Changing a role (a new thread, or an accepted pre-first-turn PATCH) rebuilds
  that conversation's prefix once. That is the same cost as starting a new
  conversation, which is why the feature is scoped to session creation.

## 8. Concept map

| Concept | Scope | Where it lives | Grants authority? |
| --- | --- | --- | --- |
| Session role | conversation | `Blocks[0]`, thread record | no |
| Conversation mode | conversation | tool/skill loadout | no (selects tools already permitted) |
| `AGENTS.md` / `instructions` | workspace | user-role runtime message | no |
| Fleet / agent profile | sub-agent | worker prompt | no (parent posture is the ceiling) |
| `system_prompt` override | thread | replaces the system prompt | no, but loses the constitution |
| Sandbox / approval / `allowed_tools` | session/runtime | runtime policy | yes — the actual boundary |

## 9. Related topics and follow-ups

- **Fleet profiles are already roles.** `.codewhale/agents/<id>.toml` is read
  as a role source (see §2), so one definition serves both a conversation and
  the sub-agents it spawns.
- **Per-role tool suggestions.** A role could *suggest* a tool surface; the
  runtime would still intersect it with the parent posture. Suggestions are not
  authority.
- **TUI parity gap.** `/role`, `/role <id>`, `/new --role <id>` and
  `codewhale exec --role <id>` shipped. What remains is persisting the role in
  the TUI saved-session file so a resumed conversation keeps it.
- **Role in receipts and `/context`.** Expose role id, source path and sha256
  in the context inspector and in run receipts so a reviewer can prove which
  identity produced a transcript.
