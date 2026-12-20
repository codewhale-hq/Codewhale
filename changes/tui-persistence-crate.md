---
section: Changed
issues: #5316
prs: #7871
credit: @SparkofSpike
---
Session saves and checkpoints now run through a dedicated persistence crate. Existing terminal integrations can keep using the same module path.
