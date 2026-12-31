---
section: Added
issues: #5915
---
Fleet tasks can select a provider and model from the current Fleet without
saving a specialist. Set `worker.route_version` to `1` with `worker.provider`
and `worker.model`. The worker must report that exact route to pass verification.
