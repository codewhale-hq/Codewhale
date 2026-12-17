---
section: Fixed
---
`codewhale doctor --probe-api` now reads your OpenCode Go account model listing before its live check, as `exec` does, so a working Go key passes. When the listing can't be read, doctor names the reason and suggests replacing the key only when Go refused it.
