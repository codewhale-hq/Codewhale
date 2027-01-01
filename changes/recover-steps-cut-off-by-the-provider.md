---
section: Fixed
---
A chat no longer stops when the provider's connection drops while the model is still thinking or writing a command. Codewhale discards the unfinished command without running it and asks for the step again, up to `stream.partial_output_retries` times (2 by default).
