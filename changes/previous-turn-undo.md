---
section: Fixed
issues: #7915
---
Asking the agent to undo a turn now targets the previous turn in this session. The approval warns that restoring the workspace also removes edits from the current turn. Unchanged turns and earlier reverts count, so a second undo can bring edits back.
