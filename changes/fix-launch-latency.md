---
section: Changed
issues: #7907
---
The launch card loads recent sessions and checks the display refresh rate in the background. Starter tasks wait for the session count, so they don’t briefly appear for returning users or replace a highlighted New Session action. `exec` reads configuration while waiting for piped input and waits for the prompt before making changes.
