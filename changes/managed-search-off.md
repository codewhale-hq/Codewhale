---
section: Fixed
---
`[search] third_party = "off"` in a managed configuration or a profile now turns third-party web search off in every session and sub-agent. Before, the value in your own `config.toml`, or leaving it unset there, took its place and searches were still sent.
