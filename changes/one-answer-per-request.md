---
section: Fixed
issues: #7812
credit: @LmeSzinc
---
Requests no longer carry a `[harness]` status line after every tool result. Version 0.10.5 added that line as new user text on each step and dropped it from the next request, which gave the model a new user message between tool calls and broke prompt-cache reuse at that point. Provider rate limits and high context use are now reported once, as saved session history.
