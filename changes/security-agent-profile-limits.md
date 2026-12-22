---
section: Security
credit: @Android-Login-Analysis
---
`allow_shell = false` and `posture = "read-only"` in an agent profile now limit the agent that uses it, in `agent` calls and Fleet runs. They were accepted before but had no effect. A call that asks a read-only profile for write access is refused, and so is a Fleet task that runs an external agent under a restricted profile, because Codewhale cannot enforce the limits there.
