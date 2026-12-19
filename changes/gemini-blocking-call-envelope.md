---
section: Fixed
issues: #6184
---
A blocking Gemini request, such as a compaction summary, now stops at the non-streaming request limit even when the provider keeps sending SSE keep-alive comments without an answer. Streaming turns keep their existing deadlines.
