---
section: Fixed
---
Stopped treating a model listing that omits `tools` from `supported_parameters`
or its feature list as an explicit refusal to call tools: for generic
OpenAI-compatible route offerings, only an explicit `tool_call: false` /
`supports_tools: false` / `capabilities.tools.supported: false` now marks
native tool calls unsupported, so gateways with incomplete capability metadata
(such as opendesign) no longer fail with "The selected provider offering does
not support tool calls".
