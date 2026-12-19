---
section: Fixed
issues: #6184
prs: #7824
credit: @NieZhuZhu
---
A blocking request on a Responses API route, such as a compaction summary, now stops at the 30-minute non-streaming request limit even when the provider keeps sending SSE keep-alive comments without an answer. Streaming turns keep their existing deadlines.
