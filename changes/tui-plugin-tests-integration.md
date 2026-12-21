---
section: Changed
prs: #7876
credit: @SparkofSpike
---
The plugin DSH, provider and skill test suites moved out of the `codewhale-tui` library test target into the `codewhale-tui` integration harness, so changing the library no longer recompiles them with the TUI unit-test target. Test names are unchanged, but the filter path gains the `integration::` prefix (`cargo test -p codewhale-tui --test integration plugins_`).
