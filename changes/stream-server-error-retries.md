---
section: Added
---

`[stream] server_error_retries` (default `0`, maximum `3`) sends a request again after the provider answered it with a 5xx before any output arrived, because upstream gateways return 503 for a moment and recover while a single one used to end the turn; it is off by default and separate from `stream.unknown_outcome_retries`, since a 5xx means the provider refused the request, so nothing was generated and nothing was billed, whereas an unknown outcome may already have been charged, and a model that is listed but not serving answers 503 to every attempt, so the retry stays opt-in and the repeated-failure notice still names that case.
