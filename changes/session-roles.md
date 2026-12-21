---
section: Added
prs: #7764
credit: @gaord
---
Give a conversation a role, such as code reviewer, with `codewhale --role <id>`, `/role <id>`, `/new --role <id>`, `codewhale exec --role <id>` or the Runtime API's `role` and `role_text` fields. The role is saved with the conversation and fixed after its first message. It is guidance for the model and never changes permissions. See [session roles](docs/SESSION_ROLES.md).
