---
section: Added
prs: #8017
credit: @gaord
---
Runtime clients can list and inspect session roles at `/v1/roles`, save or
delete Markdown roles in the workspace or personal folder, and show the role
saved with a session. Clients can check `capabilities.session_roles` in
`/v1/runtime/info` before offering a role picker.
