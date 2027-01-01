---
section: Changed
issues: #8055, #7904
---
Long sessions keep prompts and replies in scrollback. The tool inspector copies only a bounded excerpt of large results. When its 8 MiB output budget fills, it releases successful results before failure details and keeps the command lines. Older command, read, search and MCP results become one-line summaries. Failures keep their output.
