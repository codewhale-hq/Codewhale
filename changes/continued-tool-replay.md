---
section: Fixed
---

When a connection drops, Codewhale stops a recovery response that repeats an earlier successful write or reuses its call ID for another write. It tells you which response it stopped so you can check the previous result before retrying.
