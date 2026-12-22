---
section: Security
---
A `deny` or `ask` command rule such as `git push` now holds when the subcommand is a variable, substitution or glob that is only known when the command runs. Commands with run-time arguments elsewhere, such as `git log $FLAGS`, still run.
