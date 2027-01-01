---
section: Fixed
---

Chat Completions, Anthropic Messages and Responses now keep recognized authentication, quota and rate-limit errors in the command result and request receipt, even when the provider returns HTTP 200 with a generic message.
