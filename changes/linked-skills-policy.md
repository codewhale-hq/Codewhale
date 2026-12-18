---
section: Fixed
issues: #7818
---
On Windows, user skills stored under a relocated `~/.codewhale` directory junction are offered to the model again instead of being quietly limited to explicit `/skill` calls with a path warning.
