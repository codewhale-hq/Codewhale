---
section: Changed
---
The TUI config test suite (`config_stay_tests`: config, credentials, OAuth, scope and settings tests) moved out of the `codewhale-tui` library test target into the `codewhale-tui` integration harness, so changing the library no longer recompiles these ~6.2k lines (109 tests) with the unit-test target. Test names are unchanged, but the filter path gains the `integration::` prefix (`cargo test -p codewhale-tui --test integration config_stay_tests`).
