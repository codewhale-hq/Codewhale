---
section: Security
credit: @Zechariah-0703
---
Sub-agents that edit files now ask before writing to `.git`, `.codewhale`, `.env` files and other places that hold credentials, as the main session already does. An implementation sub-agent could change these without asking. The same sub-agents also ask before writing outside the workspace and before using a plugin tool that does not name the file it changes.
