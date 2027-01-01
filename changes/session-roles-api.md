---
section: Added
---
`GET /v1/roles` lists the session roles a workspace and `$CODEWHALE_HOME` resolve — each role's text, scope and kind — and `GET /v1/roles/{id}` resolves one role by id. `PUT /v1/roles/{id}` and `DELETE /v1/roles/{id}` create, replace or remove a Markdown role file in the chosen scope (workspace `.codewhale/roles` or personal `$CODEWHALE_HOME/roles`). `/v1/runtime/info` advertises `capabilities.session_roles` so a client can offer a role picker and manage role files without touching the filesystem itself. A saved session's detail (`GET /v1/sessions/{id}`) also reports its saved `session_role` when one was set.
