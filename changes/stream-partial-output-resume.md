---
section: Fixed
prs: #7988
credit: @SparkofSpike
---
Codewhale can continue a reply after a connection drops mid-sentence. It keeps the partial text as context and skips continuation after cancellation or a tool call. Each continuation is a new request that may incur charges. Set `partial_output_retries` under `[stream]` to control the number of attempts (default 2, maximum 5, 0 disables).
When the connection fails before any output and the provider may have received the request, the error now explains how `stream.unknown_outcome_retries` controls retries.
