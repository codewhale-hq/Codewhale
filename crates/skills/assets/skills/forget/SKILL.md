---
name: forget
description: Help the user remove a stored fact using Codewhale's Context Lens when they ask to forget or delete a memory.
invocation: model+user
---

# Forget

Persistent user memory is opt-in and off by default (`[memory] enabled = true`
in `config.toml`). The memory tools (`remember`, `memory_search`, `memory_get`)
are only registered when `[memory] enabled = true`.

Forgetting belongs to the user's Context Lens controls. The `remember` tool
supports append and revise candidates only; it cannot submit a deletion.
Do not invent a removal proposal or claim one is pending.

1. Check whether persistent memory is enabled in this session. If `[memory]` is
   off (`remember`/`memory_search`/`memory_get` are not registered), tell the
   user that persistent memory is disabled and requires `[memory] enabled = true`
   in `config.toml`; do not direct them to nonexistent Context Lens tools or
   claim a stored fact exists.
2. Otherwise, identify the fact the user wants removed, quoting stored text
   only when it is actually available. Do not claim a fact exists merely because
   it was mentioned in the conversation.
3. Direct the user to select that fact in Context Lens and use its forget
   action. If the host has no Context Lens (for example, a terminal-only
   session), say that this action is unavailable there; do not substitute direct
   edits to memory files or a fake tool call.
4. State that nothing has been deleted until the control reports completion.
   Verify removal when the host exposes that evidence; otherwise attribute the
   confirmation to the user.

Do not overwrite memory with an empty or contradictory note to simulate deletion.
Removing stored memory does not erase the existing conversation or its history.
