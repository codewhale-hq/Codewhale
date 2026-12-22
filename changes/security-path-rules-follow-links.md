---
section: Security
credit: @Android-Login-Analysis
---
File `path` rules in `permissions.toml` and protected paths in `.codewhale/constitution.json` now apply to the file a call reaches, not only to the path it spells. Deny and ask rules hold through links and other letter cases, including for files that do not exist yet. On macOS and Linux, a rule that names one exact file also holds for a hard link to it. An allow rule no longer covers a file it reaches only through a link inside the workspace, and Accept Edits asks before an external agent writes through a link that leaves the workspace.
