---
section: Security
credit: @Zechariah-0703
---
**Trust a folder before its keys and Fleet apply.** Codewhale now uses the API keys in a folder's `.env`, and the Fleet that folder selects, only when you trust the folder. This also covers the Fleet that sub-agents use. If something was ignored, Codewhale says what and how to trust the folder: run `/trust on --save` there, then start Codewhale again. Your own keys and Fleet choice work everywhere, as before.
