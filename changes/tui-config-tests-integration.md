---
section: Changed
---
The TUI config test suite (`config_stay_tests`: config, credentials, OAuth, scope and settings tests) moved out of the `codewhale-tui` library test target into the `codewhale-tui` integration harness, so changing the library no longer recompiles these ~6.2k lines with the unit-test target. The suite declares 110 tests (109 on non-Unix platforms, plus one Unix-only test in `scope.rs`). Test names are unchanged, but the filter path gains the `integration::` prefix (`cargo test -p codewhale-tui --test integration config_stay_tests`).
