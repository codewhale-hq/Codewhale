---
section: Fixed
issues: #7812
credit: @LmeSzinc
---
Requests no longer carry a `[harness]` status line after every tool result. Version 0.10.5 added that line as new user text on each step and dropped it from the next request, which gave the model a new user message between tool calls and broke prompt-cache reuse at that point. Rate limits on the provider in use and high context use are now reported as saved session history: high context use once, and rate limits with an expiry time, again only if they outlast it.
