---
section: Fixed
---
Runtime Auto chat classifiers no longer send requests with session keys revoked before admission. If a classifier or parent turn is refused for a stale session key, callers can retry with the same operation key without losing recorded classifier usage. After a session key is revoked or replaced, agents, follow-ups, compaction and other work already in progress stop sending it on their next model request.
