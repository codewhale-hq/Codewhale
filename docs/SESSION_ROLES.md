# Session roles

> 阅读简体中文版：[zh_hans/SESSION_ROLES.md](zh_hans/SESSION_ROLES.md)。

A **session role** answers one question for a conversation: *who am I here?*
It is not the next task (that is your request) and not a set of tools (that is
runtime policy). You choose a role such as "code reviewer" or "implementer"
when a conversation starts, and it stays the same for the life of that
conversation.

## How a role reaches the model

A role is delivered the same way as workspace instructions: as one recorded
user-role message before the first request. It is never placed in the pinned
system prompt, so choosing a role does not change the prompt prefix that
providers cache.

The message says who the role is, where its text came from (for example
`roles/reviewer.md`, never the full path on your computer), and that it does
not override system, developer or direct user instructions. Because it is part
of the conversation's history, a saved session shows exactly what the model
saw. If compaction removes the message, the next request records it again.

A conversation without a role records nothing.

## Where roles come from

Codewhale uses the first source that exists:

1. `<workspace>/.codewhale/roles/<id>.md`: a project role.
2. `<workspace>/.codewhale/agents/<id>.toml`: a project agent profile. Starting
   with `--no-project-config` leaves this source out. Unlike sub-agents and
   Fleet, which use a folder's agent profiles only once you trust the folder, a
   role can read one in a folder you have not trusted.
3. `$CODEWHALE_HOME/roles/<id>.md`: a personal role.
4. `$CODEWHALE_HOME/agents/<id>.toml`: a personal agent profile.

From an agent profile, Codewhale reads only `display_name` (or `name`) and the
text in `instructions.text` (or `persona`). It ignores the profile's model,
tool and permission fields. A Runtime API client can also send the text itself
as `role_text`, which needs no file.

Rules:

- A role id has at most 64 characters from `A-Z a-z 0-9 . _ -`, starts with a
  letter or digit, and cannot contain `..`.
- Role text is limited to 4,096 bytes, and an agent profile file to 64 KiB.
  Anything larger is refused, never cut short. Empty text is refused too.
- A project role must be a regular file inside the workspace. Links are refused
  at every level, so a repository cannot point a role at a file elsewhere.
  Personal role files may be links.
- A project role, from either project source, is repository content, like
  `AGENTS.md`. It loads whether or not you have trusted the workspace, but only
  when you name it, and it comes before a personal role with the same id.
  `/role` shows which file was used.
- A file that exists but cannot be read or parsed is refused. Codewhale does
  not fall back to the next source.
- The resolved role is saved with the conversation. Editing the file later does
  not change a conversation that already has it.

```markdown
# Code Reviewer

You review diffs and tests for correctness, regressions and missing coverage.
You never edit files; you report findings ordered by severity with
`path:line-range` evidence.
```

The first `# Heading` becomes the display name.

## In the terminal

```bash
codewhale --role reviewer -C /work/repo
```

Codewhale resolves the role before the interface opens. A missing or invalid
role stops the launch with an explanation. `codewhale exec --role reviewer "…"`
works the same way. `--role` is for new conversations: it cannot be combined
with `--resume`, `--continue` or `--agent`, and it skips automatic resume.

Inside a conversation:

- `/role` shows the current role and the file it came from.
- `/role <id>` sets the role before the first message.
- `/new --role <id>` starts a new conversation with that role. A plain `/new`
  starts without one.

A saved conversation keeps its role when you resume it, fork it, switch
workspace or provider, clear its history, or open it through the Runtime API.
An imported conversation starts without one,
although role text already in its history stays there and the model can still
read it. `--role` and
`--conversation-mode` are independent: the mode selects tools and skills, and
the role describes the work.

## In the Runtime API

Set a role when you create a thread:

```http
POST /v1/threads
Content-Type: application/json

{ "role": "reviewer" }
```

or send the text:

```json
{ "role_text": "You are the code reviewer for this workspace." }
```

`role_text` wins when both are present; `role` then supplies the id. To change
the role before the first turn, send the same fields to
`PATCH /v1/threads/{id}`. An empty `role` clears it. If the same request also
changes `workspace`, the role is resolved in the new workspace.

`GET /v1/threads/{id}` returns the saved `session_role` with its id, display
name, text, source path and SHA-256. A client can compare the hash with the
file to see whether the file has changed since.

`GET /v1/roles` lists every role the workspace and `$CODEWHALE_HOME` resolve,
with its `scope` (`workspace` or `personal`) and `kind` (`role` or
`agent_profile`); `GET /v1/roles/{id}` resolves one role by id. A file that
cannot be used is reported in the listing's `warnings` instead of failing the
whole list. `PUT /v1/roles/{id}` with
`{ "text": "...", "scope": "workspace" | "personal" }` creates or replaces
the Markdown role file, and `DELETE /v1/roles/{id}?scope=…` removes it;
both apply the same id, size and link rules as a read.

The request is refused, and nothing changes, when the role id is unknown, the
text is empty or too large, the thread already has a turn, or the thread runs
[another agent](OTHER_AGENTS.md), which uses its own instructions.

## A role is guidance, not a permission

Nothing in the role path reads or changes the sandbox, approval policy, tool
lists, workspace trust, network policy or credentials. If a reviewer must not
edit files, say so in the role and enforce it:

```bash
codewhale --role reviewer --permission-mode plan -C /work/repo
```

## One repository, several roles

```text
/work/repo/
  AGENTS.md                        # shared rules
  .codewhale/roles/reviewer.md     # read-only stance and report format
  .codewhale/roles/implementer.md  # make changes, run tests, report results
```

An editor can open one thread per role while someone runs
`codewhale --role implementer` in a terminal. Every conversation follows
`AGENTS.md`, and each has its own role and history.
