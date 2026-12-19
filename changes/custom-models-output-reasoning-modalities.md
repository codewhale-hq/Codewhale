---
section: Fixed
---
Honored explicit `[[custom_models]].limit.output` declarations above 65,536 tokens (still bounded by the context window and any `CODEWHALE_MAX_OUTPUT_TOKENS` override), replayed observed `reasoning_content` on custom and OpenAI-compatible routes without injecting placeholders, and preserved positive `[[custom_models]].modalities.input` image declarations as `Supported`.
