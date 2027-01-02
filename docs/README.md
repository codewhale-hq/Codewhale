# Codewhale documentation

Start with the [user guide](GUIDE.md). The website renders a subset of these
pages at [codewhale.net/docs](https://codewhale.net/en/docs); the Markdown here
is the source. Translations live in [`id/`](id) and [`zh_hans/`](zh_hans).

## Get started

- [Installing Codewhale](INSTALL.md): the desktop app and the terminal app,
  including PATH help and shell completions
- [User guide](GUIDE.md): first run, sessions, commands, everyday workflows
- [Sign in to a Codewhale account](ACCOUNT.md)
- [Keybindings](KEYBINDINGS.md)
- [The whale view](PET_MODE.md): `/whale` shows a glanceable whale per terminal, with replies and agents on demand
- [Modes and permission postures](MODES.md), [Auto-Review](AUTO_REVIEW.md), and [Creator mode](CREATOR_MODE.md)
- [Configuration](CONFIGURATION.md) and [HTTP rate-limit retries](rate-limit-retries.md)
- [Providers and local models](PROVIDERS.md), [models and providers](MODELS_AND_PROVIDERS.md),
  [local model reasoning controls](LOCAL_MODEL_REASONING.md),
  and [Mistral Vibe Code](MISTRAL_VIBE.md)
- Platform notes: [Docker](DOCKER.md), [Termux / Android](TERMUX.md),
  [HarmonyOS](HarmonyOS.md), [environment caveats](ENVIRONMENTS.md),
  [classroom and lab installs](CLASSROOM_INSTALL.md)

## Using Codewhale

- [Local browser client](WEB.md) (`codewhale web`)
- [Cloud computer dispatch (preview)](CLOUD_DISPATCH.md)
- [Use Codewhale from your editor](ACP.md) (`codewhale serve --acp`)
- [Run other agents in Codewhale](OTHER_AGENTS.md)
- [Agent fleet](FLEET.md), [sub-agents](SUBAGENTS.md), and the
  [fleet and workflow tutorial](FLEET_WORKFLOW_TUTORIAL.md)
- [Session roles](SESSION_ROLES.md): tell a conversation which work it owns
- [Workflow authoring](WORKFLOW_AUTHORING.md),
  [automatic workflows](AUTOMATIC_WORKFLOWS.md), and
  [experimental workflow search](WORKFLOW_EXPERIMENTAL_SEARCH.md)
- [Skills](SKILLS.md) and [evaluating skill changes](SKILL_EVALUATION.md)
- [User memory](MEMORY.md)
- [`read_media`](READ_MEDIA.md), [voice input](VOICE_INPUT.md), [speech, translation and video models](MEDIA_MODELS.md), and [`/preview-request`](PREVIEW_REQUEST.md)

## Extending Codewhale

- [MCP servers](MCP.md)
- [Hooks](HOOKS.md)
- [Installing plugins](PLUGINS.md), [writing a plugin](PLUGIN_AUTHORING.md),
  [plugin bundles](PLUGIN_BUNDLES.md), [plugin-defined AI providers and OAuth](PLUGIN_PROVIDERS.md),
  [the first-party marketplace](PLUGIN_MARKETPLACE.md), [organization plugin allowlists](MANAGED_PLUGIN_POLICY.md),
  and [Claude plugin compatibility](CLAUDE_PLUGIN_COMPAT.md)
- [Writing a plugin tool](EXTENSIONS.md) (experimental `extension_host`)
- [LSP: PHP and custom language servers](LSP_PHP_CUSTOM.md)
- [Runtime API and integration contract](RUNTIME_API.md) and [Native Runtime attachment](NATIVE_RUNTIME.md)
- [GitHub App setup](GITHUB_APP.md) and the [GitHub review bot action](GITHUB_ACTION.md)
- [DeepSeek Harness integration](INTEGRATIONS_DSH.md),
  [DSH plugin compatibility](DSH_PLUGIN_COMPAT.md) and the
  [published DSH package table](DSH_COMPATIBILITY.md)

## Safety and trust

- [Authorization order](AUTHORIZATION_ORDER.md)
- [Sandbox threat model](SANDBOX.md)
- [Workroom security model](WORKROOM_SECURITY.md)
- [Runtime receipts](RECEIPTS.md)
- [Signed cloud facts](CLOUD_FACTS.md)
- [Telemetry](TELEMETRY.md)
- [Accessibility](ACCESSIBILITY.md)
- Security reports: see [`.github/SECURITY.md`](../.github/SECURITY.md)

## Architecture

- [Product](PRODUCT.md), [architecture overview](ARCHITECTURE.md), and [workspace crates](reference/crates.md)
- [Agent runtime](AGENT_RUNTIME.md) and [Codewhale Agent](CODEWHALE_AGENT.md)
- [Command and control-plane contract](COMMAND_CONTROL_PLANE.md)
- [Tool surface](TOOL_SURFACE.md)
- [Runtime HTTP route inventory](RUNTIME_ROUTES.md) and [exact route inventory](ROUTE_INVENTORY.md)
- [Prompt-cache stability](CACHE.md)
- [Workroom architecture](architecture/WORKROOM_ARCHITECTURE.md)
- [Command dispatch](architecture/command-dispatch.md) and [delegation](architecture/delegated-coordination.md)
- [Runtime and terminal boundaries](design/TUI_DECONSTRUCTION.md) and [extension host](EXTENSIONS.md)

## Contributing and operating

- [Roadmap](ROADMAP.md): long-term goals, releases and where to help
- [Contribution guide](../CONTRIBUTING.md) and [agent ethos](AGENT_ETHOS.md)
- [Website design](design/DESIGN.md), [web voice](design/WEB_VOICE.md),
  [status bar colors](design/STATUS_BAR_COLOR_GRAMMAR.md) and [whale companion](design/DOT_WHALE_PET.md)
- [Voice and terminal charter](VOICE.md), [motion contract](MOTION_CONTRACT.md),
  and [settings picker framework](design/SETTINGS_PICKER_FRAMEWORK.md)
- [Issue triage](ISSUE_TRIAGE.md)
- [Build and test performance](BUILD_PERFORMANCE.md)
- [Live smoke runs](LIVE_SMOKE.md)
- [Localization matrix](LOCALIZATION.md)
- [Dependency maintenance](dependency-maintenance.md)
- [From pull request to stable release](CI_AND_RELEASES.md): CI, receipts, reruns and the nightly channel
- [Release checklist](RELEASE_CHECKLIST.md) and [release runbook](RELEASE_RUNBOOK.md)
- [Operations runbook](OPERATIONS_RUNBOOK.md)
- [Catalog refresh](CATALOG_REFRESH.md) and [CNB mirror](CNB_MIRROR.md)
- Agent skills for contributors: [`skills/`](skills)

## History and reference

- [Feature registry](features.toml): every user feature with its status, first
  release, docs page and owning code, checked against the code by a test
- [Contributors](CONTRIBUTORS.md)
- [Changelog archive](CHANGELOG_ARCHIVE.md)
- [Migrating from DeepSeek TUI](REBRAND.md) and
  [legacy `.deepseek/` paths](LEGACY_PATHS.md)
- Third-party notices for [adapted designs](THIRD_PARTY_NOTICES.md) and
  [vendored sources](../THIRD_PARTY_NOTICES.md)
