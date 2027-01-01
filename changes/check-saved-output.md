---
section: Changed
issues: #7821, #7822, #7827, #7834, #7835, #7836, #7837, #7838
---
The agent now gets explicit instructions to compare saved work with the
latest inputs, keep the earlier saved file when refreshing and compare
against its bytes, match every file statement and the reply's counts and
changes to the final saved output, and report an example as tested only
after running it exactly as written.
