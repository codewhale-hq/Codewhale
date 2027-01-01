---
section: Fixed
prs: #7988
---
When a dropped connection cuts a reply short, the follow-up request now asks the model to continue where it stopped. `codewhale exec` returns the whole reply instead of only the part after the drop.
