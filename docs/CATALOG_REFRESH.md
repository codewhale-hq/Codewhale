# Catalog refresh

> 阅读简体中文版：[zh_hans/CATALOG_REFRESH.md](zh_hans/CATALOG_REFRESH.md)。

How Codewhale keeps model metadata current — what already auto-updates, what
is hand-maintained, and what a scheduled catalog job should (and should not) do.

Related docs: [`MODELS_AND_PROVIDERS.md`](./MODELS_AND_PROVIDERS.md) (single
owner for model-ID resolution, per-provider `models` naming rules, signed
`registry.json` updates, and the planned Platform registry cutover),
[`PROVIDERS.md`](./PROVIDERS.md), RFC
[`rfcs/UNIFIED_PROVIDER_LOGIN.md`](./rfcs/UNIFIED_PROVIDER_LOGIN.md).

---

## Short answer

| Question | Answer |
|---|---|
| Do users need a special model just to refresh models? | **No.** |
| Does Codewhale auto-update the public model catalog? | **Yes, at runtime.** It checks our own list at `https://codewhale.net/api/models/catalog.json` about once an hour and asks [Models.dev](https://models.dev/catalog.json) directly when ours cannot answer. |
| Can I use a model that is on no list yet? | **Yes.** Type its exact ID with `/model` for a provider you have set up. Codewhale assumes cautious limits and shows no price until a list has the facts. |
| Is a complete public model list in the binary? | **Yes, as a dated snapshot.** The compressed public catalog is compiled in with its ETag and fetch time. A newer saved or downloaded list wins; with no valid saved list (or an older one), the built-in copy seeds the picker without waiting for the network and is labeled `bundled`, never `live`. |
| Is the offline bundled seed refreshed automatically? | **Yes, by pull request.** `.github/workflows/catalog-refresh.yml` runs daily, regenerates the seed and opens one PR; a maintainer reviews and merges it. Nothing is pushed to `main`. CI still fails a hand edit (`seed render --check`) and a pin nobody re-locked (`seed age --max-days 30`). |
| Should an LLM rewrite catalog JSON? | **No.** Ingest is deterministic public JSON. An LLM can *review* a PR, not own the source of truth. |

---

## Layers (lowest → highest priority)

The shared catalog compiler applies these layers from lowest to highest:

```
0 bundled Models.dev
10 live Models.dev
12 Codewhale corrections (applied to layers 0 and 10 as they load)
15 verified cloud facts (optional, off by default)
20 exact provider-owned live roster
25 Codewhale account roster
30 config.toml
40 user overrides
policy DENY (final)
```

Codewhale corrections live in `crates/config/assets/catalog_corrections.json`.
They are field patches in the cloud-facts `ModelFact` shape, applied by the same
patch code to every Models.dev row, offline seed and live refresh alike, so a
correction holds on every install. Use one when an upstream fact is true but
misleading for a Codewhale route: `pricing_withheld` (a reason) clears the price
so the route reports it as unknown, for tiered rates, plan quota and billing
surfaces the catalog cannot tell apart; `max_output` and the other fields patch
limits. Every entry carries its reason. Corrections only fix rows that exist,
never add or hide one, and signed cloud facts can still override them. A
corrected row keeps its own source; a price a correction owns reports
`CatalogSource::CodewhaleBundled` as its price source. Do not hand-edit the offline seed
to hold a value back: a live refresh replaces the seed row, so the hold would
work only offline.

Cloud facts use the existing compiler and provider lake, as described in
[`CLOUD_FACTS.md`](./CLOUD_FACTS.md). Capability provenance and price provenance
are separate: a capability patch cannot relabel inherited prices. Cloud price
patches replace the entire price block; unspecified token classes stay unknown.

Route resolution also binds provider kind, configured identity and endpoint.
A fresh provider-owned roster is authoritative for its exact scope. Explicit
model selections remain explicit. Codex account observations/native cache and
Ollama endpoint tags keep their dedicated availability rules; a public catalog
row does not prove that an account can call that model. The installed Codex
`account/read` and `model/list` path is documented in
[`PROVIDERS.md`](./PROVIDERS.md).

Legacy completion lists remain a last fallback where no applicable catalog
exists. Bundled seeds and static transport/billing rules remain release-owned;
refreshing catalog metadata does not introduce a new wire dialect or change
credential/billing ownership.

Key code:

| Piece | Path | Role |
|---|---|---|
| Live fetch + cache | `crates/engine/src/models_dev_live.rs` | Source order, background checks, one cache per source, freshness status |
| Schema / parse | `crates/config/src/models_dev.rs` | Network-free Models.dev JSON shape |
| Compile + provenance | `crates/config/src/catalog.rs` | Ordered sources, independent price provenance, policy deny, id normalization |
| Provider lake merge | `crates/engine/src/provider_lake.rs` | Shared catalog projection with exact route-scoped provider authority |
| Offline seed asset | `crates/config/assets/models_dev.bundled.json` | Compact offline fallback only (`_meta.role` says so) |
| Built-in public catalog | `crates/engine/src/models_dev_live/builtin_catalog.json.xz` + `builtin_catalog.meta.json` | Compressed dated snapshot compiled into the engine (source URL, ETag, fetch/refresh time, sizes, SHA-256) |
| Built-in catalog refresh | `scripts/refresh-public-catalog.py` | Downloads, validates completeness and writes the compressed asset and metadata before a release build |
| Codewhale corrections | `crates/config/assets/catalog_corrections.json` | Field patches applied to every Models.dev row (`crates/config/src/catalog/corrections.rs`) |
| Validation and generator script | `scripts/catalog/catalog_models_dev.py` | Secret-free fetch/validate, seed lock/render/age and `seed discover` (#4117) |
| Scheduled refresh | `.github/workflows/catalog-refresh.yml` | Daily PR that re-locks, discovers new models and regenerates the web facts |
| Script tests | `scripts/catalog/catalog_models_dev_test.py` | Offline shape/scrub checks |

---

## What already auto-updates (runtime)

When the TUI/runtime starts (and is not disabled):

1. Seed pickers from the **saved lists** if present (even if stale). For the
   default public sources, a missing, corrupt or older saved list falls back to
   the **built-in public catalog** compiled into the binary; a saved list at
   least as new as the built-in copy still wins. The built-in copy carries its
   own fetch/refresh date and ETag, reports `bundled` provenance (never `live`)
   and becomes `stale` past the TTL. `CODEWHALE_MODELS_DEV_URL` and
   `CODEWHALE_MODELS_DEV_PATH` overrides keep using only their own source and
   cache. Nothing at startup waits for the network.
2. In the background, check for a newer list when the last check on this
   computer is over **1 hour** old, and about hourly while Codewhale stays open.
   Opening a model picker checks when the last one is over **15 minutes** old.
   After a failed check the next one waits 15 minutes, or 1 minute for a picker.
3. Ask `codewhale.net` first (15 s timeout, generic Codewhale user-agent, **no
   account, key, model use or install identifier**), sending the ETag of the
   saved copy, so an unchanged list costs one short 304 answer. Ask Models.dev
   directly when our address is unreachable, answers with an error or something
   that is not a model list, or has not refreshed for 24 hours.
4. On success: write that source's own cache file and publish the rows into
   ProviderLake as `CatalogSource::ModelsDevLive` — layer 10, carrying no
   endpoint fingerprint. Both lists only describe models, so a refreshed row is
   treated exactly like the layer-0 seed it supersedes and stays correctable by
   layers 12 and 15. `CatalogSource::Live` is reserved for a provider's own
   credential-scoped `/models` answer at layer 20.
5. On failure: keep the saved lists, or the built-in public catalog, or fall
   back to the **bundled** seed. Model selection never hard-fails because a
   list is down, and no list ever changes the selected, saved or default model.

Our list is shown while its last refresh (`x-codewhale-models-updated`) is at
most 6 hours old, even when Models.dev was fetched directly after that, so a
model our maintainers add early appears at the next check and a short outage does
not drop it. Otherwise the newer list is shown, with Models.dev dated by the time
it was fetched. An older copy of our own list never replaces a newer one.

Several Codewhale windows on one computer share the time of the last check
(`models-list-check`, a small locked file), so one of them asks and the others
pick up what it saved. Each process adds a random delay of up to 10 minutes to
its hourly check, so installs do not all ask at once.

The app server also refreshes the lists it reads directly from relays and custom
endpoints, plus the ChatGPT list. Those belong to one account or address, so
they keep their own schedule and never replace the public list above. They
refresh at start and every 6 hours. Every 30 minutes it retries lists that are
out of date or failed on a network error or rate limit, and fetches the ChatGPT
list when it is older than 24 hours or its last refresh failed. If ChatGPT
rejected the sign-in or refused access, or the list has no context sizes, it
waits for the 6-hour refresh.

Codewhale contacts a local server in the background, including at start, only
while it is the active provider. That covers Ollama, vLLM, SGLang and any custom
endpoint on this computer. Opening the model picker or asking for a refresh also
contacts the other local servers you have set up.

A network error or rate limit during a background refresh leaves a list that is
still current in use. Ollama is the exception: its list is marked as failed, so
Codewhale can say that Ollama isn't running. Until a newer ChatGPT list arrives,
the last one still supplies picture support, context size and thinking levels.
The switches that turn off the public list's automatic checks also stop these
repeated checks; the refresh at start still runs.

### Manual force refresh

In the TUI:

```text
/model refresh
```

That checks now, whatever the last check said, and then says whether the list
changed, was already up to date, could not be updated, or is turned off. It
dispatches `AppAction::RefreshModelsDevCatalog`, which runs in the background
and does not block the composer. By default it also checks the signed provider
list. In `[cloud_facts]`, omitting `enabled` enables only the provider registry.
Set it to `false` to disable both channels or `true` to enable the registry and
the model metadata overlay. Signature checks and network restrictions apply.

Runtime clients use the existing route-scoped endpoint:

```text
POST /v1/providers/{id}/models/refresh?force_catalog=true
```

Include `model_provider_id` for a named route. This refreshes the public model
list and that exact provider's model list independently. Omitting
`force_catalog` checks the public list only when the last check is over 15
minutes old and background checks are on; setting it checks now. Concurrent public refreshes share one fetch owner.
`GET /v1/providers` exposes the existing catalog generation as `catalog_revision`.
It and the refresh receipt expose `public_catalog` with
`freshness`, `fetched_at`, `outcome`, and a bounded error category. A provider
listing failure and a public metadata failure remain separate results; neither
erases the last good public snapshot or changes the selected model.

The desktop and shared browser model picker offer **Refresh models**. Opening
or focusing the picker checks stale lists; a visible open picker checks the
Engine's catalog revision every 30 seconds and rereads model rows when it changes.
This picks up background completion without repeatedly loading the full catalog. A failed
read keeps the previous rows for that exact route and shows retry feedback.
Catalog data is discarded when its workspace, account, or Engine owner changes.
An open terminal picker also gains new rows by itself; its highlight stays on
the same model.

New models on an already supported route can appear without a binary update.
A fresh provider/account roster still owns which IDs that route exposes; public
metadata cannot grant access or invent a new provider protocol.

### Built-in public catalog

`crates/engine/src/models_dev_live/builtin_catalog.json.xz` is a compressed
copy of `https://codewhale.net/api/models/catalog.json`, compiled into the
engine with `builtin_catalog.meta.json` (source URL, ETag, `fetched_at`
download time, `updated_at` website refresh time, compressed/uncompressed sizes
and SHA-256). It gives a complete public model list on a first offline boot
without waiting for the network. The compact offline seed remains the layer-0
fallback, and provider rosters, account facts and overrides keep their
authority.

Before a release build, refresh it:

```bash
python3 scripts/refresh-public-catalog.py
# validate and print without writing
python3 scripts/refresh-public-catalog.py --dry-run
# offline/deterministic fixture run (no network)
python3 scripts/refresh-public-catalog.py --input catalog.json --dry-run \
  --etag '"fixture"' --fetched-at 2026-12-27T20:00:00Z \
  --updated-at 2026-12-27T17:45:40Z
```

The script refuses incomplete lists with the same minimums as
`check_public_catalog` in `models_dev_live.rs`: at least 200 providers with
usable text offerings, 5,000 text offerings and 400 base models, counting only
rows whose key matches their `id`. It writes the xz asset (preset 9, CRC64) and
sorted metadata atomically and prints the ETag, dates, counts and sizes. The
build reads only the committed asset and never uses the network.

At startup (`maybe_load_persisted_cache`), a valid saved list at least as new as
the built-in copy wins. A missing, corrupt or older saved list falls back to the
built-in copy for the default public sources. Background checks still replace
it with a newer downloaded list and write that source's cache as before.

### Env knobs (tests / dogfood / offline)

| Variable | Effect |
|---|---|
| `CODEWHALE_MODELS_DEV_URL` | Base URL or full `*.json` catalog URL to use instead of both default addresses |
| `CODEWHALE_MODELS_DEV_PATH` | Load catalog from a local file; skip network |
| `CODEWHALE_DISABLE_MODELS_DEV_FETCH` | Truthy → never hit the network for either list (`1` / `true` / `yes` / `on`) |

Setting `[catalog] auto_refresh = false` or `DO_NOT_TRACK=1` suppresses automatic
network checks for model lists and the provider registry. You can still run
`/model refresh`. In CI, automatic checks and provider downloads are disabled.

Defaults:

- Addresses, in order: `https://codewhale.net/api/models/catalog.json`, then
  `https://models.dev/catalog.json`
- A list older than `24 * 60 * 60` seconds (`DEFAULT_MODELS_DEV_TTL_SECS`) is
  reported as stale and stays usable
- The built-in public catalog is reported with `bundled` freshness/provenance
  and its actual fetch date, never as `live`
- Files under the Codewhale `catalog` state dir: `codewhale-models.json`,
  `models-dev-catalog.json` and `models-list-check`

Freshness values exposed for UI / status chips: `bundled` | `live` | `stale` |
`failed`.

---

## What does **not** auto-update (repo / release)

These stay hand-maintained or release-lane work. The scheduled PR below refreshes the generated seed and adds new models, nothing else:

| Surface | Why it drifts |
|---|---|
| `models_dev.bundled.json` | Offline seed, generated from a reviewed spec and a pinned lock (see below); refreshed by the scheduled PR or a maintainer slice, never at runtime |
| `builtin_catalog.json.xz` | Compressed built-in public catalog compiled into the engine; refreshed only by `scripts/refresh-public-catalog.py` before a release build, never at runtime |
| `provider_descriptors.json` default model IDs | Product choice, not pure catalog dump; constant projections are generated |
| `catalog_corrections.json` `reviewed` | Intrinsic/selector/transport compatibility facts with exact source receipts; the only reviewed-facts table, read alongside the seed |
| Rust pricing policy | Vendor billing windows, independent USD/CNY rates, withheld/tiered behavior; pure reference observations live in the reviewed supplement |
| New `ProviderKind` / wire dialect | Needs code, not only JSON |

Runtime live refresh **does not** rewrite those files. Users on a recent
install with network still see new Models.dev rows; offline installs and CI
hermetic runs use the dated built-in public catalog, and the compact seed
remains the final fallback.

### The failure this guards: a default that silently stops existing

An account roster can rotate out from under a hand-written default. Observed
2026-10-23: the ChatGPT plan roster served exactly seven ids
(`gpt-6.1-sol`, `gpt-6-astra`, `gpt-6-sol`, `gpt-6-luna`, `gpt-5.6-sol`,
`gpt-5.6-terra`, `gpt-5.6-luna`) and no bare `gpt-5.6`, which is what the
`openai-codex` descriptor defaulted to. A fresh roster redirects the default
(`CodexModelRoster::preferred_model_id`), so a live account avoided it; a stale,
expired or missing roster fell through to `gpt-5.6` and the request failed.

Defaults are the dangerous half of staleness because a stale *price* misreports
and a stale *default* breaks the request. Two mechanisms now carry the duty:

- **Hermetic drift guard.** `seed lock` and `seed render` compare every
  descriptor `default_model` against the seed default and refuse to write when
  they disagree (`--descriptors` to point at another asset). A deliberate,
  explained disagreement goes in `SEED_DEFAULT_EXCEPTIONS` in
  `scripts/catalog/catalog_models_dev.py`; an unexplained one fails the run.
- **Review-time freshness report.** `seed lock --dry-run` prints which
  providers have newer upstream ids than the seed default, plus rows in the
  lock the spec no longer references. Nothing offline can know a model
  shipped, so this report is the review step, not a gate.

- **Release-time default audit.** `defaults audit` re-reads a models.dev
  payload (the fetched snapshot, or `--snapshot PATH`) and lists each provider
  whose default a newer stable row of its own namespace has overtaken. An
  unrecorded one fails the run; a deliberate hold is recorded with its reason
  in `DEFAULT_AUDIT_REASONS`, and a curated or marketplace route is advisory.

Honest limit: the hermetic guard catches descriptor↔seed disagreement, and
`seed age` catches a pin nobody re-locked: it fails once `source.fetched_at`
is older than the limit CI enforces (30 days). Neither can tell that a vendor
shipped a model on the day it happened, so the report above is still the step
that catches a brand-new release.

---

The current quote is frozen at dispatch with its exact provider identity, wire
ID, endpoint fingerprint, source and rates. Refreshing the catalog does not
reprice old turns. Live rows carry fetch and expiry clocks separately from an
upstream update or a declared effective date. After 24 hours a live price is
stale; a bundled row is a dated estimate, never proof of account access.

The shared decimal calculator selects each request's context tier from its
entire input, including cache reads and writes. It prices seven published
classes and subtracts separately charged reasoning/audio subsets from the
ordinary classes. Missing rates or a required usage breakdown stay unpriced.
The result is an exact decimal string; display rounding does not change it.
CNY prices remain separate from USD. These are estimates, not reconciled bills.

Two default wire IDs missing from the 2026-10-12 upstream snapshot remain as
explicitly dated curated compatibility rows in the seed spec, with their prior
snapshot receipts. They do not establish present account availability or a
renamed wire ID. Other removed non-default rows are no longer seeded.

## The codewhale.net model list

The website has a separate refresh job for `/api/models/catalog.json`.
When deployed, it checks Models.dev every four hours. The website checks
`web/data/early-models.json` on the main branch every 15 minutes so a
verified launch can appear sooner. Older clients that only check Models.dev
need an Engine update to use the website list.

The website's Models page searches names, provider IDs and exact model IDs
from this same snapshot. Expand a result to compare the context and maximum
output on each provider. The directory includes text chat models from known
providers and compatible provider templates. The download includes broader
catalog metadata. Neither list proves access on a particular account.
The page labels the time of the last successful upstream check, flags delays
after five hours and falls back to the published release when no directory
is available. Release counts stay tied to the release.

### Add a launch early

From `web/`, use the exact provider and case-sensitive model ID. For example,
to prepare a local change for DeepInfra, compare the proposed fields with
[the provider's listing](https://deepinfra.com/inclusionAI/Ling-3.3-flash).

```sh
npm run early-model -- add deepinfra/inclusionAI/Ling-3.3-flash \
  --like inclusionAI/Ling-3.2-flash --name "Ant Ling 3.3 Flash" \
  --released 2026-12-25 --context 262144 \
  --source https://deepinfra.com/inclusionAI/Ling-3.3-flash
npm run early-model -- check deepinfra/inclusionAI/Ling-3.3-flash
```

Review the proposed row before landing it. The example copies a related
model's capabilities and limits. Remove any unconfirmed fields, especially
the output limit. Prices are omitted unless requested explicitly. Add an
entry for each provider that lists the model. If Models.dev already has the
ID, the command requests an immediate refresh. Once upstream has listed an
exact provider and ID, its details take precedence and the early row stays
retired even if upstream later withdraws it.

Use `npm run early-model -- remove <provider>/<model>` to withdraw an early
entry, or `npm run early-model -- refresh-now` to request a check. Each command
edits only the local JSON file. After review and publication, allow time for
the next check and the five-minute caches. The `check` command compares the
public endpoint with the local entries and the upstream catalog.

### Storage and validation

The Worker writes the validated upstream copy, compressed public file,
derived search index and refresh state under the `model-list:` prefix in
`CURATED_KV`. The state is written last so interrupted writes are retried.
GET and HEAD support conditional requests with an ETag and return
`x-codewhale-models-updated` even on a 304. Before the first good snapshot
the endpoint returns 503. A failed upstream check retains the previous
timestamp even if an early entry changes.

The job refuses upstream files over 24 MiB, downloads below 200 providers,
5,000 offerings or 400 base models, and output above the client's 32 MiB
limit. A loss above 10% of any total, loss of a known provider, or loss of
more than 75% of a known provider's ten or more rows also stops replacement.
If an upstream removal is intentional, `npm run early-model -- accept-large-change`
shows the difference and prepares a one-use exception to those relative
limits for 24 hours. Review the losses before landing that change.

The unsigned file strips connection settings and defaults. A per-model
`provider.npm` value can only select formats already built into the client.
The signed [provider registry](CLOUD_FACTS.md#website-transport) is managed
separately. An early model cannot create a provider.

## Maintainer tooling (no LLM)

### Validate / dry-run fetch

```bash
# Fetch Models.dev + print counts (never writes disk)
python3 scripts/catalog/catalog_models_dev.py refresh

# Validate the committed offline seed still parses as Models.dev-shaped JSON
python3 scripts/catalog/catalog_models_dev.py snapshot --check \
  crates/config/assets/models_dev.bundled.json

# OpenRouter public /models listing (no API key), dry-run only
python3 scripts/catalog/catalog_models_dev.py refresh --provider openrouter \
  --sort newest --limit 100

# Drift report against the committed seed: field changes, defaults that a
# newer upstream id has overtaken, and lock rows no longer referenced
python3 scripts/catalog/catalog_models_dev.py seed lock --dry-run
```

Design constraints of the script (intentional):

- Public endpoints only — no `Authorization` headers, no API keys.
- Credential-shaped keys are scrubbed if present in remote JSON.
- `refresh` and `snapshot` never write (`--write` / `--write-cache` fail
  closed). The one write path is `seed lock`, which pins only the rows the
  spec references, projected onto allowlisted fields.

### Regenerating the offline seed (#6396)

`crates/config/assets/models_dev.bundled.json` is generated. Never edit it by
hand: CI runs `seed render --check` and fails on any difference.

| File | Holds | Edited by |
|---|---|---|
| `scripts/catalog/models_dev_seed.toml` | Which upstream rows to carry, their Codewhale provider id, wire id, default, canonical join, and the few curated rows upstream does not list | Hand, reviewed |
| `scripts/catalog/models_dev_seed.lock.json` | The referenced upstream rows, allowlisted, plus the source URL, fetch time and sha256 | `seed lock` only |
| `crates/config/assets/catalog_corrections.json` | Deliberate holds: withheld prices, clamped limits, reasoning controls | Hand, reviewed; applies online too |
| `crates/config/assets/catalog_corrections.json` `reviewed` | Source-preserved intrinsic facts, completion references, public labels/source-support dates, pure route facts and reference prices (per-provider model naming rules live in `provider_descriptors.json`; see [`MODELS_AND_PROVIDERS.md`](./MODELS_AND_PROVIDERS.md)) | Hand, reviewed; source receipts retained |
| `crates/config/assets/models_dev.bundled.json` | The rendered seed (no reviewed facts; those stay in `catalog_corrections.json`) | `seed render` only |

The spec selects and maps; it cannot state a value that disagrees with
upstream (unknown keys are refused). If an upstream value is wrong for a
Codewhale route, add a correction instead. Corrections apply to both the seed
and live rows; a hold made only by hand-editing the seed would vanish on the
first live refresh.

1. `python3 scripts/catalog/catalog_models_dev.py seed lock --dry-run` prints the
   review report: field changes per row, corrections that upstream now
   agrees with (delete them), upstream models not carried, a
   **default freshness** block (providers whose default is older than a
   newer upstream id) and a **lock rot** block (pinned rows the spec no
   longer references). It fails when a referenced row disappeared upstream,
   when a curated row now exists upstream (switch it to a derived row), or
   when a descriptor default disagrees with the seed default.
2. Edit the spec or the corrections as the report requires.
3. `python3 scripts/catalog/catalog_models_dev.py seed lock` writes the lock.
4. `python3 scripts/catalog/catalog_models_dev.py seed render` writes the seed.
5. Check that default wire IDs still match `DEFAULT_*_MODEL`, run the
   catalog checks, and land the verified slice on main with its report in the commit.
6. `python3 scripts/catalog/catalog_models_dev.py seed age --max-days 30` is what turns
   the above from a habit into a cadence: it fails, locally and in CI, when
   `source.fetched_at` in the lock is older than the limit. It is offline and
   reads only the lock, so it cannot excuse a stale pin either way — the fix is
   always another re-lock.

Optional: use a cheap model to summarize “new / removed / default-risk” in
the PR body — never as the author of the JSON. The scheduled job does steps 1
to 4 for you; review its PR the same way.

---

## The scheduled job

`.github/workflows/catalog-refresh.yml` runs daily at 05:17 UTC and on
`workflow_dispatch`. It is deterministic Python and shell; no model writes any
row. It never pushes to `main`.

```text
cron or dispatch
  -> fetch https://models.dev/catalog.json once (public, no keys)
  -> seed discover --write   new text models from the vendor allowlist
  -> seed lock, seed render  re-pin the referenced rows, regenerate the seed
  -> node web/scripts/derive-facts.mjs   regenerate web/lib/facts.generated.ts
  -> open a PR only if something material changed, or the pin on main is
     older than 7 days
  -> checks: seed render --check, seed age, the script unit tests, check-facts
  -> push branch `catalog-refresh` and open or update the one PR
```

The PR is created with a GitHub App installation token minted from
`vars.CODEWHALE_APP_ID` and `secrets.CODEWHALE_APP_PRIVATE_KEY`, the same
credentials `codewhale-review.yml` uses. The token is limited to contents and
pull-request write. The test suite does not run on the PR: dispatch `ci.yml` on
the `catalog-refresh` branch head, then fast-forward that commit to `main`. The workflow runs only from `schedule` and
`workflow_dispatch`, never `pull_request_target`, and does not run on forks.
If a check fails after the rows were generated, the PR is opened or switched to
a draft and the job log shows the failure; a later passing run marks it ready.
The checkout does not persist the token, and the push uses
`--force-with-lease`: commits a maintainer adds to the `catalog-refresh` branch
make the next run fail instead of being overwritten, so merge or close the PR
first. If `seed lock` itself refuses (a referenced row
vanished upstream, a descriptor default now disagrees with its model list) the
job fails and nothing is opened.

### `seed discover`

```bash
python3 scripts/catalog/catalog_models_dev.py seed discover            # report only
python3 scripts/catalog/catalog_models_dev.py seed discover --write    # add the rows
```

It lists models released inside a window (`[discover].since_days` in the seed
spec, 45 by default, or `--since YYYY-MM-DD`) that the public list does not
carry. The vendor allowlist is `DISCOVER_VENDORS` in the script: anthropic,
openai, google, deepseek, xai, moonshotai, zai, minimax, alibaba (Qwen ids only),
mistral (Mistral-family ids only), meta, xiaomi and stepfun. A row qualifies
when it has a `release_date`, a context limit, tool calling and text-only
output, is not deprecated, and is not a dated snapshot, a `-latest` alias or an
embedding, speech, image, realtime or similar id. Ids already in
`reviewed.public_models`, its aliases or `reviewed.intrinsic` are never
proposed again, and neither are ids in `[discover].skip`, which is how a
maintainer declines a model for good.

With `--write` it appends, for each new model, a `reviewed.intrinsic` entry
(context, output limit, reasoning, family, all from models.dev, source marked
`unreviewed`), a `reviewed.public_models` row whose `added_at` is the models.dev
`release_date`, and, when the vendor has a seed provider and the id is not yet
in it, the id to that provider's `models` list. A vendor without a seed provider
(Mistral, Qwen) gets the public row only.

### Known limits

- Merging the refresh PR publishes every row it carries, including `unreviewed`
  ones, on the public /models page; review them against the vendor docs first.
- Discovery only proposes models released in the last 45 days
  (`since_days`), so a model models.dev backfills with an old `release_date` is
  never proposed.

- The site does not deploy itself. Landing the PR on `main` updates what the
  6-hourly facts-drift Worker cron reads (it needs a `GITHUB_TOKEN` in
  production), and a deploy stays a manual `web.yml` dispatch.
- The workflow needs the GitHub App (`CODEWHALE_APP_ID`, `CODEWHALE_APP_PRIVATE_KEY`)
  to be installed with contents and pull-request write on this repository.
  Without it the first step fails and nothing is proposed.
- Discovery filters by id and models.dev metadata only. It cannot tell a model
  the vendor has not opened to API users, and an upstream wrong date or limit
  becomes our row until someone fixes it. Review each proposed row against the
  vendor's docs; per-model facts a human knows (aliases for `/model`
  selection, reference prices, a Rust pricing decision, a billing policy for a
  fast mode) are not generated.
- A newly listed model can overtake a provider default under the same-line
  rule. That is flagged by the existing descriptor/seed default check, which fails
  the dispatched `ci.yml` run, to be settled by a human.
- It only adds. A model that models.dev removes or deprecates stays listed
  until someone edits the spec and corrections by hand.
- The public list reflects the catalog on `main`, not the live picker on a
  user's machine.

### In scope for automation

- Deterministic catalog ingest from Models.dev
- Secret-free PR diffs
- Drift reports (new model ids, missing defaults, pricing presence)

### Out of scope for automation

- Claude Pro/Max / subscription OAuth “model discovery” (not a supported
  third-party path; Anthropic expects API keys for third-party tools)
- LLM-authored edits to `models.rs` / `provider.rs` without review
- Force-pushing `main` or silent asset rewrites on the default branch
- Treating Models.dev as the only truth for OAuth-scoped routes (Codex
  roster remains special-cased)

Nightly (`/.github/workflows/nightly.yml`) builds release artifacts only; it
does not refresh catalogs.

---

## Do we need a “model dedicated to updating models”?

**No for the core loop.**

| Job | Right tool |
|---|---|
| Keep known models/windows/prices from Models.dev fresh for users | Runtime live fetch (already shipped) |
| Keep offline seed + release assets current in git | Scheduled CI → PR (`catalog-refresh.yml`) |
| Decide whether to bump a product default model | Human (or agent *review* on the PR) |
| Wire a brand-new provider kind / dialect | Human PR + tests |

An LLM is optional **review** of a catalog PR. It is a poor **source of
truth** for catalog JSON.

---

## Auth note (Claude / Anthropic)

Anthropic model **catalog** refresh does not require Claude Pro/Max OAuth.
Models.dev is public. Codewhale’s Anthropic route remains **API-key-based**
for inference (`ANTHROPIC_API_KEY`). Do not couple catalog automation to
subscription OAuth or Claude Code identity headers.

---

## Quick operator checklist

- [ ] Running install: confirm network not blocked; optional
      `/model refresh` after a big vendor launch.
- [ ] Offline / CI hermetic: set `CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` or
      point `CODEWHALE_MODELS_DEV_PATH` at a fixture.
- [ ] Before a release build: `python3 scripts/refresh-public-catalog.py` to
      refresh the compiled-in public catalog asset and metadata, then commit
      both files.
- [ ] Before release: `seed lock --dry-run` to see how far the offline seed
      has drifted from Models.dev, including the default-freshness block —
      a stale default is a broken request, not just a stale price. Re-lock
      by PR if it matters. Skim `PROVIDERS.md` for known drift.
- [ ] After Models.dev adds a major family you ship by default: consider
      seed PR + default-model decision separately.
- [ ] Never paste API keys into catalog assets or the automation script env
      for Models.dev refresh.

---

## Issue / design anchors

- Live Models.dev layer: #4187
- Bundled seed demoted (not competing truth): #4188
- Catalog automation script (validate / dry-run): #4117
- Generated offline seed and runtime corrections: #6396
- Deeper metadata inventory and drift list: the `codewhale-ops` repo

### Retired unscoped metadata reader

The former models crate cache reader and its separate bundled asset, and the
TUI-only model registry, are retired. Existing installed legacy cache files are
preserved and are never imported as provider or public-label authority.
`config::catalog` owns the immutable compiled intrinsic projection; Engine's
existing provider lake and scoped catalog cache still own live/account/config
facts. Identical wire names at different endpoints do not create a canonical
join, a public label, or an unscoped price. The bundled freshness clock uses the
actual seed lock fetch timestamp and rechecks the current clock on each query.

Compatibility completion lists reference the provider descriptor defaults and
catalog groups rather than repeating their values. Kimi's generation default
remains distinct from direct/membership route limits. Unknown capabilities and
name-suffix budgets remain explicitly unverified. Website model dates describe
source support, with the prior proven dates retained in the same reviewed owner;
they do not assert a provider release date or current API availability.

## PR 7368 pinned seed recovery

The release recovery uses only the lock bytes in commit
`f252419bd33b8fb2bb6e1c0f00519082d61fee6a`, Git blob
`7ccbc152c4f080da9cb6541a1df06948fcecc274`, with the current seed spec and
corrections. The existing `seed render` derivation regenerates the bundled
asset; the PR's older corrections and generated web facts are not copied.
Neon's vendor review, source receipt, reference prices and provider listing
remain intact, as do all other routes.

The lock records `https://models.dev/catalog.json`, fetched at
`2026-11-20T05:19:54Z`, and upstream SHA-256
`d178146b38f5687ea10d945730a7b714c890ba85a09b45fed7a6e74c9ecea9a0`.
Relative to the carried 18 November lock, the only row changes are these
OpenRouter reference costs (USD per million tokens):

| Model | Input | Output | Cache read |
|---|---:|---:|---:|
| `deepseek/deepseek-v4-pro` | 0.9 (unchanged) | 1.5 (unchanged) | 0.25 → 0.2 |
| `z-ai/glm-5.2` | 0.007 → 0.62 | 6.8 → 2.42 | 0.006 → 0.14 |

Evidence limit: these values are substantiated by the exact pinned Git blob,
not by its later timestamp. That commit has no embedded signature. The full
upstream response bytes were not available for rehashing, so the recorded
upstream SHA-256 is retained provenance, not a newly verified payload digest.
Neither changed price row is independently substantiated here by a signed
catalog or provider-origin response. This local recovery makes no claim about
current endpoint/account billing and performs no inference or paid calls.
