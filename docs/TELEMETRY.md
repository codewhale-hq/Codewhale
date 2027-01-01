# Codewhale product telemetry

> 阅读简体中文版：[zh_hans/TELEMETRY.md](zh_hans/TELEMETRY.md)

**Usage analytics are on by default in the current source.** The first
interactive launch gives a localized, nonblocking disclosure naming **Codewhale**,
with a direct route to turn counting off. Notice version `6`
describes this policy; displaying it is not recorded as human acceptance.
Missing an older acceptance record does not turn a fresh installation off.
Existing explicit opt-outs remain off across upgrades, and unreadable privacy
state fails closed. Environment and CLI kill switches still take precedence.

Read the disclosure with `codewhale config telemetry`. Turn usage off in
`/settings` or run `codewhale config set telemetry false`. Turning it back on
in Settings or with `codewhale config set telemetry true` updates the existing
durable preference and privacy records for new sessions. The compatibility
command `codewhale config telemetry --accept-notice 6` remains available, but
is not required for a fresh installation. Collection never includes work content or credentials.

The PostHog sink is optional and inert until the ingest operator explicitly
configures a project token and approved regional host, and records staging
proof that the actual egress path does not forward the original client IP.
Only validated schema-3 / notice-5 and legacy schema-2 / consent-4 batches are
eligible for that optional sink; schemas 1, 4, 5, 6 and 7 remain first-party only.
Source readiness does not establish a deployment, an activated processor,
an egress receipt, or a retention setting.

Codewhale does not collect conversations, code, prompts, files, file/repo/branch
names, model content, or credentials. It sends no per-turn or per-tool timeline.
It does send the closed, aggregate schema below: version and platform classes,
session duration/outcome, feature/error counters, and a random install id that
rotates every 90 days.

**There is now a real endpoint.** An enabled session sends its batches to the
first-party ingest service at `https://telemetry.codewhale.net/v1/telemetry`,
which is the shipped default for `telemetry_endpoint`. What that service is,
what it stores, and what it structurally cannot store is spelled out in "What
the endpoint does" below.

**To send nothing anywhere, turn telemetry off** (see "Turning it off"). To stay
enabled but contact nobody, set `telemetry_endpoint = ""`: batches are then
appended to `$CODEWHALE_HOME/telemetry/dryrun.jsonl` on your own machine.
Schema 7 uses the fixed example UUID `00000000-0000-4000-8000-000000000000`
in both local files. The per-request UUID is never saved. No HTTP client is
constructed. That file is how you audit this document against reality.

This document is the schema. It is not a summary of the schema: a test in
`crates/telemetry` parses the field names out of this file and asserts set
equality against the structs the serializer actually uses, so a field that is
here and not in the code — or in the code and not here — fails the build.

Local saved sessions and `codewhale metrics` remain available with telemetry
disabled and require no account or hosted reporting service. Disabling telemetry
does not disable local usage receipts.

## Turning it off

There are two off switches and they do different things. Both stop collection
completely; only one of them erases anything.

```sh
codewhale config set telemetry false     # opt out: stops collection and erases state
CODEWHALE_TELEMETRY=0 codewhale          # kill switch: stops collection, erases nothing
DO_NOT_TRACK=1 codewhale                 # the same kill switch, by the common convention
codewhale --telemetry false              # the same kill switch, for one command
```

**`telemetry = false` in the config file is the opt-out.** It is a floor:
`--telemetry true` and `CODEWHALE_TELEMETRY=1` both lose to it, because a
setting you can undo by accident from a wrapper script is not a setting. It
deletes the random install id, deletes every spool, truncates every dry-run
record, deletes the local ledger and the record of sent bodies, and writes a
tombstone. Appends, identity/state writes, and delivery all
share the wipe's ordering lock, so once opt-out returns no pre-opt-out write or
POST remains in flight. If any part of that wipe fails, the tombstone is still
there and no spool can be sent — a failed wipe fails closed. Every later
run re-asserts the same tombstone for as long as the setting stands, so it
survives. Turning telemetry back on in `/settings` records that explicit preference
in both existing privacy registers; a fresh launch can then clear the tombstone. Nothing buffered before that point is
ever sent.

**The environment variable and the flag are kill switches, not opt-outs.**
Telemetry is off for the run, nothing is written, nothing is sent — and
nothing on disk is touched or deleted. That is deliberate: a harness or agent
that sets `CODEWHALE_TELEMETRY=0` for one command must not silently discard the
install id and the dry-run records of the person who owns the machine. If you
want the erasing kind, use the config file.

**`telemetry = false` in a managed configuration file, or in the profile
Codewhale starts with, is a kill switch too.** It covers every run started
under that file or profile, `--telemetry true` and `CODEWHALE_TELEMETRY=1` lose
to it, and it erases nothing. `telemetry = true` there does not undo your own
opt-out. Switching with `/profile` does not stop a session that is already
counting. If a managed file applies and cannot be read, telemetry is off. The
managed file named by the environment, the default path or the top level of
your config is read again before each send.

`CODEWHALE_TELEMETRY` (and its `DEEPSEEK_TELEMETRY` alias) accepts
`0`, `1`, `true`, `false`, `yes`, `no`, `on`, `off`, `enabled`, `disabled`.
A value this list cannot read also resolves to off — a typo in a kill switch
must never resolve to "on".

The first-run notice is not shown when telemetry is already persistently off or
a run-scoped kill switch is active. The notice never rewrites a
`telemetry = false` you put there yourself.

A repo-local `.codewhale/config.toml` can set none of `telemetry`,
`telemetry_endpoint` and `telemetry_cohort`, and a workspace `.env` can set
none of them or their environment variables. Someone else's repository cannot
turn your telemetry on, aim it at a host of their choosing, or relabel your
usage.

One more key in your own config file changes how usage is labelled:
`telemetry_cohort = "internal"` (or `CODEWHALE_TELEMETRY_COHORT=internal` in
the environment) marks a machine as staff. Its local aggregates are reported
under the `internal` run class so they are never counted as customer usage. No
other value is recognised.

## Where it lives, and how much of your disk it uses

Everything is under `$CODEWHALE_HOME/telemetry/` (`0700`), every file `0600`:

| file | role |
|---|---|
| `spool/<nonce>.jsonl` | one running process's pending events: a header line (schema, notice and app version, release sha, surface, whether a terminal), then one JSON object per line |
| `spool/<nonce>.lock` | held by that process while it runs; a spool whose lock is free belongs to a process that has ended |
| `buffer.jsonl.lock` | the sibling ordering lock shared by writes, delivery, arming, and wipe |
| `buffer.jsonl` | left over from older versions; only ever emptied, never written or sent |
| `dryrun.jsonl` | where batches go when the endpoint is configured empty |
| `state.json` | the last app version seen and the last flush attempt |
| `install_id.json` | the random install id and when it was minted |
| `ledger.json` | not created yet, because local aggregates are not started. The local ledger: the day it was created; for each kind of activity, the first and last UTC day it was reported; the last day each feature was used; first-use milestones already reported; the facts still waiting to be sent; and reporting health counts. It holds days, closed categories and counts, and no identifier |
| `sent.jsonl` | the last 20 sent or dry-run bodies with their times and schema 7 request UUIDs replaced |
| `disabled` | the tombstone; present means nothing is appended or sent |

The nonce is random, names a file on your disk and is never sent. Each spool and
`dryrun.jsonl` is a ring capped at 512 records (the header counts as one) or
256 KiB, whichever comes first, with the oldest events dropped. The documented
footprint ceiling is therefore **256 KiB for each running process, 256 KiB for
`dryrun.jsonl`, and at most four leftover spools of ended processes kept after
each TUI, `exec` or `serve` start**, plus a few hundred bytes of metadata.
`ledger.json` keeps at most 256 waiting facts and `sent.jsonl` at most 20
bodies; each is capped at 256 KiB.

Short CLI commands such as `config` and `auth` never create, read or change
`ledger.json`. Once local aggregates are started, it is created by the first TUI, `exec`, `serve` or MCP server
start with telemetry on, and neither file is created or touched while a kill
switch is in force.

To see what is waiting and what was delivered, run:

```sh
codewhale config telemetry --show-pending   # facts waiting in the ledger, and session reports not sent yet
codewhale config telemetry --show-sent      # recent bodies the collector accepted, with schema 7 request UUIDs replaced
```

Both only read. They say whether reporting is on and why, start no telemetry
session, and create no file. `--show-pending` lists the events in every spool,
including those of sessions still running and of short commands, which leave
their report for the next TUI, `exec` or `serve` start. Sums a running session
keeps in memory are added when that session ends, so they appear under
`--show-sent` afterwards.

The install id is a random v4 UUID. It is never derived from your hostname,
MAC address, `machine-id`, home directory, username, or executable path — a
derived id is a device fingerprint that survives reinstall and re-identifies
you across your own opt-out. It is regenerated whenever
`$CODEWHALE_HOME/telemetry/` is cleared, which opting out does automatically,
and in any case every 90 days.

There is no factory-reset command in Codewhale, so this document does not
claim one.

## When anything is sent, and where

Nothing is collected or sent when a persistent opt-out or run-scoped kill
switch is in force, or when privacy state is unreadable. TUI and `exec` sessions have one network flush point at a normal end: an attempt
during shutdown, bounded at three seconds. That flush sends only the process's
own spool, under that process's own surface and version, and deletes it before
the request is made. Short CLI commands such as `config`, `doctor`, and `auth`
do not wait for that network request. They record `session_end`, seal the event
to their own spool with a much shorter bound, and return; the next TUI, `exec`
or `serve` start sends what they left (below). An explicitly empty endpoint
finalizes its local dry-run batch immediately.

A session that is ended early makes one more bounded attempt, so its usage is
not lost with it. When a terminating signal (interrupt, terminate, hang-up, or
console close) reaches a TUI, `exec` or `serve` session, and when `exec` ends
because the program reading its output has closed the pipe, the session records
`session_end` with exit class `signal`, then makes one send attempt bounded at
one and a half seconds, alongside the process's own shutdown work. A second
signal ends the process at once without waiting. This is the same single `POST`
of the same fields, never retried. Short CLI commands stay local-only on this
path too.

A session that ends without any report (killed outright, a power loss, a crash
before the handler runs) leaves its spool behind. When a later TUI, `exec` or
`serve` session starts, it sends the leftovers once: at most four, newest first,
one `POST` per leftover session, each carrying that session's own surface and
app version and this installation's current install id and send time. Each
leftover is deleted before its request is made and is never retried. A leftover
older than seven days, one beyond the newest four, one written by a build with a
different schema or notice version, and any line that fails the schema bounds is
deleted without being sent. Consent and the opt-out tombstone are checked
before anything is read and again before each request, and the request runs on
its own thread so it never delays your session. Opting out deletes every spool.
Opting back in starts without any spool from before.

There is no mid-session flush, per-turn flush, or per-tool-call
flush. Every network flush re-resolves your setting from disk
immediately beforehand, so `codewhale config set telemetry false` written from
another terminal stops the flush of a session that is already running, including
one that is being terminated.

A flush is **one `POST`** to the resolved endpoint — by default
`https://telemetry.codewhale.net/v1/telemetry`. The request carries a
`content-type: application/json` header, a
`user-agent: codewhale-telemetry/<app_version>`, and the batch body. That is
all: no cookies (the HTTP client is built without a cookie jar to disable), no
redirects (refused outright), no `Authorization` header, no custom headers, and
no query string. The response body is discarded unread; only the status class is
looked at.

`https://` is required for remote endpoints. For a local recorder, use a literal
loopback address such as `http://127.0.0.1:8080/` or `http://[::1]:8080/`.
Hostnames such as `localhost`, credentials in the URL, query strings and
fragments are rejected. There is no fallback to another endpoint.

The default and custom routes both bypass proxies. The client checks all DNS
answers and connects only to the validated addresses. A private, loopback,
link-local or metadata address in any answer blocks delivery. If a user or
managed `[network]` policy is present, each applicable policy must allow the
host. Deny rules take precedence. Telemetry cannot prompt for network access,
so a prompt decision also stops the send.

Local aggregates are not started yet, so the request in this paragraph is not
sent today. Once they are, a TUI, `exec`, `serve` or MCP server session may make **one more `POST`** at each
of the flush points above (a normal end, an early end, and a start that finds
facts an earlier session left) for its local aggregates. It follows the session's own
request inside the same time bound, uses the same client, endpoint, headers and
checks, and re-resolves your setting and the tombstone again immediately before
it is sent. Its `install_id` is a random value made for that one request; it is
never stored and is never the install id in `install_id.json`, which this
request does not read. With `telemetry_endpoint = ""` it is appended to
`dryrun.jsonl` like every other batch. Short CLI commands never send it.

Any failure — DNS, connect, TLS, timeout, non-2xx — drops the batch, with one
bounded exception. There is no backoff and no retry within a session, and a
session's events and sums are sent once and never re-queued. The exception is
the day facts in `ledger.json` (a day's activity, a feature's first use that
day, a first-use milestone, an answer to a feedback question): they are removed
from the ledger only when a request carrying them is accepted, so a later flush
point sends them again. A fact still undelivered after seven days is dropped and
counted. While a request is in flight its facts are marked, so two sessions
cannot send the same fact; a mark left by a session that died is ignored after
60 seconds. A permanently offline machine attempts at most once per flush point,
and its ledger never holds more than 256 waiting facts.

Once local aggregates are started, a server that is restart-looping stays quiet. When a `serve` or MCP server
process exits with an error within 60 seconds of starting, the ledger notes it.
Once three such exits fall inside one hour, a further one reports nothing: its
own spool is deleted unsent, no request is made, and the run is only counted
locally (`restart_loop_suppressed`). The first three failures are reported as
usual, so the failure itself stays visible, and an hour without a short failure
ends the suppression.

---

## Event schema

`SCHEMA_VERSION = 4`. `notice_version = 6` identifies the disclosed default-on
policy; it does not assert human consent or that a notice was seen. Schema 4
adds the `model_usage` and `tool_usage` events and the `ci` session source.
Schema-3 batches with `notice_version = 5` are still accepted without them, which
is what the web and desktop control-plane relay sends. The closed
v2 contract still accepts only `consent_version = 4`, retaining its original
explicit opt-in meaning. Fields cannot be mixed between versions. Schemas 4, 5, 6
and the unchanged v1 contract remain first-party only; v1 also refuses new
fields, surfaces, and `product_usage` events.

 Every field is an integer, a boolean, or a **closed enum string**, except exactly four bounded strings: `app_version`, `git_sha`, `panic_site`, and `model_usage.model`, which is closed against the bundled model catalog. Each of the four has a written rule and a check on the drain path. **There is no free-form string type in this schema, and no open-keyed map.** That is the property that makes red line 3 enforceable rather than aspirational.

### Batch envelope — sent on every POST

```jsonc
{
  "schema_version": 4,
  "notice_version": 6,
  "sent_at":     "2026-08-03T18:04:11Z",   // RFC3339 UTC, second precision
  "install_id":  "3f2a…",                  // uuid v4, rotates every 90 days
  "app_version": "0.9.12",
  "git_sha":     null,                     // non-null only for SHA-stamped builds
  "surface":     "tui",
  "os":          "macos",
  "arch":        "aarch64",
  "libc":        "none",
  "tty":         true,
  "events":      [ … ]
}
```

| Field | Type | Source anchor | Rule |
|---|---|---|---|
| `schema_version` | `u32` | const in `crates/telemetry/src/event.rs` | Bumped on any field add/remove/retype. Never reused. Pinned by a golden snapshot test. |
| `notice_version` | `u32` | policy constant in `crates/telemetry/src/event.rs` | Exactly `6` for schema 4; identifies the disclosed opt-out policy, not a human acceptance record. |
| `sent_at` | RFC3339 | `chrono::Utc::now()` | Second precision. Per-**batch** only — events carry no timestamps at all. |
| `install_id` | uuid v4 | `crates/telemetry/src/envelope.rs` | Random, never derived, rotated every 90 days. See "Where it lives" above. |
| `app_version` | string | `env!("CARGO_PKG_VERSION")`, or the nightly version such as `0.10.7-nightly.20270101` in a nightly build, as at `APP_VERSION` in `crates/telemetry/src/lib.rs` | Must match `^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$`. |
| `git_sha` | string \| null | `option_env!("CODEWHALE_RELEASE_BUILD_SHA")` — a **new** rustc-env | First 12 hex chars. Emitted **only** when `codewhale_build_support::release_build_sha` saw a valid full SHA in `CODEWHALE_BUILD_SHA`, the legacy `DEEPSEEK_BUILD_SHA`, or `GITHUB_SHA`, in that precedence order. `null` for every unstamped build, with no runtime lookup of any kind. **Never** `CODEWHALE_BUILD_COMMIT` — that falls back to `git_commit` and is the builder's private HEAD. **Never** `Thread.git_sha` (`crates/state/src/lib.rs:93`) — that is the user's workspace commit and a red line, one identifier away by name. |
| `surface` | enum | explicitly set by the emitting client | `tui \| exec \| cli \| app-server \| mcp-server \| serve \| website \| web-app \| desktop \| control-plane \| vscode-extension`. Runtime metrics keep their existing collector. Browser product counts use the same closed envelope. A declared surface is not proof its client is deployed. `vscode-extension` is an extension client of this schema, deliberately generic the way `web-app` and `desktop` are: the editor's own name and version are **not** collected. Widening this whitelist changes no field, so the schema version is unchanged. |
| `os` | enum | `std::env::consts::OS`, as at `crates/cli/src/update.rs:41` | Whitelist: `linux \| macos \| windows \| freebsd \| android \| other`. |
| `arch` | enum | `std::env::consts::ARCH` | `x86_64 \| aarch64 \| other`. |
| `libc` | enum | `cfg!(target_env)` — **compile time** | `gnu \| musl \| none`. Runtime detection reads distro vendor strings; compile-time is free and leaks nothing. |
| `tty` | bool | `std::io::IsTerminal`, as at `crates/telemetry/src/envelope.rs:196` | `stdin().is_terminal() && stdout().is_terminal()`. |
| `events` | array | the process's spool | Every element is one of the six events below and nothing else. Capped at 200 events or 64 KiB per batch; events beyond either cap are dropped with the spool, never carried to a later flush. |

**`os_major` is not collected.** Reading it costs unsafe FFI on two platforms plus a file parser on a third, in the one crate whose entire value is being small enough to audit — and `os`, `arch`, and `libc` are free and answer the platform question. It may be reconsidered if the stored data ever shows that the OS-version cut is what triage is missing; a hunch is not that evidence.

### Which surfaces emit

Every runtime surface uses the same `decide` and flush recheck: readable privacy
state, resolvable home, valid endpoint, and no persistent opt-out or run kill
switch. Missing preferences default on. The interactive TUI shows the disclosure;
headless commands never synthesize consent. Existing runtime events and counters
are unchanged; adding PostHog does not add a second runtime collector.

### An embedder declares the server it started

A client that starts `codewhale serve` may name itself, so its sessions are not
counted as anonymous `serve` traffic from nobody in particular. It sets
`CODEWHALE_TELEMETRY_SURFACE` to a value in the `surface` whitelist before
spawning the server; the extension client uses `vscode-extension`.

Three properties of that read are deliberate:

- **`serve` only.** The variable is inherited by descendant processes, and an
  agent's shell command runs `codewhale` descendants carrying this environment.
  Only the branch that *is* the embedder's own server consults it, so a nested
  `codewhale exec` cannot report itself as the embedder.
- **`tui` is refused**, and `serve --mcp` still reports `mcp-server`: nothing
  starts the interactive terminal UI on a user's behalf, and a server is not an
  MCP server because an embedder said so.
- **An unrecognised name is dropped, not repaired.** A value outside the
  whitelist falls back to `serve` rather than failing startup or being guessed
  at; the field is a label, and the default is the honest one.

This changes how an embedder's sessions are *labelled*. It does not change
whether anything may be collected: the server resolves that itself, from the
same durable config, the same setup state, and the same `CODEWHALE_TELEMETRY`
run-scoped kill switch. An embedder cannot enable collection where the user has
turned it off, and a durable opt-out in one client is a durable opt-out for every
client on the machine, because they share one home and one install identity.

The extension client is the worked example: it holds a single on/off setting and
passes `CODEWHALE_TELEMETRY=0` when the user turns reporting off. It contains no
payload builder, no buffer, and no transport of its own — so its sessions share
the home's `install_id` rather than minting a second one, and one installation is
one install in every count derived from that id.

Because that switch is run-scoped rather than a durable opt-out, turning it off
stops the engine this extension starts and leaves the shared buffer and identity
alone: those belong to every surface on the machine, not to one window, and
clearing them would silently change what the user's terminal sessions do. A user
who wants reporting stopped and cleared everywhere does that once, with
`codewhale config set telemetry false`.

Website and application clients use `product_usage`, with notice version `5`,
a random browser-local v4 ID rotated after 90 days, `os = other`, `arch = other`,
`libc = none`, `tty = false`, and `git_sha = null`. They do not inspect the browser
fingerprint. Their configured same-origin proxy forwards only this bounded JSON
to the first-party ingest, with no incoming cookies, headers, URLs, or identities.
The browser endpoint is inert if unconfigured. Browser opt-out clears pending
counts and local identity; actions taken while disabled are never backfilled.
Product usage settings belong in the app and runtime; marketing privacy details
and any website opt-out belong on the privacy page.

### Event: `install_or_upgrade`

Emitted once when `state.json`'s `last_version` differs from `app_version`.

```jsonc
{ "event": "install_or_upgrade", "kind": "upgrade", "previous_version": "0.9.3" }
```

| Field | Type | Source | Rule |
|---|---|---|---|
| `kind` | enum | derived | `install` (no prior record) \| `upgrade` \| `downgrade`. Nightlies of one version are ordered by date, before that version's release. |
| `previous_version` | string \| null | `$CODEWHALE_HOME/telemetry/state.json` **only** | Same regex as `app_version`. Never derived from session history or config mtimes — those files have a different privacy contract. |

### Event: `session_start`

```jsonc
{ "event": "session_start", "source": "interactive" }
```

`source` is `SessionSource` (`crates/state/src/lib.rs:34-41`) stringified by `session_source_to_str` (`:1909-1917`): `interactive | resume | fork | api | unknown | ci`.
`ci` replaces the others whenever `CI` or `GITHUB_ACTIONS` is set to a true
value, including the Codewhale GitHub Action, so automated runs are never
counted as people. Only that boolean environment fact is read.

### Event: `session_end`

The workhorse. Everything a session accumulated ships here, once.

```jsonc
{
  "event": "session_end",
  "duration_bucket": "1m_10m",
  "exit_class": "clean",
  "cold_start_bucket": "250_1000",
  "providers": ["deepseek", "custom"],
  "counters": { "turns": 14, "tool_calls": 61, "fleet_dispatch": 0, "workflow_run": 0,
                "subagent_spawn": 2, "mcp_server_connected": 0, "memory_search": 0,
                "approval_modal_shown": 0, "approval_auto_allowed": 0,
                "command_palette_open": 3 },
  "errors":   { "auth_preflight_failed": 0, "provider_http_4xx": 0, "provider_http_5xx": 1,
                "tool_denied_by_policy": 0, "tool_timeout": 0, "network_error": 0 },
  "turn_wall": { "lt_5s": 9, "5_30s": 4, "30_120s": 1, "gte_120s": 0 }
}
```

**`counters` and `errors` are `#[derive(Serialize)]` structs of named `u32` fields, not maps.** Every field is serialized including zeros. The key set is closed by the compiler: adding a counter requires editing `crates/telemetry/src/event.rs`, which is where the doc-match test lives.

**`duration_bucket`** — `chrono` delta from `app.session_started_at` (`crates/tui/src/tui/app.rs:1889`). Half-open, seconds: `lt_1m` (`d < 60`), `1m_10m` (`60 ≤ d < 600`), `10m_60m` (`600 ≤ d < 3600`), `gt_60m` (`d ≥ 3600`).

**`exit_class`** — `clean | signal | panic | error`. **Derived from an explicit `AtomicU8`, never from an exit code.** A turn exits `0` or `1` whatever its termination reason, so the code cannot carry the class. The atomic is set by the panic hook (`crates/tui/src/lib.rs:1582`), by the signal task when the first signal arrives, by `exec` when its output pipe closes, and on the clean path from `RunTerminationReason::is_success()` (`crates/engine/src/core/runtime_contract/termination.rs:34-36`) — `error` otherwise.

**`cold_start_bucket`** — from `startup_trace::elapsed_ms()`, which reads `PROCESS_START` directly and is independent of the startup summary's buffer clear (`crates/runtime/src/startup_trace.rs:39-45`). Boundaries: `lt_250`, `250_1000`, `1000_3000`, `gte_3000`. Absent on non-TUI surfaces.

**`providers`** — recorded at each inference attempt on every wire, so a provider whose requests all failed is still listed. Sorted, deduplicated array of `ProviderKind::as_str()` (`crates/config/src/provider_kind.rs:295`, a `&'static str` from a closed enum; `Custom` yields the literal `"custom"`). **The API takes `ProviderKind` by value, never `&str`.** Do not call `ProviderKind::parse` or `parse_config_identity` (`:300`, `:330`) — those are for config-table resolution. **Do not read** `provider_identity_for_persistence()` (`crates/tui/src/tui/app.rs:5049`), `provider_id_for_persistence()` (`:5058`), `ExecStreamMeta.provider_id` (`crates/app-server/src/exec_agent.rs`), or `PlannedTurnRoute.effective_provider_label` (`crates/engine/src/turn_route_plan.rs:189-193`) — all four return the customer's own `[providers.<name>]` table key when the route is Custom. This is the single most likely leak in the feature: it is one field away from the natural seam and `/status` already prints it (`crates/tui/src/commands/groups/config/status.rs:24-28`). **Custom, private, and local model ids are never sent** — `crates/runtime/src/safe_label.rs:11-15` documents that a custom model id can be a path, a URL, or a deployment id that is itself a credential; only lowercased model ids matching the bundled public catalog are emitted in `model_usage` below (everything else maps to `"other"`).

**`counters`** — closed field set. Every bump happens at the **call site**, never inside a conditionally-entered handler:

| field | source anchor |
|---|---|
| `turns` | `record_model_turn_telemetry` in `crates/engine/src/core/engine.rs`, called once per turn the engine runs, before the zero-usage early return, so a turn that reported no tokens still counts. The engine counts on every surface (terminal UI, `exec`, `serve`, desktop), so an `exec` or `serve` session reports the turns it ran. It counts turns of the session's own engine only: a sub-agent's or an RLM call's child engine adds no session turn, though its model usage rows still count. The terminal UI no longer counts a turn itself. Autonomous continuation turns and review turns are turns the engine runs and count. Compared with the earlier terminal-UI count, shell-command turns (`!` commands), rejected submissions, history purges and turns that failed before the model was called no longer count. The call site never lives inside a conditionally entered handler such as the turn-end hook. |
| `tool_calls` | `execute_tool_with_lock` in `crates/engine/src/core/engine/tool_execution.rs` — surface-agnostic, fires for exec and CLI too |
| `fleet_dispatch` | `create_queued_run_with_descriptor` in `crates/engine/src/fleet/manager.rs` — the single funnel that `create_run` and `create_queued_run` both land in; counting at either caller would double-count a plain `fleet run`. |
| `workflow_run` | counted in `start_workflow` when execution starts. Status checks, list requests and rejected actions do not count. |
| `subagent_spawn` | `spawn_subagent_from_input` in `crates/engine/src/tools/subagent/mod.rs`, after the sub-agent has been registered; surface-agnostic, so `exec` and `serve` count it too. A refused spawn is not counted. |
| `mcp_server_connected` | bumped when a server snapshot's `.connected` is true, in `snapshot_from_config` (`crates/engine/src/mcp.rs`); never `name`, `command_or_url`, or `error` — server names are user-chosen and routinely internal infra |
| `memory_search` | `tool_name == "memory_search"` (the tool registered in `crates/engine/src/tools/native_memory.rs`), counted at the same `execute_tool_with_lock` choke point |
| `approval_modal_shown` | the `Event::ApprovalRequired` arm of `run_event_loop` (`crates/tui/src/tui/ui/event_loop.rs`; the event is defined in `crates/engine/src/core/events.rs`) |
| `approval_auto_allowed` | `tool_ask_rule_decision_for_context` in `crates/engine/src/core/engine.rs`. Count only. Never `matched_rule`, `reason()`, the command, or argv — `auto_allow` patterns are user-authored command strings (`crates/execpolicy/src/command_safety.rs:35/309`) |
| `command_palette_open` | the palette key path in `run_event_loop` (`crates/tui/src/tui/ui/event_loop.rs`) and `handle_context_menu_action` in `crates/tui/src/tui/mouse_ui.rs` |

**`errors`** — closed field set. Every value is a **variant discriminant**, never `err.to_string()`:

| field | source anchor |
|---|---|
| `auth_preflight_failed` | discriminant of `CredentialReadiness` (`crates/workflow/src/fleet_preflight.rs:37-58`) / `ProviderAuthClass` (`crates/engine/src/provider_readiness.rs:32`). Discriminant only — `Missing { detail }` carries free text |
| `provider_http_4xx` | Each 4xx response to an inference request counts once, at the physical HTTP attempt in `CodewhaleClient::dispatch_authorized` (`crates/engine/src/client/attempt_telemetry.rs`), from the status alone and before any error is built. Every wire goes through that function: Chat Completions, Responses, Anthropic Messages and Gemini. A retry and the replay after a refreshed organization token are separate attempts and count separately. Read-only inventory requests are excluded. |
| `provider_http_5xx` | Each 5xx response on the same path counts once per attempt. |
| `tool_denied_by_policy` | the `permission_denied` arm of the 8-variant match at `crates/engine/src/core/engine/tool_execution.rs:512-531` |
| `tool_timeout` | the `timeout` arm, same match |
| `network_error` | One per inference attempt that got no HTTP response (the connect, request and timeout error variants), one per expired stream header wait, and one when the whole non-streaming request envelope expires. Not counted: an error reading a response body after its headers arrived, and a `200` whose body carries a provider error. |

Why discriminants and nothing else: `ToolError::PathEscape`'s `Display` *is* an absolute path (`crates/tools/src/lib.rs:61`); `fim.rs:48-50`'s `Display` *is* a literal source fragment the model emitted; `secrets/src/lib.rs:50`'s `Display` carries the secret store's absolute path; every `LlmError` variant carries the raw provider HTTP body verbatim (`crates/engine/src/llm_client/mod.rs:327`), and a 400 from a content filter routinely echoes the prompt.

**`turn_wall`** — a per-session histogram of counts, never per-turn events. `lt_5s`, `5_30s`, `30_120s`, `gte_120s`. Recorded by `observe_turn_secs` next to the `turns` bump in `record_model_turn_telemetry`; the duration is the time from the engine starting the turn to the turn settling, and the same sub-agent and RLM exclusion as `turns` applies. The sum of its four buckets equals `turns`.

### Event: `panic`

Appended **synchronously** by the panic hook, because a `session_end` may never be written.

```jsonc
{ "event": "panic", "site": "crates/tui/src/lib.rs:1582:5" }
```

`site` comes from `panic_info.location()` (`crates/tui/src/lib.rs:1597-1600`) or `Location::caller()` (`crates/util/src/utils.rs:523`). **Allowlist reduction, not optional:** emit verbatim only if `file()` starts with `crates/`; otherwise emit the literal `"<dep>"`. Must match `^crates/[A-Za-z0-9_/.-]+\.rs:\d+:\d+$` or `^<dep>$`. There is no `--remap-path-prefix` in this repo (no `.cargo/config.toml`; `Cargo.toml:69-74` sets only `lto`/`strip`/`codegen-units`), so a panic inside a registry dependency yields `/Users/<builder>/.cargo/registry/src/…/ratatui-0.29.0/src/…` — the **build machine's username**, shipped from every user's binary.

**The panic message is never sent.** The hook at `crates/tui/src/lib.rs:1590-1596` builds `msg` from the payload; telemetry must not read it. A slicing panic embeds the entire string being sliced, and this tree slices user and model text in dozens of places.

### Event: `product_usage`

One aggregate of explicit product interactions, with every field a saturating
`u32`, including zero values. No page paths, URLs, referrers, search terms,
account/session IDs, text, or action timestamps are permitted. Clients flush
aggregate counts on page exit or when hidden, rather than each action.

```jsonc
{
  "event": "product_usage",
  "counters": {
    "page_view": 1,
    "docs_view": 0,
    "install_copy": 0,
    "download": 0,
    "signup": 0,
    "login": 0,
    "session_create": 0,
    "session_resume": 0,
    "turn_submit": 0,
    "turn_complete": 0,
    "settings_open": 0,
    "integration_connect": 0,
    "error_shown": 0
  }
}
```

`page_view` counts a page view and `docs_view` a documentation view; `install_copy`
and `download` count installation actions. `signup` and `login` count successful
authentication actions, never identity. `session_create`, `session_resume`,
`turn_submit`, and `turn_complete` count their named product actions.
`settings_open`, `integration_connect`, and `error_shown` are counts only:
never the selected setting, integration name, error body, or work content.
An event's availability depends on the emitting client; zero is not proof a
feature was exercised or available.

### Event: `operations_summary`

Anonymous service health aggregates from the existing control-plane signal ledger.
Exactly these six saturating `u32` fields are accepted, only on `control-plane`.
This requires an explicit operator delivery/processor configuration, independently
of the end-user analytics choice. Each batch uses a fresh random v4 `install_id`;
there is no user/account/session join. No per-request rows, routes, request
digests, IDs, error text, traces, or timing series are permitted. `requests` and
`errors` count requests and failures; `duration_ms_total` and `duration_ms_max`
are aggregate latency values; `probes` and `probes_failed` count health probes.

```jsonc
{
  "event": "operations_summary",
  "requests": 10,
  "errors": 1,
  "duration_ms_total": 1500,
  "duration_ms_max": 300,
  "probes": 2,
  "probes_failed": 0
}
```

### Event: `model_usage`

One event per provider and model a session used, sent with `session_end`.
It is how Codewhale decides which providers and models to support first, which
to make defaults, and whether prompt caching is working.

```jsonc
{
  "event": "model_usage",
  "provider": "deepseek",
  "model": "deepseek-v4-flash",
  "counters": {
    "turns_ok": 12,
    "turns_failed": 1,
    "turns_interrupted": 0,
    "input_tokens": 418230,
    "output_tokens": 9120,
    "cache_read_tokens": 380001,
    "cache_write_tokens": 0
  },
  "turn_wall": { "lt_5s": 3, "5_30s": 8, "30_120s": 2, "gte_120s": 0 }
}
```

`provider` follows the `providers` rule of `session_end`. `model` is the
lowercased model id **only when it appears in the public model catalog bundled
with Codewhale**; any other name (custom, local, fine-tuned or private models,
and `[providers.<name>]` routes) is sent as `other`. Token counts are the
provider's own usage numbers for the main conversation; `input_tokens` includes
cache reads. Turn counts are by outcome, and `turn_wall` buckets each turn's
wall time as `session_end` does. A session reports at most 16 provider and model
pairs; later pairs are counted under `other`. No per-turn timeline is sent.

### Event: `tool_usage`

One event per tool a session called, sent with `session_end`. It is how
Codewhale decides which built-in tools to invest in, fix or retire.

```jsonc
{ "event": "tool_usage", "tool": "read_file", "calls": 41, "errors": 2 }
```

`tool` is a first-party tool name from this closed list, `mcp` for any MCP
server tool, or `other` for any other tool (plugins and configured tools):
`agent`, `apply_patch`, `authenticate`, `automation_adopt`, `automation_create`,
`automation_delete`, `automation_list`, `automation_pause`, `automation_read`,
`automation_resume`, `automation_run`, `automation_update`, `bash`,
`code_execution`, `codewhale_info`, `context_archive_search`, `create_goal`,
`edit`, `edit_file`, `exec_shell`, `execute_tools`, `fetch_url`, `file_search`,
`fim_edit`, `get_goal`, `git_blame`, `git_commit_plan`, `git_diff`, `git_fetch`,
`git_log`, `git_merge_tree`, `git_review_scope`, `git_show`, `git_status`,
`github_close_issue`, `github_close_pr`, `github_comment`,
`github_issue_context`, `github_pr_context`, `github_report_draft`,
`github_report_read`, `grep_files`, `handle_read`, `image_ocr`,
`list_dir`, `load_skill`, `lsp`, `memory_search`, `notify`,
`pandoc_convert`, `pr_attempt_list`, `pr_attempt_preflight`, `pr_attempt_read`,
`pr_attempt_record`, `present`, `read`, `read_file`,
`read_media`, `remember`, `request_plugin_install`, `request_user_input`,
`retrieve_tool_result`, `revert_turn`, `review`, `rlm`, `run_tests`,
`run_verifiers`, `send_later`, `session_search`, `show_data`, `speech`,
`start_mcp_server`, `task_cancel`, `task_create`, `task_gate_run`, `task_list`,
`task_read`, `task_shell_wait`, `terminal_cancel`, `terminal_reset`,
`terminal_run`, `terminal_send`, `terminal_wait`, `todo_write`, `tool_search`,
`tui_help`, `update_goal`, `validate_data`, `wait_for_dev_server`,
`web.run`, `web_search`, `workflow`, `write`, `write_file`.
An action-family call (`Git`, `Run`, `Web`, `tasks`, `automation`, `github`)
is reported under its per-action name, for example `git_status` or
`task_gate_run`.
`errors` counts calls that returned an error, never the error text or the
arguments.

### What the endpoint does — a shipping gate, not a footnote

This section was a gate on configuring any non-loopback endpoint. The endpoint is now configured by default, so this is a description of a service that exists rather than a promise about one that might.

**What it is.** `https://telemetry.codewhale.net/v1/telemetry` — a Cloudflare Worker named `codewhale-telemetry-ingest`, whose complete source is in this repository at [`telemetry-ingest/`](../telemetry-ingest/). It is the single schema and storage authority; browser applications may use a same-origin proxy that forwards only the body. There is no telemetry queue or additional runtime collector. It is write-only: nothing in the Worker can read back what was stored, and querying happens out of band: the owner's token against Cloudflare's SQL API, or the separate private [`telemetry-stats/`](../telemetry-stats/) Worker, which reads the dataset in place through an account binding with no token. The hostname is deliberately self-describing, so anyone inspecting their own network traffic can tell what it is from the name alone.

**What it stores.** Schemas 1–6 write one Analytics Engine row per event. The schema 7 candidate writes daily D1 totals, a separate picker row when applicable and bounded ingest health counts. The validator in `telemetry-ingest/src/schema.ts` is a **closed** field set: an unknown key anywhere in a batch rejects the whole batch with `400`. A future client bug that starts attaching a path, a prompt, or a provider table name gets refused by the server rather than quietly stored. `telemetry-ingest/test/schema-doc.test.ts` parses the field names and enum spellings back out of *this file* and asserts set equality against the validator, and `telemetry-ingest/test/ingest.test.ts` posts the Rust client's own pinned golden batch and asserts it is accepted byte for byte — so this document, the client, and the endpoint cannot drift apart without a red test.

Batches are **IP-stripped at ingest**. No IP is stored, logged, or joined to `install_id` — and that is structural rather than a setting anyone could flip. An Analytics Engine row is exactly `_sample_interval`, `blob1`–`blob20`, `dataset`, `double1`–`double20`, `index1`, and `timestamp`. Every one of those columns is written by the Worker's own `writeDataPoint` call; there is no implicit column, so **there is no IP, country, or geo column** — no slot one could occupy even if the code wanted it there. And the code cannot want it:

- The handler reads exactly **two** request headers — `content-type` and `content-length`. Nothing else, ever.
- It never touches the request's `cf` property, so country, colo, city, region, ASN, timezone, and coordinates are never in scope.
- The function that builds every stored row cannot see the request at all; its input type is the validated batch body.
- Nothing logs. `invocation_logs` is off in `wrangler.jsonc` — Cloudflare describes those as "enriched with information available to Cloudflare in the context of the invocation", which is exactly the class of automatic per-request record this service will not keep — and there is no `console.*` call in the source.
- The route limit applies before parsing. Only schemas 1–6 use a second limit keyed on `install_id`. Neither uses a network address.
- `telemetry-ingest/test/no-ip.test.ts` reads the shipped source as text and fails the build if any address or geo name appears, if the set of headers read grows past two, if a `console.*` call is added, or if a `Response` is ever constructed with a body.

**Retention: three months.** That is Cloudflare's fixed window for Analytics Engine and it is not configurable, so it is a ceiling rather than a policy — there is no setting that could make it longer. Separately from the ingest Worker, which stays write-only, the source includes a private stats page behind Cloudflare Access that shows aggregate charts only (never install ids) read in place from Analytics Engine, and a daily rollup keeps per-day totals with no install ids in our own Cloudflare storage beyond three months while raw rows still age out at three months.

**Optional PostHog processor.** After first-party storage, an explicitly
configured ingest may forward validated schema-v3 / notice-v5 batches and
legacy schema-v2 / consent-v4 batches to
PostHog's [batch capture API](https://posthog.com/docs/api/capture). The only
permitted origins are `https://us.i.posthog.com` and `https://eu.i.posthog.com`.
Schema-v1, schema-v4, schema-v5, schema-v6 and schema-v7 batches cannot reach that path in this source. PostHog receives the same bounded
envelope and event fields, the batch timestamp as its event timestamp, and
`codewhale:<install_id>` as its `distinct_id`. Events are named
`codewhale_install_or_upgrade`, `codewhale_session_start`,
`codewhale_session_end`, `codewhale_panic`, `codewhale_product_usage`, or
`codewhale_operations_summary`.
`$process_person_profile = false`, `$geoip_disable = true`, and `$ip = null`
are fixed transport controls. No request metadata, profile identification,
SDK, autocapture, session replay, advertising, or work content is forwarded.
A fresh server request has no user cookies or authorization headers, cannot
follow redirects, and is limited to 1.5 seconds. There are no retries or logs;
a failure does not change a successful first-party ingest response.

The PostHog project's retention and privacy settings are separate deployment
configuration and must be reviewed before activation. The Analytics Engine
three-month limit does not establish a PostHog retention period.

**The edge egress path also requires staging proof.** [Cloudflare documents](https://developers.cloudflare.com/fundamentals/reference/http-headers/#cf-connecting-ip-in-worker-subrequests)
that Worker subrequests to non-Cloudflare zones can receive platform-added
client-IP headers. Fresh JavaScript headers and local fetch tests cannot prove
those headers are removed. `POSTHOG_IP_SAFE_EGRESS_VERIFIED="true"` is an explicit
operator prerequisite alongside the host and token, and must remain unset
until a receipt for the actual deployment and regional destination confirms
no original client IP in any received header, including `CF-Connecting-IP`,
`X-Forwarded-For`, and `X-Real-IP`. The flag does not strip platform headers.
Requalify a changed egress path; if it cannot pass, keep the sink disabled or
run only its delivery in a detached first-party context. No such live proof
is established by this source change.

**Every response is a bare status with an empty body** — `204` accepted, `400` schema violation, `404`/`405` wrong path or method, `413` oversized, `415` wrong content type, `429` rate-limited, `500` internal. The endpoint cannot echo back what it received or what it holds, and because the client drops the batch on anything that is not 2xx, a rejection is invisible to you by construction and a server error can never surface as a client-visible failure.

`install_id` rotates client-side every 90 days (`rotated_at` in `install_id.json`), so no single identifier spans a long history. This costs longitudinal accuracy and the docs say so: **no count derived from `install_id` is a user count.** It is a lower bound on distinct machine-installs in a window, and it undercounts a returning user across a rotation.

**Turning it off deletes what was kept locally, not what was already sent.** `codewhale config set telemetry false` erases the install id, every spool, and the dry-run records on your machine, and stops anything further. Legacy Analytics Engine rows use a rotating ID and expire after three months. Schema 7 daily totals retain no installation ID and have no automatic expiry. If PostHog processing is activated, already-delivered processor records follow that project’s configured retention. The client has no remote deletion API and does not claim that local opt-out erases delivered records.

### What the owner reads back — observed active installs

The headline product metric derived from this data is **observed active installs**: the number of distinct rotating random install ids that produced a `session_start` event on a UTC day. That is the whole definition of that metric. It is not a count of people, not a count of accounts, and not a count of total installs — the id is per installation, rotates every 90 days, and is deleted on opt-out, so no number derived from it can be any of those things. The private stats page also charts active installs and sessions by version, surface and OS, aggregate turns and tool calls, tool calls and errors by tool, model turns and tokens by provider and catalog model, and the native and website funnels; see [`telemetry-stats/README.md`](../telemetry-stats/README.md).

The exact owner command is checked into the repository, so the routine query is reviewable code rather than SQL pasted from a chat:

```sh
cd telemetry-ingest
CF_ACCOUNT_ID=... CF_API_TOKEN=... npm run report:active-installs
```

It prints the daily series, a 7-day trend over complete UTC days, the freshness of the newest ingested event, and — with the numbers, in both text and `--json` output — the coverage caveats: clients older than the telemetry feature, opted-out installs, and non-emitting environments (kill switches, fleet workers, offline shutdowns, dropped flushes) are invisible, so every count is a lower bound; and because ids rotate, week-over-week comparisons are not a retention metric. The report's read path is itself tested: the install id appears only inside an aggregate, no payload column is selected, and the wording can never drift into calling the result users. (`npm run report:dau` remains as a compatibility alias for the same report.)

### What is never collected — the public red-line list

Prompts; completions; tool arguments; diffs; patches; file contents; filenames; absolute or relative paths; git remotes; repo names; branch names; workspace commit SHAs; memory entries; chat history; API keys, tokens, cookies, or `Authorization` headers (including any boolean asserting a key exists); model ids that are not in Codewhale's bundled public model catalog (custom, local, fine-tuned or private model names are sent only as `other`); custom provider table names; MCP server names, commands, URLs, or tool names; plugin and configured tool names; approval rule text; error message bodies; panic message text; per-event timestamps; keystrokes; clipboard; screenshots; microphone; camera; location; and any third-party ad or analytics SDK — there are none in the runtime binary and none may be added.

Two named traps for the implementer. `crates/state/src/lib.rs` persists `git_sha`, `git_branch`, `git_origin_url`, `cwd`, and `path` on the threads table (`:93, :399, :653`): a payload builder that accepts a `Thread` or `ThreadMeta` and derives `Serialize` breaches the contract in one line. **Never derive `Serialize` over an existing state type** — build every telemetry struct from scratch with explicit fields. And `crates/core/src/lib.rs:1389-1398` is the one place in the tree where the word `telemetry` sits inside a JSON object next to `prompt`, `base_url`, and `has_api_key`. It is the object someone will copy. Do not.

---

## Local aggregates in the source candidate (schema 7)

The collector source can validate and total a separate schema `7` batch with
notice version `9`. The client contains the code for these requests but does
not start it yet, so it keeps no `ledger.json` and sends no schema 7 batch. What
this page says about the ledger and local aggregates describes how they work
once started.
Keep development runs on a loopback endpoint or in dry-run mode. Client reporting, collector
deployment and the updated disclosure are three separate steps, each pending
and each gated on its own approval. The existing opt-out, the kill switches and
`DO_NOT_TRACK` apply to schema 7 exactly as they apply to every other schema.

### Principle

Schema 1 to 6 batches carry a random `install_id` that rotates every 90 days
and are stored row by row in Analytics Engine, which samples. Counting
installations from those rows is unreliable: sampling drops rows, a temporary
home directory mints a new id, and ids rotate.

A schema 7 batch carries **no installation identifier**. The device keeps a
small ledger file beside the other telemetry state. The ledger holds no
identifier. It holds the first and last active day of each track, the last day
each feature was used, when each run class first launched and which activation
steps it has reported, delivery health counts, and facts that have not been
delivered yet. From it the device reports bounded facts ("this is my first
engaged day in three days") and sums. The collector adds each fact to a pre-declared daily total and keeps
no per-report row, with one exception: the provider picker counts, below. The
totals are added up before any sampling, so they are exact sums of the reports
received.

The totals are marginal on purpose. No stored row holds both a version and an
operating system, and gap and age are never stored together with either. Sums
are kept the same way: one total by version and a separate, shorter total by
operating system. This limits what can be learned about one device. It does
not make it impossible: where two totals for the same day each rest on one or
two reports, their counter values can be matched to pair a version with an
operating system for one report. The reader of the totals hides every
breakdown cell built from fewer than 20 reports, and access to the table
itself is restricted to operators.

Never in any schema 7 field: prompts, completions, code, file names, paths,
commands, repository or branch names, credentials, custom or private model
names, provider table names, MCP server or tool names, raw error text,
screenshots, keystrokes, account ids, network addresses.

A persistent opt-out deletes the ledger with the rest of the local telemetry
state. While telemetry is off for any reason the ledger is not created and not
updated.

### Envelope

The envelope keeps the twelve existing keys and no others.

```jsonc
{
  "schema_version": 7,
  "notice_version": 9,
  "sent_at":     "2026-12-20T12:00:00Z",
  "install_id":  "5b1f6c2e-9d43-4a7b-8c55-0e2f4a6b8d10",
  "app_version": "0.10.5",
  "git_sha":     null,
  "surface":     "desktop",
  "os":          "macos",
  "arch":        "other",
  "libc":        "none",
  "tty":         false,
  "events":      [ … ]
}
```

- `install_id` is a fresh random UUIDv4 generated for this one POST. It is
  never stored on the device and is never the persistent install id. The
  collector checks its format and discards it. It is not stored, not logged
  and not used as a rate-limit key. The collector cannot verify that a client
  generated a new value.
- `git_sha` is `null`, `arch` is `other`, `libc` is `none` and `tty` is `false`
  in every schema 7 batch.
- `os` is the real operating system class from the existing list.
- `app_version` is `X.Y.Z` with an optional pre-release suffix, as in every
  schema. Schema 7 also bounds it: major at most 99, minor at most 999 and
  patch at most 999, with no leading zeros. A batch outside those bounds is
  rejected.
- `surface` is one of the seven values in the table below.
- `events` holds between 1 and 32 events.
- A batch holds at most one each of `outcome_usage`, `provider_picker_usage`,
  `shell_usage` and `client_health`, at most 16 `model_outcome` events and at
  most 4 `feedback_response` events. `activity_day`, `feature_day` and
  `activation` may repeat, but never as the same fact twice: no two
  `activity_day` events share scope, level, run class and `days_ago`; no two
  `activation` events share stage and run class; no two `feature_day` events
  share run class and `days_ago`; and no two `model_outcome` events share
  provider and model.
- Every counter in `outcome_usage`, `model_outcome`, `shell_usage` and
  `client_health` is at most 1000000 per batch.
- `shell_usage` requires surface `desktop` or `web-app`.
  `provider_picker_usage` requires surface `tui`, `desktop` or `web-app`.
- Each fact has one sender, so nothing is counted twice. `shell_usage`,
  `feedback_response` and `provider_picker_usage` are sent only from
  interactive use. For the Desktop and web applications the application window
  sends `activation`, `shell_usage` and `feedback_response`, and the Engine it
  starts sends `activity_day`, `feature_day`, `outcome_usage` and
  `model_outcome`. Either may send `client_health`. The collector cannot check
  who the sender was; this is a rule for clients.
- Any unknown key, event or value rejects the whole batch. Schema 7 events are
  refused in every other schema, and the events of schemas 1 to 6 are refused
  in schema 7.

### Shared values

| Field | Values | Meaning |
|---|---|---|
| `surface` | `tui \| exec \| serve \| mcp-server \| desktop \| web-app \| vscode-extension` | The surface that sent the batch. |
| `run_class` | `interactive \| automation \| service \| ci \| dev \| internal` | What kind of run produced the fact. See "Run class". |
| `scope` | `home \| surface` | Whether an activity fact is about the whole Codewhale home or about the sending surface. |
| `level` | `launch \| engaged` | Started, or submitted at least one top-level turn. |
| `stage` | `first_launch \| model_ready \| first_turn_submitted \| first_turn_ok` | An activation step. |
| `elapsed` | `lt_5m \| 5_60m \| 1_24h \| 1_7d \| gte_7d` | Time since the first launch, bucketed. |
| `failed_before` | `0 \| 1_2 \| 3_plus` | Failed top-level turns before the first successful one, bucketed. |
| `features` key | `agent \| fleet \| workflow \| mcp \| skills \| code_mode \| web_search \| memory \| automations \| plan \| review \| hooks \| plugins` | A feature family. Never a tool, server, skill or plugin name. |
| `features` value | `first \| repeat \| returning` | How this use relates to the previous use on the same ledger. |
| `prompt` | `did_that_fix_it \| was_this_helpful \| setup_blocker` | Which feedback question was shown. |
| `answer` | `yes \| no \| skip \| ignored \| never_ask` | The choice made. `ignored` means the question went away without a choice. |
| `reason` | `setup \| slow \| wrong_result \| permissions \| confusing \| other` | A fixed reason after a `no` answer. |

### Run class

The device decides the run class. The first matching rule wins.

1. `internal`: `CODEWHALE_TELEMETRY_COHORT=internal` is set in the environment,
   or `telemetry_cohort = "internal"` is set in user config. Staff machines set
   this deliberately.
2. `ci`: a CI environment. One of `CI`, `GITHUB_ACTIONS`, `GITLAB_CI`,
   `BUILDKITE`, `CIRCLECI`, `JENKINS_URL`, `TF_BUILD` or `TEAMCITY_VERSION` is
   set to something other than an empty value, `0` or `false`.
3. `dev`: the binary is not a release build. It has no release commit stamp.
4. `interactive`: the terminal UI with a real terminal and an interactive,
   resume or fork start, or an Engine started by the Desktop app, the VS Code
   extension or `codewhale web`.
5. `service`: `serve` and `mcp-server` processes that rule 4 does not cover.
6. `automation`: everything else, including `exec`, scripted runs and runs
   started by an agent.

Short `cli` commands such as `config`, `auth` and `update` never touch the
ledger and never send schema 7.

### `activity_day`

```jsonc
{
  "event": "activity_day",
  "scope": "home",
  "level": "engaged",
  "run_class": "interactive",
  "days_ago": 0,
  "gap_days": 3,
  "age_days": 12
}
```

One report per ledger track per UTC day. A track is one scope, level and run
class. A `home` track covers every surface that shares the Codewhale home
directory. A `surface` track covers the surface named in the envelope.

- `level` `launch`: Codewhale was started in this run class on that day.
- `level` `engaged`: at least one top-level turn was submitted in this run
  class on that day. Sub-agent turns and internal helper turns do not count.
- `days_ago`: an integer from 0 to 7. The number of UTC days between the active
  day and the day the report is sent. A report that cannot be delivered within
  7 days is dropped.
- `gap_days`: `null` when this is the track's first active day on this ledger.
  Otherwise an integer from 1 to 31: the number of UTC days since the track's
  previous active day. 31 means 31 or more, or unknown.
- `age_days`: an integer from 0 to 31. The number of UTC days since the track's
  first active day. 31 means 31 or more, or unknown. `gap_days` is never
  greater than `age_days`. `age_days` is 0 exactly
  when `gap_days` is `null`.

A ledger created on a machine that already had Codewhale telemetry state is
pre-existing. Its history before the ledger is unknown, so every track first
marked within 31 days of the ledger's creation carries `gap_days` 31 on its
first report and `age_days` 31 on every report. A track first marked later
than that reports normally. A pre-existing ledger never sends `activation`
events. An existing installation therefore does not look new on the day its
ledger is created and is never counted as part of a starting group.

Days come from the device clock. A ledger that is deleted, or a home directory
that is recreated, starts again as new. The totals count ledgers, not people.

### `activation`

```jsonc
{
  "event": "activation",
  "stage": "first_turn_ok",
  "run_class": "interactive",
  "days_ago": 0,
  "elapsed": "5_60m",
  "failed_before": "1_2"
}
```

Each stage is reported at most once per ledger and run class, and only by
ledgers that are not pre-existing. `days_ago` is an integer from 0 to 7.
`elapsed` is the time since that run class's `first_launch`; `first_launch`
itself reports `lt_5m`. `failed_before` is the number of failed top-level turns
before the first successful one. It is `0` for every stage other than
`first_turn_ok`. `model_ready` is optional for clients that cannot observe it.

### `feature_day`

```jsonc
{
  "event": "feature_day",
  "run_class": "interactive",
  "days_ago": 0,
  "features": { "agent": "repeat", "code_mode": "first" }
}
```

`features` holds one or more of the thirteen feature families. A family is
present when it was used for the first time that UTC day on this ledger in this
run class. Its value is `first` (never used before on this ledger), `repeat`
(the previous use was within 28 days) or `returning` (the previous use was more
than 28 days ago, or the history is unknown because this is the first recorded
use on a pre-existing ledger within 31 days of its creation). Each family is
reported once per day and run class.
`days_ago` is an integer from 0 to 7.

What counts as a use: `agent`, a sub-agent was spawned. `fleet`, a Fleet
dispatch started. `workflow`, a workflow run started; status, list and wait do
not count. `mcp`, an MCP tool was called. `skills`, a skill was loaded by the
model or invoked by the person. `code_mode`, `execute_tools` or
`code_execution` was called. `web_search`, a web search or fetch tool was
called. `memory`, a memory search or write ran. `automations`, an automation
was created or run. `plan`, the plan or todo tool was used. `review`, a review
ran. `hooks`, a user hook executed. `plugins`, a tool or command provided by a
plugin was used. The report says that a family was used. It never says which
tool, server, skill, hook or plugin.

### `outcome_usage`

```jsonc
{
  "event": "outcome_usage",
  "run_class": "interactive",
  "counters": {
    "sessions": 2,
    "sessions_with_turn": 2,
    "sessions_ended_on_failure": 1,
    "turns_submitted": 12,
    "turns_ok": 9,
    "turns_failed": 2,
    "turns_interrupted": 1,
    "auto_retries": 3,
    "turns_ok_after_retry": 2,
    "recovered_provider": 1,
    "repeat_failure_provider": 0,
    "unresolved_provider": 0,
    "recovered_network": 0,
    "repeat_failure_network": 0,
    "unresolved_network": 1,
    "recovered_auth": 0,
    "repeat_failure_auth": 0,
    "unresolved_auth": 0,
    "recovered_other": 0,
    "repeat_failure_other": 0,
    "unresolved_other": 0,
    "ttft_lt_1s": 4,
    "ttft_1_3s": 5,
    "ttft_3_10s": 1,
    "ttft_gte_10s": 0,
    "first_response_lt_30s": 1,
    "first_response_30_120s": 1,
    "first_response_2_10m": 0,
    "first_response_gte_10m": 0,
    "first_response_none": 0,
    "tool_calls": 41,
    "tool_errors": 3,
    "tool_errors_recovered": 2,
    "tool_cancelled": 1,
    "code_mode_offered": 1,
    "code_mode_used": 1,
    "code_mode_succeeded": 1
  }
}
```

Sums for the sessions of the reporting process. Every counter is required and
is a whole number from 0 to 1000000. The sums are sent once and are not retried.

- A turn is a top-level turn. `turns_interrupted` counts an explicit
  interruption by the person or by the runtime.
- Each failed turn has one recovery class. Missing or rejected credentials
  count as `auth`, including an explicit sign-in failure in a stream. Other
  HTTP 4xx and 5xx responses and reported rate or quota limits count as
  `provider`. Connection failures before a response and network errors while
  reading it count as `network`. Remaining failures, including local runtime
  errors and a stream that simply went idle, count as `other`. These counters
  record only the class. They omit the status, message and provider.
- Recovery is decided inside the same session. After a failed turn, if the
  next top-level turn starts within 10 minutes and succeeds, the count goes to
  `recovered_` and the class. If it fails, to `repeat_failure_` and the class.
  If no turn starts within 10 minutes, or the session ends first, to
  `unresolved_` and the class. Unresolved does not mean the person gave up. It
  means no retry was observed.
- `sessions_ended_on_failure`: sessions whose last top-level turn failed.
- `ttft_` counters: one count per top-level turn that produced output, by the
  time from the start of the request to the first visible output.
- `first_response_` counters: one count per session, by the time from the
  start of the session to the completion of its first successful turn.
  `first_response_none` counts sessions that had no successful turn.
- `tool_errors_recovered`: a failed tool call followed, in the same turn, by a
  successful call of the same tool.
- `code_mode_offered`, `code_mode_used` and `code_mode_succeeded` add 0 or 1
  per session: the tool was in the catalog, it was called, a call succeeded.

### `model_outcome`

```jsonc
{
  "event": "model_outcome",
  "provider": "anthropic",
  "model": "claude-opus-5-5",
  "counters": {
    "turns_ok": 9,
    "turns_failed": 1,
    "turns_interrupted": 0,
    "auto_retries": 2,
    "ttft_lt_1s": 4,
    "ttft_1_3s": 5,
    "ttft_3_10s": 1,
    "ttft_gte_10s": 0,
    "wall_lt_5s": 2,
    "wall_5_30s": 5,
    "wall_30_120s": 2,
    "wall_gte_120s": 1
  }
}
```

`provider` and `model` follow the `model_usage` rules exactly: a known provider
id, and a model id from the public model catalog bundled with Codewhale, or
`other`. A custom, local, fine-tuned or private model name is never sent. All
twelve counters are required whole numbers from 0 to 1000000. The `wall_` counters
bucket each turn's wall time. The collector checks the shape of `provider` and
`model` and stores either one as `other` when it is not in the generated list
of built-in provider ids or bundled catalog model ids, so a name outside those
lists is never stored even if a client sends one.

### `provider_picker_usage`

```jsonc
{
  "event": "provider_picker_usage",
  "counters": { "opens": 6, "selections": 4 }
}
```

Count each interaction when the picker closes or a row is activated. `opens`
counts each visible list once, including dismissals. Redraws, background loads
and direct links that skip the list do not count. `selections` counts at most
one explicit row activation per open. It says nothing about which provider was
chosen, a successful connection or a model request. Each event has 1 to 200
opens, and selections range from zero to the number of opens. No provider
names, row labels or search terms are included.

This is the one schema 7 event the collector also writes as an Analytics
Engine row, because the owner report already reads it there. The row holds the
two counts, the event name, the surface and the schema and notice versions,
under a fresh server-generated key prefixed by `picker:`. The key cannot match
an install id. The row omits the submitted UUID, the operating system, the app
version and the client timestamp.

### `shell_usage`

```jsonc
{
  "event": "shell_usage",
  "counters": {
    "window_ready": 2,
    "first_run_view": 1,
    "engine_blocked_view": 1,
    "engine_blocked_recovered": 1,
    "model_setup_started": 1,
    "model_setup_done": 1,
    "sign_in_ok": 1,
    "sign_in_failed": 0,
    "workspace_opened": 2,
    "session_created": 3,
    "message_sent": 12,
    "steer_sent": 1,
    "reply_ok": 9,
    "reply_failed": 2,
    "reply_interrupted": 1,
    "reply_wait_lt_10s": 5,
    "reply_wait_10_30s": 4,
    "reply_wait_30_120s": 2,
    "reply_wait_gte_120s": 1,
    "retry_clicked": 2,
    "retry_recovered": 1,
    "settings_opened": 2,
    "privacy_settings_opened": 1,
    "model_picker_opened": 3,
    "model_selected": 2,
    "fleet_opened": 1,
    "fleet_mission_created": 0,
    "plugins_opened": 1,
    "skills_opened": 1,
    "connectors_opened": 0,
    "automations_opened": 0,
    "feedback_opened": 1,
    "feedback_submitted": 1
  }
}
```

Workflow counts from the Desktop and web application windows. They count what
the person did in the application window. They are not Engine turns and are
never added to `outcome_usage`, so the same activity is not counted twice.
Every counter is a required whole number from 0 to 1000000. The counters say how often
a view was shown or an action happened. They never say which workspace,
session, model, plugin, skill or connector was involved, and no text typed
into the application is included.

### `feedback_response`

```jsonc
{
  "event": "feedback_response",
  "prompt": "did_that_fix_it",
  "answer": "no",
  "reason": "wrong_result"
}
```

One event per feedback question shown. `reason` is `null` unless `answer` is
`no`. After a `no` it is `null` or one of the six fixed reasons. There is no
free text field, and nothing from the conversation is attached. The event has
no `days_ago` and is counted on the day it is received.

### `client_health`

```jsonc
{
  "event": "client_health",
  "counters": {
    "flush_ok": 3,
    "flush_failed": 1,
    "events_dropped": 0,
    "spools_recovered": 0,
    "spools_expired": 0,
    "reports_expired": 0,
    "restart_loop_suppressed": 0
  }
}
```

Counts since the last delivered health report, used to measure how much
reporting is being lost. `flush_failed`: a flush that reached the network step
and did not get a 2xx answer. `events_dropped`: events lost to ring limits or
bounds checks. `reports_expired`: ledger facts dropped after 7 days
undelivered. `restart_loop_suppressed`: service starts that were not reported
because the process was restart-looping.

### What the collector stores for schema 7

One table of additive daily totals in a first-party Cloudflare D1 database,
shared with the private stats Worker:

```sql
CREATE TABLE IF NOT EXISTS exact_daily (
  day TEXT NOT NULL, metric TEXT NOT NULL,
  k1 TEXT NOT NULL, k2 TEXT NOT NULL, k3 TEXT NOT NULL, k4 TEXT NOT NULL,
  value INTEGER NOT NULL,
  PRIMARY KEY (day, metric, k1, k2, k3, k4)
) WITHOUT ROWID;
```

The only statement the collector runs against it adds to a total: an insert
that, when the row exists, sets `value = value + excluded.value`. The collector
never reads the table. `day` is the UTC day the batch was received, minus
`days_ago` for `activity_day`, `activation` and `feature_day`. `version` below
is the batch `app_version` reduced to `X.Y.Z`; a pre-release suffix becomes
`X.Y.Z-pre`. Unused key columns hold an empty string. Counters whose value is
zero are not written.

Keys are closed when they are written. A `provider` is stored only when it is
a known built-in provider id, and a `model` only when it is a model id from
the bundled public catalog; both lists are generated from the catalog files
committed in this repository. Anything else is stored as `other`, never as the
submitted string. A `version` is stored only when its major and minor numbers
are one of the released lines the collector is configured with; any other
version is stored as `other`. The batch is still accepted in each case.

 In the totals that hold sums, the `reports` row counts
the events that contributed to that key group, so a reader can tell how many
reports a sum was built from and hide groups built from too few.

| Metric | k1 | k2 | k3 | k4 | Adds |
|---|---|---|---|---|---|
| `activity_gap` | `home` or the surface | run class | level | `new` or `1` to `31` | 1 per `activity_day` |
| `activity_age` | `home` or the surface | run class | level | `0` to `31` | 1 per `activity_day` |
| `activity_first_return` | `home` or the surface | run class | level | `1` to `30` | 1 when `gap_days` equals `age_days` and `age_days` is at most 30 |
| `activity_version` | version | run class | level | empty | 1 per home-scope `activity_day` |
| `activity_os` | os | run class | level | empty | 1 per home-scope `activity_day` |
| `activation` | surface | run class | stage | elapsed | 1 per `activation` |
| `activation_failed_before` | surface | run class | `first_turn_ok` | failed_before | 1 per `first_turn_ok` |
| `feature` | surface | run class | feature | stage | 1 per feature key |
| `outcome` | surface | run class | version | counter name or `reports` | the counter value, and 1 for `reports` |
| `outcome_os` | os | run class | empty | one of nine counter names, or `reports` | the counter value, and 1 for `reports` |
| `model` | provider | model | version | counter name or `reports` | the counter value, and 1 for `reports` |
| `picker` | surface | empty | empty | `opens`, `selections` or `batches` | the counts, and 1 for `batches` |
| `shell` | surface | empty | version | counter name or `reports` | the counter value, and 1 for `reports` |
| `shell_os` | surface | os | empty | one of nine counter names, or `reports` | the counter value, and 1 for `reports` |
| `feedback` | surface | prompt | answer | reason or `none` | 1 per response |
| `health` | surface | empty | version | counter name or `reports` | the counter value, and 1 for `reports` |
| `ingest` | `7` | empty | empty | `batches` or `events` | 1, and the number of events |

The operating system totals keep only a short list of counters, so that they
do not repeat the whole counter set of the version totals. `outcome_os` keeps
`sessions`, `sessions_with_turn`, `sessions_ended_on_failure`,
`turns_submitted`, `turns_ok`, `turns_failed`, `turns_interrupted`,
`tool_calls` and `tool_errors`. `shell_os` keeps `window_ready`,
`first_run_view`, `engine_blocked_view`, `engine_blocked_recovered`,
`model_setup_started`, `model_setup_done`, `message_sent`, `reply_ok` and
`reply_failed`.

Nothing else from a schema 7 batch is stored. The submitted UUID, `sent_at`
and the full version string are not written anywhere, and no row describes a
single report. The picker row described above is the only Analytics Engine row
a schema 7 batch produces.

The collector waits for the totals write before it answers. The write is one
transaction: every total in the batch is added, or none is. When it succeeds
the collector writes the picker row and then answers `204`; once the totals
are stored the answer is `204` even if the picker row or the health count
cannot be written. When the totals database or the per-route rate limiter is
not attached, or the write fails, the collector answers `503` and
writes nothing, the picker row included; the failure is counted, and nothing
about the batch is logged. After a `503` the device keeps its day facts
(`activity_day`, `activation`, `feature_day` and `feedback_response`) and
sends them again for up to 7 days. The sums in that batch (`outcome_usage`,
`model_outcome`, `provider_picker_usage` and `shell_usage`) are sent once and
are lost. The per-route rate limit applies to schema 7 and is its only rate
limit. The limit keyed on `install_id` is not used for schema 7, so the
throwaway UUID never leaves the request that carried it.

The collector source also counts its own outcomes in a second Analytics Engine
dataset, so that rejected batches are visible. For each request that gets as
far as the body size check it writes one row holding three values; requests
refused earlier for a wrong method, path or content type are not counted. The
three values are: the outcome (`accepted`,
`rejected`, `rate_limited` or `tally_failed`), the schema version when the
body parsed and named a known version (otherwise `unknown`), and for a
rejection one fixed class (`not_json`, `schema_version`, `envelope`, `event`
or `too_large`). The row never holds the reason, the offending field or
anything else from the body. Like everything in this section it is not
deployed.

Health rows would age out with Analytics Engine's fixed three-month window.
The daily totals have no automatic expiry: a D1 row stays until it is deleted,
and the collector cannot delete. A retention period for the totals has not
been set, and setting one is part of what remains before deployment.

### What these totals can and cannot say

The reports are made by the device and cannot be verified or deduplicated by
the collector. A write that succeeded whose answer was lost on the way back
may be sent again and counted twice. A ledger that is lost starts over as new. A device clock that is
wrong moves a fact to the wrong day, and a clock that moves backwards reports
nothing. Opted-out installations and clients older than schema 7 are not in
the totals at all. The totals count ledgers, and a ledger is not a person:
one person with two machines has two, and several people sharing one home
directory have one.

## Website funnel aggregates in the source candidate

The website extension uses `FUNNEL_SCHEMA_VERSION = 5` and notice version `7`.
The Rust runtime remains on `SCHEMA_VERSION = 4`, notice `6`; existing browser
schema `3`, notice `5`, and legacy schemas `1` and `2` retain their original
contracts. Displaying a newer notice never overrides an opt-out or establishes
human acceptance. Schema 5 is first-party only and does not activate PostHog.

The schema-5 envelope has the same twelve keys as the runtime envelope. Its
surface is exactly `website`, `git_sha` is null, `os` and `arch` are `other`,
`libc` is `none`, and `tty` is false. It accepts one to 200 aggregate events;
each event is either the unchanged thirteen-counter `product_usage` or the
new `funnel_usage`. Every funnel counter below is required and is an unsigned
32-bit integer. Unknown fields or values outside the closed contract reject
the entire batch. The following JSON belongs only to the website extension;
it is not a new Rust runtime event.

```json
{
  "event": "funnel_usage",
  "counters": {
    "home_view": 0,
    "install_view": 0,
    "quickstart_view": 0,
    "contribute_view": 0,
    "install_intent": 0,
    "install_confirmed": 0,
    "star_exit": 0,
    "issue_exit": 0,
    "help_wanted_exit": 0,
    "guide_exit": 0,
    "docs_search": 0,
    "docs_search_empty": 0,
    "docs_search_result": 0,
    "quickstart_confirmed": 0
  }
}
```

The first four counters describe fixed page categories. `install_intent`
counts successful installer clipboard writes. `install_confirmed` counts an
explicit reader confirmation after running the version check, and
`quickstart_confirmed` counts a reader confirmation after checking the answer
against the cited file lines. These are self-reported interactions, not verified
physical installations, model executions or useful outcomes. The four exit
counters count links toward GitHub stars, issues, help-wanted work and the
contributing guide. The three search counters count search interactions, empty results
and result selections without sending search text or result URLs.

No page URL, query, locale identifier, referrer, account, content, credential or
website-to-CLI identifier is added. Website and runtime rotating IDs remain
independent; reports never join them. Existing opt-outs, bounded storage,
no-retry delivery and the website privacy control remain in force. Counts are
not unique visitors: repeated interactions can count more than once, dropped
flushes can lose data, and the ingest has no exactly-once or replay-deduplication
contract.

`telemetry-ingest/schema/website-funnel-v5.schema.json` is generated from the
existing validator. Analytics Engine stores the counter object in the existing
aggregate JSON column; the twenty positional columns are unchanged. Existing
schema-3/4 product counters remain separate historical series and must not be
silently reinterpreted as the new funnel measures.

### What the installation and task measures establish

The installer writes a local checksummed `.codewhale-install.sha256` receipt;
it sends no installation-completion event. Runtime `install_or_upgrade` with
`kind=install` records first initialization of enabled telemetry state, which
can happen on an older installation after opting in or losing local state.
It is an observed launch proxy, not a count of all installations or people.

Runtime `model_usage` with `turns_ok > 0` establishes observed technical model
turn completion. It does not establish the first-ever primary task or its
usefulness. Provider responses with no reported usage can be omitted, same-process
child activity can contribute, and a late cancellation can follow the current
counter increment. Batch timestamps describe delivery rather than exact task
time. Reports state these limits and keep browser self-confirmations separate.

The owner report uses existing first-party Analytics Engine rows or explicitly
labelled offline receipts. Native cohorts use only native IDs and enough
follow-up history; incomplete cohorts are unavailable rather than zero. Public
GitHub first-issue and first-merged-PR cohorts use a separately complete public
history export and produce aggregate output. They have no visitor attribution
and no GitHub identity is sent in telemetry.

### Rollout remains a separate action

These contracts and local tests are source-candidate evidence. They do not
establish a configured or deployed collector, accepted production traffic or
conversion improvement. After explicit deployment authorization, deploy the
backward-compatible ingest before the website emits schema 5. Old ingest
rejects schema 5; the website must treat `{ accepted: false }` as non-acceptance,
even if its local forwarding route returned HTTP 200. Neither deploy is
authorized by this documentation or by a passing local test.

### Run the owner reports without changing collection

Run these from `telemetry-ingest/`. Offline fixtures are explicitly synthetic
and establish report arithmetic only:

```sh
npm run report:funnel -- --input test/golden/funnel-report-synthetic.json
npm run report:contributions -- --input test/golden/contributions-synthetic.json
npm run report:funnel -- --sql --from 2026-10-01T00:00:00Z --to 2026-11-01T00:00:00Z
```

Without `--input` or `--sql`, the funnel report uses the existing operator's
`CF_ACCOUNT_ID` and `CF_API_TOKEN` to query the existing Analytics Engine SQL
API. It does not write credentials or deploy anything. Dates are UTC,
`--from` is inclusive, and `--to` is exclusive; the default covers the previous
30 complete UTC days. Queries stop at a bounded row limit and fail rather than
silently calling a truncated result complete. `--sql` prints a query plan only,
without credentials or a network request. Local tests do not qualify those
queries against the hosted SQL service.

The offline format is `codewhale-funnel-receipt-v1`, with a labelled `source`,
`coverage` containing `from`, `to`, `complete` and `accepted_only`, plus
`website_rows` and `native_rows`. The synthetic fixture shows the normalized
shape. Raw local buffers are not accepted as received-traffic evidence. The
report prints source, coverage, freshness, counts and caveats, and never
prints the native rotating IDs it uses internally.

Website output contains fixed interaction counters only. It does not divide
site-wide installer copies by install-page views or claim that one caused the
other. Native follow-up is separate: its denominator is distinct observed
native IDs with `install_or_upgrade(kind=install)` and a full seven-day
follow-up before the report boundary. Its numerator is those same IDs with an
observed `model_usage(turns_ok > 0)` during that follow-up. Sampled or incomplete
native coverage and an empty eligible cohort make the fraction unavailable,
not zero. An ID with an observed CI start is excluded in full because aggregate
model rows cannot be assigned to that particular session. This fraction is
neither human retention nor website conversion.

Without `--input`, the contribution report reads the canonical public
repository through the operator's existing authenticated `gh` CLI. It verifies
that the repository is public, reads all issue and pull-request pages within
100 pages per endpoint, and refuses to produce a cohort if pagination has not
finished. The report counts earliest issue creation and earliest PR merge by
public author separately, excludes bots and deleted authors, and emits only
aggregate daily counts. It does not use GitHub's mutable first-time-contributor
badge as historical proof. `--from` and `--to` filter the resulting cohorts,
not the history needed to establish them. No public author handles or API
response content are printed or sent to telemetry. A complete accessible
export still cannot recover deleted history or become an atomic snapshot.
