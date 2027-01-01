---
section: Security
---
Codewhale now enforces the access rule and time limit a DSH plugin declares. A plugin route marked `deny` answers 403 instead of running, an unknown rule is refused, and a tool that passes its `timeoutMs` fails. Plugins that listen for `webserver/authorize`, which never ran, now fail to load instead of appearing to protect their routes.
