---
section: Changed
issues: #7904
---
Long conversations skip an extra serialization pass on text-only requests and avoid copying discarded messages when trimming shared history.
