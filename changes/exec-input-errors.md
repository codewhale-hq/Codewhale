---
section: Fixed
---
`codewhale exec` now reports a missing or unreadable prompt file, an empty prompt, invalid options and unknown session IDs as `input_error` with category `invalid_input` instead of `infrastructure_error`, in both `--json` and `stream-json` output. `codewhale resume` and `codewhale fork` without a terminal or a prompt now say what they need instead of showing an `exec` error, and `fork` no longer leaves a copy behind when no prompt is given.
