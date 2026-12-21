---
section: Changed
prs: #7877
credit: @SparkofSpike
---
Two small TUI test suites (`exec_exit_semantics` and `telemetry_counters`) moved out of the `codewhale-tui` library test target into the `codewhale-tui` integration harness, so changing the library no longer recompiles them with the unit-test target. Test names are unchanged, but the module path gains the `integration::` prefix.
