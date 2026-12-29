# Skills Manager

In the terminal, `/skills` opens **Plugins → Skills**. Enter on a skill opens the dedicated manager, also available directly through `/skills manage`, for existing install, update, remove, and trust operations. `/skill <name>` still activates a skill, and the explicit inspection, remote, sync, and suggestion subcommands remain available.


> 阅读简体中文版：[zh_hans/SKILLS.md](zh_hans/SKILLS.md)

Everything you add to Codewhale is a plugin: a skill you set up by hand is a
plugin of the kind **Skill**, and a skill inside a plugin bundle belongs to that
plugin. Skills are managed under Plugins → Skills and Customize ›
Skills. This page keeps the word "skill" for the kind; files, trust
and the `/skills` commands are unchanged.

Skills are reusable `SKILL.md` instruction packs. Codewhale discovers them from
several roots, but **only Codewhale-owned directories are writable**. The unified
`/skills manage` manager is the interactive surface for audit and mutation; slash
aliases share the same write path.

For Claude Code plugin boundaries, see [CLAUDE_PLUGIN_COMPAT.md](CLAUDE_PLUGIN_COMPAT.md).
For `skills_dir` and `[skills]` config keys, see [CONFIGURATION.md](CONFIGURATION.md).

## Architecture (four layers)

| Layer | Role |
| --- | --- |
| **Root catalog** | Single source of precedence and ownership (`SkillRootCatalog`). |
| **Audit** | Read-only, unmerged on-disk inventory (status, digest, actions). |
| **Mutation controller** | Only writer for install / import / update / remove / trust. |
| **Skills manager view** | TUI: emits events only; never writes files itself. |

Runtime discovery (`SkillRegistry`) still merges skills for the model. Audit
intentionally does **not** merge — it shows every on-disk copy so conflicts and
shadowing stay visible.

## Ownership and roots

**Writable (Codewhale-owned)**

| Scope | Path |
| --- | --- |
| Project | `<workspace>/.codewhale/skills/` |
| Global | `~/.codewhale/skills/` |

**Read-only compatible** (discover / import source only — never mutated in place)

Examples: `<workspace>/.agents/skills`, `./skills`, `.claude/skills`,
`.cursor/skills`, `.opencode/skills`, `~/.agents/skills`, `~/.claude/skills`,
and similar harness layouts.

**Audit-only (not runtime-active)**

- Flat `<workspace>/skills` is an audit candidate until `[skills] flat_workspace_root = true`; an explicit `skills_dir` can also select it.
- `.codex/skills` appears in **compatible** audit scans so operators can see it.
  It does **not** join the runtime discovery set.

Configured `skills_dir` that is not one of the owned Codewhale roots stays
read-only. Discovery and the manager can list it; mutations still target owned
project/global roots only.

Within each scope, the owned `.codewhale/skills` root wins name collisions.
Project order is `.codewhale`, `.agents`, `.claude`, `.opencode`, `.cursor`, then
an opted-in flat `skills` root. Global order is `.codewhale`, `.agents`, `.claude`,
then legacy `.deepseek`. Project roots precede global roots. Shadowing warnings
name both copies, so install and update select the owned copy in that scope.

Every root inside the workspace — owned, compatible, or a configured
`skills_dir` that resolves there — loads only once the workspace is trusted
(`/trust on --save`). Until then discovery names the skipped directories in its
warning, and the session's skills directory falls back to the global one.

## Slash commands

| Command | Behavior |
| --- | --- |
| `/skills` | Opens Plugins → Skills (owned-only scan, **no network**). |
| `/skills manage` | Opens the dedicated Skills Manager for audit and mutation. |
| `/skills <prefix>` | Text list filtered by name prefix. |
| `/skills inspect` | Text discovery mode, searched directories, and source paths. |
| `/skills --remote` | Explicit registry listing (network). |
| `/skills suggest <task>` | Rank up to three remote skills for a task, with matching evidence and an explicit install command (network; no install). |
| `/skills sync` | Explicit registry → local cache sync (network). |
| `/skill <name>` | Activate a skill for the next turn. |
| `/skill install [--project\|--global] <spec>` | Install via mutation controller. |
| `/skill update [--project\|--global] <name>` | Update a managed skill from its registry provenance. |
| `/skill uninstall [--project\|--global] <name>` | Remove a managed skill. |
| `/skill trust [--project\|--global] <name>` | Write digest-bound advisory trust. |

Notes:

- There is **no** `/skills audit` subcommand. Use the manager (and `c` to toggle
  compatible roots) or `/skills inspect` for discovery details.
- Bare `/skill install <spec>` (no scope flag) installs into the Codewhale
  **global** owned root.
- `/skills suggest` only reads the curated registry through the existing
  network policy. It never downloads, trusts, enables, or activates a skill;
  each result gives a separate `/skill install <name>` command for the user to
  choose.
- If the same name exists in both project and global owned roots, update /
  uninstall / trust require `--project` or `--global`.
- If a name exists only under a compatible external root, writes are refused;
  import it through `/skills manage` instead of editing harness directories.

## Skills Manager (TUI)

Direct manager path: type `/skills manage` and confirm. The surface is zero-network on
open (owned-only audit).

| Key | Action |
| --- | --- |
| `↑`/`↓` or `j`/`k` | Move selection |
| `Enter` | Primary available action / confirm pending prompt |
| `i` | Import (external → owned) |
| `u` | Update (managed + registry provenance) |
| `r` | Remove (managed; confirms first) |
| `t` | Trust (managed; digest-bound) |
| `s` | Toggle import target: project ↔ global |
| `c` | Toggle scan: owned-only ↔ compatible (still local disk only) |
| `Esc` | Cancel confirm, or close the manager |

The view never calls install helpers or touches the filesystem. It emits a
mutation request; the host runs the controller, shows a receipt, and rebuilds
the inventory.

## System starter skills

A fresh installation writes six skills under `$CODEWHALE_HOME/skills/.system/`. Use `skill-creator`, `skill-installer`, and `plugin-creator` to extend Codewhale, `help` to look up providers, models, agent routes, commands and settings, `forget` to manage memory, and `review` to review changes. Find optional workflow, Office, consumer, and Cordis packs in the [Codewhale plugin marketplace](https://github.com/codewhale-hq/codewhale-plugin-marketplace/tree/main/skills). User and trusted project skills with the same name take precedence.

The repository keeps guides for [contributor onboarding and feedback](skills/README.md).
The maintainer and release-operator skills have been retired.

Discovery keeps a separate snapshot for each skill directory. Worktrees can reuse a shared user directory. Editing a skill, changing its ownership marker or changing the applicable workspace boundary causes discovery to check that directory again.

### Invocation and alias metadata

Bundled and user skills may declare two runtime-routing fields in frontmatter:

| Field | Meaning |
| --- | --- |
| `invocation: model+user` | The default; the skill appears in the model's compact catalogue and can be loaded by the model or user. |
| `invocation: explicit-only` | The skill remains loadable by an explicit name, but is omitted from the model catalogue so opt-in instructions do not become ambient context. |
| `aliases-for: name, other-name` | Additional lookup names for the same canonical skill. Aliases are not separate catalogue entries and do not duplicate prompt content. |

`disable-model-invocation: true` makes a skill explicit-only. `user-invocable:
false` hides it from user menus and refuses explicit activation while preserving
model selection. Setting both disables both paths. Boolean spellings `true/false`,
`yes/no`, `on/off`, and `1/0` are accepted; invalid policy booleans fail closed.
The model's catalog, list/query, and `load_skill` enforce model eligibility; the
user's slash and command palettes enforce user eligibility. `argument-hint` is
shown beside user-facing descriptions. `when_to_use` joins the routing description
as `Use when:`.

The runtime and installer share one frontmatter validator. Runtime accepts missing
descriptions and heading-only Markdown with warnings; installation requires a
frontmatter block, a nonempty description, and a path-safe name. A name/directory
mismatch warns without renaming the file. Nested `metadata` stays nested; flow
and block lists share the same interpretation. `license`, `compatibility`,
`metadata`, localized descriptions, and `x-*` extension keys are accepted silently.
Unknown keys warn once. `allowed-tools` / `disallowed-tools`, `model`, `context`,
and `agent` warn because they grant no tool, approval, provider, or fork authority.
The existing workspace-trust and reviewed-plugin byte/hash gates still apply.

Missing or unknown invocation values retain the historical `model+user`
behavior. Canonical names win over aliases when a collision exists. Loading a
skill reports its canonical invocation and aliases so receipts remain
inspectable.

Mention `$review` in a user message to load an enabled skill for that turn. If names collide, link the discovered skill file. Skills marked `allow_implicit_invocation: false` or `explicit_only: true` require explicit user invocation. The same policy can be declared as `policy.allow_implicit_invocation` in `agents/openai.yaml`. The regular Turn-1 skill index and `always_load` settings are applied independently and are restored after compaction.

When `read` returns lines from the active native copy of a model-invocable `SKILL.md`, the tool result records the skill and the implicit access. File reads retain normal workspace permissions. The invocation policy controls skill discovery and activation.

```text
[review](.codewhale/skills/review/SKILL.md)
```

Use `agents/openai.yaml` to declare dependencies by name.

```yaml
dependencies:
  tools:
    - type: mcp
      value: local-docs
    - type: tool
      value: read
```

When a user mentions the skill, Codewhale can start an enabled, approved lazy
MCP server with that exact name. The turn’s tool restrictions still apply.
Tool names are shown as guidance. Configure and approve new servers through
the normal MCP setup flow.

Project MCP approval applies to the reviewed configuration. After a configuration change, review and approve the updated file before the skill can start that server.

### Running a companion script

To run a listed companion script, pass `skill_script` to the `bash` tool. Set `name` to an enabled native skill that permits model invocation and `path` to the script’s path relative to its skill directory. In `command`, use `node` for a `.mjs` file or `sh` or `bash` for a `.sh` file, followed by the same file’s absolute path and any literal arguments. The local runner requires Node.js for both types of script.

Skill scripts run locally under the usual shell approval and sandbox rules. The receipt records the skill, entry path, and SHA-256 of the source supplied to the interpreter. Set `skill_script.sha256` to require a particular digest. A script can produce a launch receipt and still exit with an error.

JavaScript companions require synchronous Node.js module hooks, introduced in Node.js 22.15 and 23.5. Relative imports resolve from the companion’s original location. On Unix, the shell reads the verified source through a file descriptor. It receives the original script path as `$0` and the literal arguments as `$1`, `$2`, and so on. Use `dirname "$0"` to locate neighboring files. In Bash, `BASH_SOURCE[0]` identifies the descriptor. Windows supports JavaScript companions. [Node.js module hooks](https://nodejs.org/api/module.html#moduleregisterhooksoptions)

### Non-ASCII names and saved activation

ASCII names keep their existing command spelling. A name containing non-ASCII
characters gets a stable ASCII ID: a shortened old slug plus 32 hexadecimal
SHA-256 digits, at most 64 characters per skill-name segment. The hash uses
trimmed UTF-8 with ASCII case folding; it does not transliterate or merge Unicode
normalization forms. Unqualified raw names and those IDs select the same body.
Package directories stay in place. Qualified lookup requires the declared canonical
namespace, with ASCII case folding and no punctuation folding: `Team.Plugin:技能`
cannot select a skill in `team-plugin`.

Previously disabled lossy names such as `skill` or `pdf` continue to suppress
every corresponding renamed skill. Enabling one exact catalog ID enables only
that identity, including a literal ASCII skill named `skill`; it does not enable
its formerly colliding siblings. Toggle requests use the exact ID returned by
`GET /v1/skills`. Plugin bundle trust remains a separate gate.

Activation still uses one `skills_state.toml` file and its `disabled` array.
Reserved `!codewhale-skill-state:1:*` entries preserve legacy veto history and
exact enable choices through older writers, using the same lock and atomic
write. Listing/discovery do not rewrite the file. Unknown versions or malformed
reserved entries are errors and are left untouched; existing recovery behavior
keeps native skills available but hides reviewed plugin skills when policy
cannot be read.

This is **not simultaneous-version activation compatibility**. v0.10.0 readers
cannot enforce new per-identity disables, and their lossy or no-op toggles cannot
express every new choice. Upgrade every runtime sharing the state directory
before relying on consistent controls. Retaining marker strings through an old
write does not give that old binary the new identity semantics.

### Starter names and aliases

`create-skill` selects `skill-creator`. `code-review` selects `review`. `help` is listed to the model, so a question about Codewhale itself can load it. It routes to the `codewhale_info` tool, `codewhale auth list`, `codewhale doctor --json`, `/fleet models` and the website index (`https://codewhale.net/llms.txt`), and tells the model never to read `config.toml` or credential files to find providers. To keep it out of the listing, add `help` to `[skills.bundled] explicit_only`. Optional packs declare their own names and aliases.

### Catalog fixture matrix (provider-free)

[`crates/skills/assets/skills-catalog-matrix.json`](../crates/skills/assets/skills-catalog-matrix.json)
is an **authored** expectation table covering every bundled skill: canonical
name, tier, invocation, aliases, whether it renders as an ambient catalogue
entry, and which of its aliases are shadowed by another canonical name. The
tests in `crates/skills/src/catalog_matrix.rs` assert a bijection between
that fixture and `BUNDLED_SKILLS`, so the shipped pack cannot change without an
explicit fixture update.

What those tests do and do not claim:

- They validate **deterministic registry / catalog / resolver behavior**:
  install, parse, eligibility, explicit load, non-activation, alias resolution,
  explicit-only exclusion, collision precedence, and prompt budget.
- They validate **nothing about semantic LLM routing**. Whether a model chooses
  `debug` for a stack trace is a live-provider question; see
  [LIVE_SMOKE.md](LIVE_SMOKE.md).

Collision and prompt-budget invariants asserted today:

| Invariant | Meaning |
| --- | --- |
| Canonical wins | A canonical bundled name always beats another skill's alias when both names match. |
| Single alias owner | No two bundled skills may claim the same alias. |
| No duplicate entries | Each canonical name renders at most one catalogue line; aliases render zero. |
| Budget headroom | The shipped pack alone renders under the window-scaled skills budget (2,400 characters at the default 128k window, the index floor) with **no** "additional skills omitted" line, so user skills are never silently displaced. |
| Bounded preview | Descriptions stay single-line and respect `[skills] listing_max_description_chars` (default 120) in the catalog preview. |

### Locale-aware routing metadata

`description_<tag>` frontmatter is supported (exact tag, then primary subtag,
then the canonical description — with Traditional Chinese excluded from the
Simplified `zh` fallback). **No bundled skill ships a localized routing
description**, and none is fabricated. The shipped contract is therefore an
explicit, tested fallback:

- For every skill in the bundle × every locale in `Locale::shipped()` — all 15
  of `en`, `ja`, `zh-Hans`, `zh-Hant`, `pt-BR`, `es-419`, `vi`, `ko`, `ca`,
  `de`, `fr`, `id`, `hi`, `ru`, `uk` (`crates/localization/src/lib.rs:70-88`) —
  `description_for_locale` returns the canonical English description.
- The rendered catalogue block is byte-identical across all shipped locales.
- Exact-tag match, primary-subtag fallback (`pt-BR` → `description_pt`), and
  English fallback are covered against a synthetic authored fixture, so the
  resolution paths stay tested even while the bundle itself is English-only.

If a bundled skill later ships localized routing metadata, the parity test
fails until source-backed coverage is added for it — the fallback contract
cannot silently absorb a translation.

## Audit statuses

Each audited row carries precedence and relationship flags:

| Status | Meaning |
| --- | --- |
| **Active** | Highest-precedence copy for that canonical name in the scan. |
| **Shadowed** | Same name exists at a higher-precedence root. |
| **Duplicate** | Same canonical name and same package digest as another copy. |
| **Conflict** | Same canonical name, different package digest. |

External skills with no owned peer (and a valid digest) are **import
candidates**. Externals that conflict with or exactly duplicate an owned copy
can still offer Import — duplicate → already present; conflict → confirm replace
in the selected import scope.

## Provenance and markers

Managed installs write schema **v2** metadata under the skill directory:

**`.installed-from` (v2)** — written last on successful install/import:

```json
{
  "schema_version": 2,
  "spec": "github:owner/repo",
  "url": "https://…",
  "source_checksum": "…",
  "content_digest": "…",
  "installed_name": "my-skill",
  "registry_version": null
}
```

- `content_digest` is a bounded package tree hash (not SKILL.md alone).
- Display of URLs strips userinfo, query, and fragment.
- Imports use a local `import:…` provenance and **cannot** be updated from a
  registry; re-import or remove them instead.
- Legacy v1 markers are recognized as managed with
  `LegacyMetadataUnknown` integrity until refreshed.

**`.trusted` (v2)** — advisory, digest-bound:

```json
{
  "schema_version": 2,
  "content_digest": "…"
}
```

Trust records review intent. It does **not** sandbox the skill or auto-approve
tools. Content updates clear trust so a stale marker cannot outlive the bytes.

Manual skills (owned root, no managed marker) are visible but not
update/remove/trust through the managed actions.

## Package digest and safety

Audit and mutation share a bounded package digest:

- Regular files only; symlinks that escape the skill root or cycle → fail closed.
- Caps on total size, file count, and depth.
- Mutations re-check an expected digest before write (TOCTOU).
- Import/replace keeps a `.bak` until digest + marker finalize succeed; failure
  restores the previous owned package.

## Readiness

The audit model has a readiness field and optional provider hook for a future
readiness cache ([#4407](https://github.com/codewhale-hq/Codewhale/issues/4407)).
Today, when no cache is wired, readiness is always **`Unknown`**. The manager
does not run readiness probes and does not block mutations on readiness.

## Config knobs

Installed skills from trusted project roots, `~/.codewhale/skills`, enabled plugins with descriptions, and compatible roots (excluding Cursor/Claude vendor defaults under `/.cursor/` and `/.claude/`) are surfaced once per parent session in a bounded 3-tier `<codewhale:runtime_event kind="skills_context">` history message. Putting the index in a session history event keeps the static system prompt cache-stable and re-injects automatically after `/compact`. Sub-agents continue loading skills on demand through `load_skill`. `[skills] listing_max_description_chars` sets the per-entry description ceiling (1–40,000, default 120), and `listing_budget_fraction` sets the listing's share of the resolved route window (greater than 0 and at most 1). The budget starts at 0.002 of the window when unset and can grow to fit previews. An explicit value fixes the share. Codewhale estimates four characters per token and limits the budget to 2,400–40,000 characters. `/context` and `codewhale doctor --context-json` use the same preview settings and record zero static-prompt tokens for it. Explicit profile values override inherited values independently.

`[skills] always_load = ["<skill-name>"]` (default `[]`, mirroring `[tools] always_load`) preloads the full body of each named skill into the session's `skills_context` message at session start. An entry that cannot be preloaded is reported rather than dropped silently, and the warning names the cause: a name `[skills.bundled]` policy excludes, a skill whose `invocation` forbids model loading, or one that matches nothing at all. Warnings are status events — visible in the TUI but not on `exec` stdout — and the model also sees them in its skills block.

Bundled policy governs installed copies only: discovery applies `disabled` and `selected` to a shipped copy, identified by its path and a byte-for-byte body match, so a skill you wrote yourself survives them. `always_load` sees the result rather than re-deciding it — a name the registry carries is preloaded as-is, and only a name the registry does not carry is reported against the bundled list that excludes it. Naming your own skill in both `always_load` and `disabled` is therefore not a configuration error; the entry loads. Preloaded bodies are capped at 64 KiB per skill and 128 KiB total with a warning if truncated.

For a large catalog, tune both settings together. Raising only the description cap can still leave too little room for the full list. For example, a cap of `400` and a fraction of `0.05` allow up to 25,600 characters for the whole index on a 128,000-token route. Check the result with `codewhale doctor --context-json`. When the full list exceeds its budget, the renderer reserves up to 40 characters per description before sharing the remaining space. If `listing_budget_fraction` is unset, the budget first grows, up to 40,000 characters, until those previews fit; a fraction you set, including `0.002`, is applied exactly. If even those previews cannot fit, it lists names. Automatic compaction retains the latest catalog or its withdrawal.

The preview favors trigger clauses (`Use when:` and localized markers such as `Триггеры:` or `触发条件：`) and shortens descriptions before falling back to names; the names-only tier keeps a skill's path when it fits. When descriptions are shortened, the context report includes a count in the preview detail. Descriptions exceeding the configured cap without a recognized trigger produce a load warning. `/skills inspect` shows a localized note with the same effective cap.

### Reading skills context diagnostics

`/context` lists **Available skills** as an omitted, zero-static-token preview. It is not part of the static system prompt. When the current parent session contains a `<codewhale:runtime_event kind="skills_context">` history message, `/context` separately identifies its active contribution as **Skills context history** and estimates its history tokens. This can include preloaded skill bodies as well as the catalog. If no such event is present, the report says so.

`codewhale doctor --context-json` uses the same discovery settings to preview **Available skills**, still with zero static-prompt tokens, but doctor has no live session history. It does not inspect an active parent `skills_context` event; the **Skills context history** entry says that contribution is unavailable. The preview describes current files and configuration, not what a running session sent.

`load_skill name="list"` shows concise descriptions for project and Codewhale skills and counts global compatible skills by source. Use `name="list-all"` or `include_external=true` to list those skills individually. A multi-word `query` searches names, aliases, and full descriptions across both groups. Loading an exact name returns the full skill body. `listing_max_description_chars` also caps the descriptions in this list, keeping a recognized trigger clause when it shortens one. For filesystem skills, the companion list includes regular files beside `SKILL.md` and in subdirectories up to 4 levels deep, at most 128 files (32 per directory), keeping shallower files first when it is cut off. It skips hidden entries, symlinks, `__pycache__` and `node_modules`, says how many more files exist when it is cut off, and is empty for plugin skills. Companions of a global skill outside the workspace are opened with a shell read, because `read` is workspace-scoped.

```toml
# Optional override for discovery preference (not automatically a write target
# unless it is the Codewhale project/global owned path).
skills_dir = "/path/to/skills"

[skills]
# When true, runtime discovery skips cross-tool roots (.claude, .agents, …).
# Owned Codewhale roots and an explicit skills_dir override still apply.
scan_codewhale_only = false
listing_max_description_chars = 120
# listing_budget_fraction = 0.002
always_load = []

# Optional registry / install size overrides used by --remote, sync, and install.
# registry_url = "https://…"
# max_install_size_bytes = 5242880
```

See [CONFIGURATION.md](CONFIGURATION.md) for the full config surface.


### Bundled skills

Configure the system pack independently of your discovery directories.

```toml
[skills.bundled]
install = "auto"
disabled = ["forget"]
explicit_only = ["review"]
```

The installer records its content fingerprint and selected names in `.system/.fingerprint`. With `auto`, deleting an installed starter opts out of that copy. Setting `skills_dir` skips automatic installation. Use `all` to repair missing enabled starters, or `none` to skip installation. Discovery continues in all three modes.

An empty `selected` list enables the entire pack. A nonempty list selects specific starters. `disabled` excludes a starter, and `explicit_only` reserves it for user invocation. These settings apply to recognized shipped copies. User-authored skills and managed installs keep their own invocation policy.

When upgrading a generation-marked flat pack, Codewhale checks the body and companion files against shipped hashes before retiring a copy. Edited files and directories with additional material stay available. Use `/skills inspect` for paths and selection reasons, or `codewhale doctor --full` for the installation status.

## Operator checklist

1. Prefer `/skills manage` for day-to-day management; keep `--remote` / `sync` explicit.
2. Never hand-edit `.claude` / `.agents` / `.cursor` trees to “install” for
   Codewhale — import into `.codewhale/skills` instead.
3. Treat `.trusted` as advisory documentation of review, not a security boundary.
4. After registry updates that change content, re-trust if you still want the
   advisory marker.
5. Dual project+global copies of the same name need an explicit scope flag on
   CLI mutations.
