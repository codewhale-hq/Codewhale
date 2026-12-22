---
section: Security
credit: @zt2misay2, @manus-pi
---
Web, mobile and device sessions, and callers of a Runtime started without authentication, can no longer use the Runtime API to start a background task or save a scheduled automation that runs with Full Access, trust or shell they were not given, or to send a task, automation or delayed message to a conversation that has more access than that. They also cannot edit, resume, adopt or run a saved automation that has those settings or such a destination; they can still pause, delete or lower it. The check happens when the request arrives: raising a conversation's access later also applies to work already scheduled into it. Clients that present the Runtime token, including Codewhale Desktop, keep every setting. A refused request answers `403` with `owner_required`.
