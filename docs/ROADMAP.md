# Roadmap

Use the [milestones](https://github.com/codewhale-hq/Codewhale/milestones)
for current priorities. Each issue tracks its scope and remaining work.
This page explains the goals those decisions serve.

## How the project improves

Tell us where a workflow breaks. Include the version, platform, steps and
what you expected. A small example on a machine or provider we don’t have
can be as useful as a patch. [Contributing](../CONTRIBUTING.md) explains
how to share feedback and prepare a change.

## Long-term goals

### 1. One engine behind every way to use it

The terminal, desktop, local web UI and editor integrations should all
benefit from a fix to the same Rust turn loop. Use the
[architecture](ARCHITECTURE.md) and [Runtime API](RUNTIME_API.md) to
find the shared owner before adding client behavior.

### 2. Every model is a peer

Make a provider's capabilities, costs and limits visible before a run.
Use [provider profiles and model selection](MODELS_AND_PROVIDERS.md)
to describe differences. Test changes with [hosted and local models](PROVIDERS.md).

### 3. You stay in control, and you can see what happened

Make permission requests specific, show what actually ran and distinguish
unknown costs from free calls. Check [sandbox coverage](SANDBOX.md) on
the target platform and [how to verify a run](RECEIPTS.md).

### 4. Many agents working side by side

Keep long tasks recoverable across restarts, cancellation and changes in
context. [Fleet](FLEET.md), [subagents](SUBAGENTS.md) and
[workflows](WORKFLOW_AUTHORING.md) need clear ownership and visible results.

### 5. Bring what you already have

Preserve existing project instructions, compatible settings and plugins.
Report specific gaps against the [Claude Code import guide](CLAUDE_PLUGIN_COMPAT.md),
[MCP](MCP.md) or the [DeepSeek Harness package results](DSH_COMPATIBILITY.md).

### 6. For everyone, in their language, on their machine

Improve input methods, translations, screen reader support and installation
on more platforms. See [localization](LOCALIZATION.md),
[accessibility](ACCESSIBILITY.md) and [installation](INSTALL.md).

### 7. A project that helps build itself

Help people turn a reproducible issue into a reviewed change. Keep
[user memory](MEMORY.md) and [skills](SKILLS.md) inspectable and give
users control over what carries into future sessions.

## Releases

A milestone describes planned work. Use the
[release page](https://github.com/codewhale-hq/Codewhale/releases)
for published downloads and the [changelog](../CHANGELOG.md) for changes.
For a specific build, read the docs at its tag.

## Where to start

- The [help wanted](https://github.com/codewhale-hq/Codewhale/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22)
  label marks scoped issues that a contributor can pick up, and you can comment
  on one to claim it.
- You can add a 👍 to any [open issue](https://github.com/codewhale-hq/Codewhale/issues)
  you care about, and we read that as a real signal.
- [Ideas](https://github.com/codewhale-hq/Codewhale/discussions/categories/ideas)
  in Discussions is the place for something you want to talk through before it
  becomes an issue.
- You can chat on [Discord](https://discord.gg/37gfS3ksug), or add `hunterbown`
  on WeChat and ask to join the Whale Brothers group. Everyone is welcome.
