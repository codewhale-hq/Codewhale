---
section: Changed
prs: #7878
credit: @SparkofSpike
---
The TUI config test suite (`config_stay_tests`: config, credentials, OAuth, scope and settings tests) moved out of the `codewhale-tui` library test target into its own `codewhale-tui` `config_stay` test harness, so changing the library no longer recompiles these ~6.2k lines with the unit-test target, and these tests keep their own process rather than sharing `integration` (they mutate process environment variables under `lock_test_env`). The suite declares 110 tests (109 on non-Unix platforms, plus one Unix-only test in `scope.rs`). Test names are unchanged, but the filter path is now the harness binary (`cargo test -p codewhale-tui --test config_stay config_stay_tests`).
