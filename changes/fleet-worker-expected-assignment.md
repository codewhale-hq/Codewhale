---
section: Added
---
The Runtime API's Fleet worker interrupt, stop and restart calls accept the run,
task and attempt the caller reviewed. A worker that has moved to other work is
left alone and the call returns `409 Conflict` (`worker_assignment_changed`).
