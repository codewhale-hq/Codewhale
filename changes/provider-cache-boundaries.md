---
section: Fixed
issues: #7913
---
Claude requests through Anthropic and OpenRouter preserve explicit cache lifetimes and count tool markers toward the four-marker limit. Custom Messages endpoints keep their existing cache behavior.
