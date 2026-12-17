---
section: Fixed
issues: #7813
credit: @7jrxt42BxFZo4iAnN4CX
---
Failed tool calls now show their reason in the terminal transcript. Errors wrap onto the next line instead of being cut at the edge of the window, including errors that name a file path and long shell failures. Very long errors stay short and name the key that opens the full text. A sub-agent request that fails before the agent starts now has a row too.
