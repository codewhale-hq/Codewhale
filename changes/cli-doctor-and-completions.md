---
section: Fixed
---
Shell completions, `--help` and `codewhale help <command> <subcommand>` now share one command tree, so every command and option completes in Bash, Zsh, Fish, PowerShell and Elvish. Printing help, completions, the docs manifest or the provider export no longer migrates or writes any files. `codewhale doctor` shows the settings a launch would use beside the saved ones, names the running executable and any other build on your PATH, and separates Fleet that is unverified from Fleet that needs action. `--max-subagents` refuses values outside 1 to 128, an agent profile found through two paths is listed once, and worker notes describe how a model maps a thinking level instead of blaming a ceiling.
