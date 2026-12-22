---
section: Changed
issues: #7808
prs: #7865
credit: @Walternater
---
`/purge` now shows you what it would do before it changes anything. The preview lists every message that would be removed, shortened or archived, with a short excerpt, including tool calls and results that go together. Apply makes exactly those changes; Cancel, Esc or Ctrl+C leaves the conversation as it was, even while the model is still working out what to propose. A session that cannot show the preview no longer purges, unless you gave it Full Access.
