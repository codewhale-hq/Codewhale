---
section: Added
issues: #7250
prs: #7262
credit: @axobase001
---
A new checked-in workflow, `operate_evolution_search.workflow.py`, can improve a code change over two or three rounds. Each round starts from an earlier attempt that was tested in isolation and uses its test feedback to fix or harden it. A result is only ever a proposal: it must pass a clean re-run and a read-only review, and nothing is applied, pushed or merged. This experiment needs Linux with bubblewrap.
