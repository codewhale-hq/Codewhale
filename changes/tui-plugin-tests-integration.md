---
section: Changed
---
The plugin DSH, provider and skill test suites moved out of the `codewhale-tui` library test target into the `codewhale-tui` integration harness, so changing the library no longer recompiles them with the TUI unit-test target. Test names and filtering paths are unchanged.
