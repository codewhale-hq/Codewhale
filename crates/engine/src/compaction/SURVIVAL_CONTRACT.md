# Compaction survival contract

Schema version 2.

The protected history means the current user instructions and a recent
conversation tail selected by token budget, including assistant output.
The tail receives one fifth of the compaction threshold remaining after the
fixed system and tool prefix, capped at 20,000 estimated tokens. Provider
usage calibration applies to both that allowance and the request guard.
One complete exchange can exceed the allowance; pairing takes precedence.
Older completed steps within a long uninterrupted task may be summarized.
Tool-call batches and their results are never split, and unresolved calls
prevent a split across them. Original history is saved before any rewrite.

Language-invariant schema for session-tree journal entry types. Compaction
may summarize older turns; it must not drop the fields marked **survive**
below. The B1 strategy (Rust `codewhale-tui` compaction path) enforces this
over the live journal / API transcript.

Failed compact must not replace live history. A successful summary pass
replaces verified prior checkpoints with one new stamped checkpoint in
history, outside the cacheable system and tool prefix. Internal protocol
placeholders (`(no summary available)`, refusal-only text) are never durable
transcript content.

Live repository, tool, and GitHub state is distinguished from summarized
facts: background-work handles and the exact branch/worktree identity
survive here or are re-read from live state before consequential work.

## Entry types

Journal kinds are the protocol `kind` strings (`header`, `user`,
`assistant`, `tool_result`, `compaction`, `branch_summary`). Session-tree
`message` / `system` entries carry the same payload on `SessionEntryKind`.

| kind | payload location | survive | summarized | pruned | not retained |
| --- | --- | --- | --- | --- | --- |
| `header` | `payload` identity, `id`, `created_at` | always | — | — | secrets |
| `user` | `payload` text / `SessionEntryKind::User.text` / `Message` text blocks | last-round verbatim (bounded token budget for older user text) | older user turns | obsolete narration | secrets, raw dumps |
| `assistant` | `payload` text / `SessionEntryKind::Assistant.text` / `Message` text + `tool_use` | protected last-round verbatim | older assistant text and reasoning | — | internal placeholders |
| `tool_result` | `payload.tool_use_id`, `content`, `is_error`, `content_blocks` | last-round bounded (8KiB) | older results | nested images, oversized blocks | secrets, raw large outputs |
| `compaction` | `payload.summary`, `tokens_before`, `tokens_after`, `model`, coverage receipt | one stamped checkpoint after a summary pass | verified prior checkpoints supplied to the summarizer | superseded verified checkpoints | placeholder-only summaries |
| `branch_summary` | `payload.branch_id`, `summary`, `parent_branch_id` | always (not rewritten by compact) | — | — | — |
| `message` | flattened `Message.role` + `Message.content[]` | see content-block table | older turns | see prune rules | see never-durable |
| `system` | `SessionEntryKind::System.content` | constitution / repo-law identity when present | duplicated policy | — | unsupported completion claims |

## Content blocks on `message` entries

| block `type` | fields that must survive | bound / notes |
| --- | --- | --- |
| `text` | `text` on the last user round | older user text may truncate to the retained-user token budget |
| `tool_use` | `id`, `name`, `input`, `thought_signature` | last-round only; `id` is the join key for `tool_result` |
| `tool_result` | `tool_use_id`, `content`, `is_error` | last-round; `content` truncated at 8KiB, `content_blocks` dropped if truncated |
| `thinking` | `thinking`, `signature` (byte-for-byte) | all retained reasoning is replay protocol; older exchanges may be summarized as complete units |
| `image_url` | last-round images | older images may be pruned with tool results |
| `server_tool_use` / `*_tool_result` | last-round ids | older blocks may be summarized |

## Fields restated from live state (not the summary)

These must remain usable after compact. They live outside free-form summary
text; if the journal copy is missing they are re-read before consequential
work.

| field | where it lives | after compact |
| --- | --- | --- |
| `/anchor` pin | `.codewhale/anchors.md` (legacy `.deepseek/anchors.md`) | restated verbatim on the checkpoint user message |
| unfinished To-do list | live work graph or session To-do list | a summary checkpoint records a bounded snapshot with the active item first. Later updates supersede that snapshot. |
| compaction path + coverage | `CompactionCoverage` on the result / `/context` inspector | named as `summary` or `prune-only` plus last-round counts |
| compaction receipt | stamped `user` checkpoint with a summary block and a separate provenance block, with a TUI receipt in `HistoryCell::System` | a successful summary pass writes one new stamped checkpoint. Failed compaction preserves live history. |
| billed parent prompt tokens | `TurnContext.latest_parent_input_tokens` / session-carried copy | survive the turn boundary; cleared on history rewrite |
| branch / worktree identity | live git / workspace | re-read from live state |
| background-work / WorkRef handles | session + worker registry | survive or re-read from live state; sub-agent ids seen in condensed `agent` calls and results, and in prior checkpoints, are restated on the checkpoint with their last seen status |
| child usage / cumulative tool steps | turn billing totals | must not create false compaction pressure |

## Enforcement

Rust now:

- `last_round::build_replacement_history` keeps the bounded selected tail,
  current user instructions, older user text within its configured budget,
  and one checkpoint receipt. The summary request contains the older selected
  span plus previous checkpoints, so retained messages do not need to be
  paraphrased and prior state is carried forward.
- `validate_retained_coverage` uses the same selection and refuses the rewrite
  if its user texts, tool-call ids, tool-result ids, or assistant texts would vanish.
  Every user turn in the round is checked, not just the first: the round spans
  a tool-bearing turn plus the toolless tail after it, so checking one would
  let the latest turn -- the one this contract exists for -- be dropped. The
  assistant check compares text, because "some assistant message survived" is
  satisfied by the summary the rewrite itself just wrote.
- `validate_survival_contract` also refuses a missing checkpoint receipt,
  duplicated prior summaries, dropped `/anchor` text, or a placeholder-only
  checkpoint.
- Production summary compaction uses the same checkpoint predicate for
  summary selection, retention, and receipt validation. A history checkpoint
  requires a `user` message with exactly two uncached text blocks. The first
  carries a recognized summary header, and the second is the checkpoint
  provenance marker. Restore can install an independently saved summary as a
  stamped history checkpoint. Bare user text follows the ordinary recent-tail
  and older-user retention budgets even when it starts with a complete legacy
  summary header.

  This includes normal v0.9.12 TUI saves that store the old summary solely in
  one history text block. When compaction is enabled and the input estimate is
  at or above the threshold, `compact_messages_safe` requires a summary pass
  to reduce that estimate. Keeping a long old summary can cause that check to
  reject the pass and preserve live history. A below-threshold manual pass can
  keep the old text and append a stamped checkpoint, even if the input estimate
  grows.

  The published `retained_user_messages_in_era` API keeps its original
  behavior. `false` includes legacy header matching, and `true` uses only
  wire-format stamped checkpoints. Production calls the shared retention
  implementation directly with its strict checkpoint predicate.
- `compact_messages_safe` never mutates the caller's live history; the host
  commits only after `Ok`.

The language-invariant fixture matrix is
`crates/engine/src/compaction/fixtures/matrix.json`. Rust loads it in
`last_round` tests, with each fixture's recent token allowance. The Rust
validator is the single enforcement path.

`/context` names the compaction path and `/anchor` survival.

## Summary and budget integrity

Reasoning-only or placeholder replies cannot become checkpoints. An unusable reply gets one quality retry before the pass fails with its original history preserved. Incomplete replies and tool calls are rejected. Generated prose is explicitly unverified; retained tool receipts and live state remain the evidence for tests, commits and file state. The complete pre-compaction history is saved before a provider call. An automatic summary failure stops the turn instead of continuing from a full window or retrying the same broken summary through emergency recovery.

The parent turn learns its highest observed input-token ratio from actual request usage and applies it to subsequent request sizing, suffix growth, summary sizing and emergency recovery. Replacing history clears stale billed sizes while retaining that turn's calibration. After two compaction attempts, refilling within two model steps stops the turn with an explicit recovery message. Calibration is scoped to the current turn and cannot predict a tokenizer before a provider supplies usage. Summaries continue on the selected route; no implicit provider escalation or new spend is authorized.

Disabling automatic compaction also disables preflight and provider-overflow recovery before any summary request or replacement. The turn reports that refusal and keeps its original history. Explicit manual compaction remains available. Both overflow paths use the same typed failure reporter, so a rejected recovery request retains its own cause instead of falling back to the original overflow error.
