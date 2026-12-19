---
section: Fixed
issues: #6184
prs: #7858
---
A blocking Gemini request, such as a compaction summary, now stops at the 30-minute non-streaming request limit even when the provider keeps sending SSE keep-alive comments without an answer. Streaming turns keep their existing deadlines.
