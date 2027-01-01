---
section: Added
issues: #8105
---
Added native Rex terminal integration: Codewhale reports `idle`, `working`, `blocked` (`permission` / `question`), `done`, and `error` via OSC 7501 (clearing on quit), reports `codewhale --resume <session-id>` via OSC 7577 so multiple panes in one directory restore their own sessions, and auto-selects OSC 9 notifications when `TERM_PROGRAM=rex`.
