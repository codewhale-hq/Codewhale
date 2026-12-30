---
section: Changed
issues: #7902
---
Running agents keep their latest checkpoint without copying its message tail
into every progress update. Retracting an unsent child message now shares the
existing history while saving the transcript.
