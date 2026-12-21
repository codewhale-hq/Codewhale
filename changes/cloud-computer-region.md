---
section: Fixed
---
`codewhale account computers pause` now sends the JSON the service requires. `create` and `start` ask you to confirm the region the service offers. Both stop if the region is missing or changes while you decide. In scripts, use `--region us` for the United States or `--region eu` for the EU or the UK. The older `--eu-compute-opt-in` still works for creation in the EU or the UK. `list` and `show` print where each computer runs. `codewhale dispatch --region` sends a task only to a computer there. Agent Work and workspace handoff explain why they cannot run on US computers.
