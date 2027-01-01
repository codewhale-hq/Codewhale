### Fixed

- Anthropic Messages and Responses streams now report recognized sign-in, rate limit and billing errors in the request receipt and command result even when the provider returns a generic message. These errors still end the request without an automatic retry.
