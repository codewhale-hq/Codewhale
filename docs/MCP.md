# MCP (External Tool Servers)

In the terminal, `/mcp` (also `/mcps`) opens **Plugins → Connectors**. Enter opens the selected server’s recovery action or read-only details. An empty inventory offers server suggestions; browsing them installs nothing. Explicit subcommands such as `/mcp status`, `/mcp doctor`, `/mcp login`, and `/mcp add` retain their existing behavior.


> 阅读简体中文版：[zh_hans/MCP.md](zh_hans/MCP.md)

Everything you add to Codewhale is a plugin. An MCP server you configure is a
plugin of the kind **Connector**, and a plugin bundle can also carry connectors.
Connectors are managed under Plugins → Connectors in the terminal and
Customize › Connectors on the desktop. The configuration
files, sign-in and the `/mcp` commands are unchanged. "Connection" on this page
means the live link to a server; as a product noun it is the word for a model
provider or another agent.

Codewhale can load additional tools via MCP (Model Context Protocol). MCP servers can be local stdio processes that Codewhale starts, or remote URL-based servers that speak Streamable HTTP with legacy SSE fallback.

## Version scope

This page describes the current MCP runtime and transport surface: local stdio, remote HTTP/SSE, environment-backed
authentication, direct remote OAuth (including issuer/resource-bound
credentials and hosted client metadata), bounded catalog refresh, verified
skill resource reads, and reviewed plugin-contributed MCP. By default it uses
the official MCP SDK 2.4.0 host (with explicit Rust backend selection still
available) and a 120-second default connect budget for package-runner commands
unless overridden per server.

The default SDK host needs a supported Node runtime (`^22.19 || >=24`);
Bun 1.4.0 or newer is opt-in. See [plugin runtime requirements](EXTENSIONS.md).
An MCP server's own executable, dependencies, authentication and OS requirements
remain separate from Codewhale's transport support.

Browsing note:
- `Web` is the canonical, deferred built-in browsing tool; it provides
  `search`, `fetch`, and `wait` actions when network policy permits.
- `web_search`, `fetch_url`, and `wait_for_dev_server` are hidden replay-only
  aliases. New prompts and integrations should use `Web`.

Server mode note:
- `codewhale serve --mcp` runs the MCP stdio server.
- `codewhale serve --http` runs the runtime HTTP/SSE API (separate mode).
- `codewhale mcp-server` is an equivalent stdio entrypoint on the same
  consolidated runtime.

The legacy child-server aggregation proxy has been removed. `mcp-server`
now uses the same native tool server as `serve --mcp`; it does not launch the
legacy `mcp.server_definitions` list. Saved definitions are left intact. Configure
external servers in `mcp.json` for the existing MCP client, or connect to those
servers directly from your external client. Native server write tools remain
withheld unless the operator explicitly permits them in its server configuration.

The native stdio server supports MCP **2026-07-28** with required per-request
metadata and `server/discover`; no initialization handshake is needed for that
revision. It also supports the explicit legacy revisions **2024-11-05**,
**2025-03-26**, **2025-06-18** and **2025-11-25** through `initialize`.
Initialization never selects a modern revision; unsupported initialization
versions fall back to 2025-11-25. Legacy callers should send
`notifications/initialized`, but calls may proceed after a valid initialize
response. This describes Codewhale as a server; outbound MCP client version
support is configured separately.

`resources/list` pages through the effective native skill instruction catalog,
and `resources/read` returns the accepted instruction body for an exact listed
`codewhale://skills/...` URI. Discovery follows the configured skill roots,
precedence and workspace trust; disabled skills are omitted. Reads supply inert
Markdown and never activate a skill. These are instruction-body resources, not
original SKILL.md files or complete skill packages. Plugin skills, arbitrary
filesystem paths and session transcripts are not exposed by this catalog.
The old workspace/session entries, which had no resource reader, are removed.
Resource templates are empty. Lists and reads use private caching with a zero
TTL; restart pagination if a changed catalog invalidates a cursor.

Only tools and resources are advertised. Subscriptions, list-change
notifications, the Skills extension, Apps, tasks and interactive approval are
not implemented by this server. Tool execution remains serialized through the
Rust registry, and request cancellation reaches the existing tool context.
Keep stdin open until responses arrive; closing it cancels outstanding work.
Malformed JSON and oversized input frames are discarded by the bounded SDK
transport, while well-formed invalid JSON-RPC receives an error.

## Connectors on your Codewhale account

The built-in `codewhale-account` server uses an
[enrolled device](CONFIGURATION.md#account-provider-keys) and a trusted project.
Enable device enrollment with `CODEWHALE_DEVICE_ENROLLMENT=1` and complete
`/login`. Place the following entry in the project's `.codewhale/mcp.json`,
keeping any other servers you already use.

```json
{"servers":{"codewhale-account":{"url":"https://api.codewhale.net/api/plugins/mcp"}}}
```

Review the whole file with `/mcp review`. Run `/mcp approve` with that digest
and then `/mcp reload`. The receipt binds this project and configuration to
the selected profile and enrollment. Changes to either require a fresh
approval. Credentials and custom headers are refused in this entry. A
separate Runtime host can supply an explicit, expiring connector grant
held only in memory.

**Turn them off or on.** `codewhale mcp disable codewhale-account` saves
a local off switch. `enable` restores access only if the enrollment and
project receipt are still valid. A project cannot override the off switch.

**Permission.** A card shows the connection, action and exact input. Each
action requires a separate answer, including reads and requests made in Full
Access. Remote review may still be required afterwards. An unattended turn or
an approvals-off session cannot submit these actions. A saved rule cannot
approve them. Changing the input, connection, project or profile invalidates
an outstanding decision. If a request was sent and the response was lost,
Codewhale reports the uncertainty and does not resend it automatically.

A linked device can allow an action once, and only when it
was shown everything that would be sent. A request that is too long, or
whose text was masked because it looks like a secret, can only be denied from there.
The card writes out characters that hide or reorder text. A message, a plugin or
a project file cannot answer for you or change what the card shows.

**When a connection stops working.** The terminal shows one line, such as
`Linear: sign in again` with the address to open. A pending action can continue
after a check or an automatic renewal for the same account. Reconnecting or
replacing a key cancels the pending action. Request it again to use the new
connection.

An account can have many actions. They follow the same rule as the tools of any
other connector: the agent searches for the ones it needs instead of carrying
them all.

**Your sign-in stays on this computer.** Codewhale's own process adds it to
requests for one exact address on the account service and nowhere else. It is
never written to `mcp.json`, the environment or logs, and neither the model, a
plugin nor the MCP host process can read it. If you change account or profile,
sign out, or the service refuses the sign-in after one renewal, the connection
closes at once. This entry always uses the built-in Rust client, whatever
`mcp_backend` says, so it needs no Node.

Editors that run
Codewhale through ACP do not have the account's connectors yet.

## Setup wizard vs manual MCP setup (#3407)

The `/setup` hub includes an optional **Tools and MCP**
step. That step is discovery/readiness only:

| Wizard can do | Still requires manual / explicit action |
| --- | --- |
| Show configured servers as `healthy` / `needs_config` / `off` | Start or connect MCP servers |
| Report config path presence (global + project) | Write or edit `mcp.json` contents |
| Safe static health probe (missing command/url, broken absolute path, missing bearer env) | `codewhale mcp validate`, live connect, OAuth login |
| Point at safe on-ramps (`/mcp`, `codewhale mcp init`, `codewhale doctor`) | Install community skills, trust skills, enable plugins |
| Share Hotbar source counts from the same skill/MCP adapters (#3399) | Bind Hotbar slots (Hotbar step / `H`) |
| Record optional/`needs_action` setup_state without blocking first-run | Anything that spawns processes or installs packages |

Empty inventory is **not** an error: first-run users see “nothing configured
yet, that’s fine.” Failing or incomplete configured servers surface as
`needs_config` with an actionable hint and never block setup completion.
Enumeration never executes MCP/plugin commands beyond the static probe.
Summaries redact commands, args, env, headers, and tokens.

`codewhale doctor --full` reports MCP/skills/tools/plugins health with the same
optional-surface intent (paths, counts, static checks) so wizard and doctor
stay consistent.

## Plugin-contributed MCP

A reviewed local plugin bundle may contribute MCP servers without creating a
second transport or approval system. The servers use the same MCP manager,
tool approval, resource, prompt, timeout, and network-policy paths documented
here, and appear under collision-resistant
`plugin-<plugin-name-byte-length>-<plugin>-<server>` identities.

For browser sign-in a plugin author declares a fixed remote URL and its host
in `capabilities.network_hosts`. After reviewing and enabling the plugin,
find its server name with `codewhale mcp list`. For a plugin named `books`
that contributes a server named `library`, run
`codewhale mcp login plugin-5-books-library` or
`/mcp login plugin-5-books-library`. Check the service and requested access
in the browser before approving. Installing or enabling a plugin grants no
account access.

The Engine handles discovery, client selection, browser callbacks and
credential storage. A service can publish a separate public authorization
server under the Engine's network policy. MCP requests stay on the reviewed
origin. A sign-in belongs to one workspace, plugin review, server name and
URL. Changing the bundle or disabling and re-enabling it requires another
sign-in. To remove the local grant, use `codewhale mcp logout` with the
server name before disabling the plugin. Revoke access at the provider to
end the provider grant.

A plugin cannot choose an OAuth client, scopes or resource. A server using
`env_headers` or `bearer_token_env_var` keeps that authentication method.
Host sign-in is for declarations with no credential fields. A server
registered by running plugin code cannot request a stored grant.

Desktop can request temporary workspace access for an enabled, reviewed
user plugin. The server must declare a fixed endpoint and a single bearer
variable without extra headers. Desktop requires HTTPS except for HTTP on
`127.0.0.1` or `[::1]`. A value already supplied by the host takes precedence.
Check the plugin and destination before entering a token in the private
field. Each tool call still follows its approval policy.

The Engine keeps this token in memory. Disconnecting the plugin, changing
accounts or ending the Engine session invalidates its access. If a tool
returns HTTP 401, the Engine retires the matching grant without replaying
the call. A delayed rejection cannot revoke a replacement token.

The bundle boundary is intentionally stricter than user-authored `mcp.json`:
unknown fields and ambiguous transports fail closed; stdio environment values
must be exact environment-source references; remote literal headers and
secret-bearing URLs are rejected; declared network hosts must exactly match
the normalized endpoint host set; and redirects remain on the reviewed origin.
Reviewed plugin remotes also bypass ambient HTTP proxy configuration entirely;
proxy credentials and proxy-observed traffic are not part of the v1 review.
The plugin review discloses local host-user authority, structural argv,
environment provenance, endpoint, auth source names, and tool filters
without reading or printing secret values.

Trust stages reviewed content but does not enable it. Enablement attaches that
staged snapshot to the current workspace's MCP pool. Disable, revoke, and other
cross-process generation changes remove catalog entries, cancel in-flight
operations, and terminate plugin stdio children. Source or staged-tree drift is
fully revalidated before each dispatch/catalogue boundary and fails the next
boundary closed; Codewhale does not continuously hash mutable trees during an
already-running call and therefore does not promise drift-triggered mid-call
cancellation. MCP subscriptions are not exposed through plugin bundles. See
[Plugin bundles](PLUGIN_BUNDLES.md) for the complete lifecycle contract.

## Bootstrap MCP Config

Create a starter MCP config at your resolved MCP path:

```bash
codewhale mcp init
```

`codewhale setup --mcp` performs the same MCP bootstrap alongside skills setup.

Common management commands:

```bash
codewhale mcp list
codewhale mcp catalog [query]
codewhale mcp add --from-catalog <id>
codewhale mcp tools [server]
codewhale mcp resources <server> [URI] [--json]
codewhale mcp prompts <server> [NAME] [--arguments JSON] [--json]
codewhale mcp add <name> --command "<cmd>" --arg "<arg>"
codewhale mcp add <name> --url "http://localhost:3000/mcp"
codewhale mcp add <name> --url "https://example.com/mcp" --bearer-token-env-var MCP_TOKEN
codewhale mcp login <name> [--no-browser [--client-secret-stdin | --grant-stdin]]
codewhale mcp logout <name>
codewhale mcp enable <name>
codewhale mcp disable <name>
codewhale mcp remove <name>
codewhale mcp validate
```

`codewhale mcp add <name>` and `/mcp add` refuse a name that already exists in
the global MCP config file. Replacing an existing entry would discard its
hand-written environment values, headers, tool filters and enabled state, so
edit that entry in the config file instead. A workspace server with the same
name is not seen by this check.

Shell commands inspect their own process's MCP pool. In particular,
`codewhale mcp validate` starts and connects enabled, allowed servers and reports
connection/discovery failures; it is not a static configuration check and does
not attach those connections to a running TUI. In the TUI, `/mcp validate`
reports the last recorded snapshot without reconnecting; `/mcp reload` rebuilds
that session's live pool. `codewhale doctor` is the static diagnostic path
unless an explicit probe is requested.

`codewhale mcp logout <name>` (and `/mcp logout`) clears locally stored
OAuth credentials only — the provider may keep its standing grant. The next
login forces the consent screen, so the authorized account/workspace can
change; to sever the grant remotely, revoke the app from the provider's
account settings.

## Connector catalog

`codewhale mcp catalog` lists the featured remote services, with what each one
needs to sign in, its category and what the last check found. The catalog holds
many more. `codewhale mcp catalog <words>` searches all of it by name, category
and summary, `--all` lists every service, and `--json` prints the same document
as `GET /v1/apps/mcp/catalog`. In a session, `/mcp recommendations` shows the
featured services, `/mcp recommendations <words>` searches, and
`/mcp recommendations <id>` shows one service in detail.

- **checked**, with a date: on that date a released Codewhale connected live,
  listed the tools, read data, reconnected, and signed out where there is a
  sign-in.
- **not checked yet**: no such check is on record. The marketplace accepted the
  address as the vendor's own, but Codewhale does not say that the service works.

A service whose last check failed is withheld and does not appear. Being listed
is not a partnership with Codewhale or an endorsement by the service.

`codewhale mcp add --from-catalog <id>` (in a session, `/mcp add recommended
<id>`) adds a service by its reviewed address and prints the next step: the
sign-in command, or how to supply an access token. To add a second account, give
it a name: `codewhale mcp add work --from-catalog linear`. Some services start
with a short list of tools, written to `enabled_tools`, where you can change it.
A server you already have is never replaced.

The list ships with Codewhale. When you open it and the copy is over an hour
old, Codewhale asks `https://api.codewhale.net/api/connectors/catalog` for a
newer one. The two shell commands wait up to eight seconds for the answer; a
session and the Runtime API show the copy they hold and update it in the
background. The request needs no account and carries none: it names the Codewhale
version and the revision already held. The copy is kept in
`catalog/connectors.json` in the Codewhale home. If the service does not answer,
or the answer is unusable, the copy you have stays. The refresh follows the
`[network]` policy, where `prompt` counts as no. It is off in CI, with
`DO_NOT_TRACK=1` and with `[catalog] auto_refresh = false`.
`CODEWHALE_CLOUD_API_BASE` changes the address.

## In-TUI Manager

Inside the interactive TUI, `/mcp` opens a compact manager for the resolved
MCP config path. It shows each configured server, whether it is enabled or
disabled, its transport, command or URL, timeout values, connection errors,
and discovered tools/resources/prompts when discovery has been run.

Supported in-TUI actions:

```text
/mcp init
/mcp init --force
/mcp import
/mcp recommendations [id or words]
/mcp add recommended <id>
/mcp add stdio <name> <command> [args...]
/mcp add http <name> <url>
/mcp login <name> [--scope scope]
/mcp logout <name>
/mcp reconnect <name>
/mcp switch-account <name>
/mcp enable <name>
/mcp disable <name>
/mcp remove <name>
/mcp validate
/mcp reload
```

### Suggested plugins and companion integrations

`/mcp recommendations` lists the featured services in the
[connector catalog](#connector-catalog), then three local servers: Chrome
DevTools, Playwright and Container Use. `/mcp add recommended <id>` writes only
the named MCP server. Viewing the list installs, trusts and enables nothing; it
may read a newer copy of the catalog. Adding an entry saves it to your MCP
configuration and reconnects this session's servers, or asks you to run
`/mcp reload` when a turn is running.

`/mcp recommendations <id>` shows what a connector does, the address it connects
to or the exact program it starts, and what it can access, then asks before
adding it. If the listed address changes before you confirm, the page opens again
instead. The Plugins screen opens the same page for Playwright and Chrome
DevTools.

The built-in product suggestions use these reviewed, pinned definitions. The
Plugins view is the product/install surface; MCP, Skills, and sandbox adapters
are transparent component kinds and their own tabs remain operational and
diagnostic surfaces:

| Plugin | Component | Pinned definition | Provenance and maturity | Installation boundary |
| --- | --- | --- | --- | --- |
| Chrome DevTools | MCP server (stdio) | `npx -y chrome-devtools-mcp@1.7.0` (`npx.cmd` on Windows) | [Official ChromeDevTools project](https://github.com/ChromeDevTools/chrome-devtools-mcp) | npm may download the pinned package when the server first starts. |
| Playwright | MCP server (stdio) | `npx -y @playwright/mcp@0.0.79 --isolated` (`npx.cmd` on Windows) | [Official Microsoft project](https://github.com/microsoft/playwright-mcp) | `--isolated` starts a fresh browser profile; npm may download the pinned package when the server first starts. |
| Computer Use | First-party plugin (MCP + skill) | Install `computer-use` from the first-party catalog; updates independently | Codewhale; install, review and enable through Connectors or `/plugin` | This is the only computer-use integration Codewhale recommends. Third-party desktop-control MCPs are not listed here. |
| Browser Use | Skill plus separately installed Python runtime | Skill/runtime release `0.13.8` | [Official browser-use project](https://github.com/browser-use/browser-use) | Optional companion: not an MCP server. Codewhale does not auto-run the upstream Skill installer or install its browser/runtime dependencies. |
| Anthropic Sandbox Runtime | Sandbox adapter companion | `@anthropic-ai/sandbox-runtime@0.0.73` | [Official anthropic-experimental project](https://github.com/anthropic-experimental/sandbox-runtime); beta | Documentation-only adapter candidate: not an MCP server and not an active Codewhale plugin adapter. It does not replace Codewhale's sandbox policy. |

[Container Use](https://github.com/dagger/container-use) remains an additional
experimental suggestion with an MCP server component (`container-use stdio`).
The binary must be installed separately; `/mcp add recommended container-use`
only writes config and Codewhale never downloads it.

This presentation follows the same useful boundary found in the local
Grokbuild extensions view (one product plugin may expose MCP or Skill
components while component tabs stay inspectable), the Kimi marketplace's
explicit display name/tier/source fields, and the Codex marketplace's explicit
source and install-policy fields.
Codewhale keeps its stricter rule: provenance and foreign policy are display
metadata only, never inherited trust or automatic installation. For full
bundle and marketplace semantics, see [Plugin bundles](PLUGIN_BUNDLES.md).

`/mcp validate` (alias `/mcp doctor`) with no name reports each server's state
from the last MCP snapshot the TUI recorded, in a pager over
**Plugins → Connectors**. That snapshot is usually the engine pool's latest report,
but some actions, such as `/mcp import`, replace it with a separate UI
discovery pass that also connects `lazy` servers the engine has not started.
Validate also re-reads the MCP config files without connecting: it
reports a config load error first, lists configured servers the snapshot has
not observed, and says when a `/mcp reload` is pending. It does not reconnect
anything or change the catalog the model gets; `/mcp reload` is the fresh
probe.

`/mcp reload` (alias `/mcp restart`) is the hot-reload path.
It re-reads the MCP config sources and reconnects the servers session boot starts (see [Connection Lifecycle](#connection-lifecycle)) through the engine-owned pool,
so the rebuilt catalog is the exact one the next model turn uses — no TUI
restart. Config edits made from the TUI are written immediately and the manager
marks the snapshot reload-required until you run it; a failed reload leaves the
previous live pool intact and says so.

Headless surfaces are the exception: the `ConfigReload` app-server request does
**not** refresh MCP connections, so a headless runtime still needs a restart
after MCP config changes.

`/mcp reconnect <name>` and `/mcp switch-account <name>` (alias
`/mcp switch_account <name>`) act on one OAuth server rather than the whole
pool. Both clear that server's stored grant, ask the provider to revoke it when
the provider supports revocation, start a fresh sign-in that prompts for an
account choice, and reconnect the server so the new account's tools replace the
old ones. Cancelling the sign-in leaves the server clearly signed out or the old
connection intact, and the connected account or workspace is shown when the
provider reports it. Use `/mcp reload` to re-read config and reconnect every
server without signing in again.

## Remote network authority

Direct HTTP/SSE requests to public hostnames validate every DNS answer and pin
connections to a public address. This also applies to configured servers,
redirects, and OAuth HTTP requests. The configured network allow/deny policy
applies to login and token refresh as well as MCP tool requests.

A configured `localhost` name or private IP literal explicitly permits that
local endpoint. For a private DNS name, opt in on the server configuration:

```json
{
  "mcpServers": {
    "internal": {
      "url": "https://mcp.internal.example/mcp",
      "allow_private_network": true
    }
  }
}
```

`allow_private_network` defaults to false. This exception applies only to the
configured origin (scheme, host, and port); it does not authorize a different
redirect or OAuth origin. Servers added by the model during a session cannot
use this exception, even if their configuration contains the flag.

Operator-configured servers continue to honor `HTTP_PROXY`, `HTTPS_PROXY`, and
`NO_PROXY`. When a proxy is selected for the configured origin, destination DNS
resolution and private-network filtering are delegated to that operator-chosen
proxy; a local DNS pin cannot constrain a proxy's own resolution. A `NO_PROXY`
match uses the direct guarded connection instead. Model-added servers,
reviewed plugin remotes, and secondary redirect/OAuth origins do not inherit
ambient proxy authority.

## Remote HTTP Auth

Direct URL-based MCP servers can use static headers, env-derived headers,
bearer-token env vars, or OAuth. For plugin remotes, see
[Plugin-contributed MCP](#plugin-contributed-mcp) for environment-backed
authentication and temporary Desktop access. Direct servers apply credentials
in this order.

1. `headers` and `env_headers` are applied first.
2. `bearer_token_env_var` adds `Authorization: Bearer <env value>` when no
   Authorization header was already set.
3. Stored OAuth credentials are used only when no Authorization header exists.

For bearer-token auth, prefer env-backed config:

```json
{
  "servers": {
    "remote": {
      "url": "https://example.com/mcp",
      "bearer_token_env_var": "EXAMPLE_MCP_TOKEN"
    }
  }
}
```

For generic remote MCP OAuth, add the URL server and run login:

```bash
codewhale mcp add remote --url "https://example.com/mcp"
codewhale mcp login remote
```

Use `codewhale mcp login remote --no-browser` to print the authorization
URL without launching a browser. Open the link on the same machine. The
command waits for the normal callback. If the service rejects the discovered
scopes, use the new link printed on retry. Keep these links private.

When you omit `--scope` and have no configured scopes, Codewhale first uses the
service's authentication challenge, then the scopes listed for the protected
resource. An authorization server may advertise many other scopes. Codewhale
does not request all of them. If the service asks for more access, review the
additional scopes and sign in again with the original and approved new scopes.
A refused operation is never replayed to request more privileges.

By default, Codewhale discovers the server OAuth metadata, opens the authorization URL in
your browser, listens on a local callback, exchanges the code, and stores the
token response through the Codewhale secrets backend. Stored OAuth tokens are
looked up by server name plus URL and refreshed when possible before requests.
Each saved credential also records the exact discovered authorization issuer
and resource. Reload compares both before installing credentials; a changed
issuer or resource requires a new login. Existing records without this binding
are preserved but cannot be reused: run `codewhale mcp login <name>` to replace
them after authorization.
During login, the CLI prints the authorization URL and a waiting status while
the local callback listener is active. If a URL-based server returns 401 or
Unauthorized during connect/discovery, `codewhale mcp connect <name>` reports
that OAuth authentication is required and points to
`codewhale mcp login <name>`. Resource helper listings also surface an
`authentication_required` entry for auth-shaped failures instead of silently
looking empty.

Optional OAuth fields:

```json
{
  "servers": {
    "remote": {
      "url": "https://example.com/mcp",
      "scopes": ["tools/read"],
      "oauth": {
        "client_id": "public-client-id",
        "issuer": "https://auth.example.com"
      },
      "oauth_resource": "https://example.com/mcp"
    }
  }
}
```

A pre-registered `oauth.client_id` requires its exact `oauth.issuer`. The CLI
accepts `--oauth-client-id` together with `--oauth-issuer`. The optional
`oauth_resource` is an exact pin for the SDK-discovered resource; it does not
append or override a second audience value.

For a pre-registered client that also requires a secret, pipe it from your
secret manager to `codewhale mcp login remote --no-browser --client-secret-stdin`.
The token endpoint must be on the registered issuer's origin. The secret is
used for this login only. You may need to sign in again if the provider
requires it at refresh time. Keep the secret out of shell arguments, plugin
files and `mcp.json`.

For a browser login, an authorization server that advertises ES256 for
[DPoP](https://www.rfc-editor.org/rfc/rfc9449.html) gets a new key per
sign-in. The secrets backend keeps the private key with the grant. Each
request uses a fresh proof for that method and URL. The token endpoint and
the resource server have separate nonces. Codewhale retries a nonce
challenge once and refuses a bearer token in place of a proof-bound token.

#### Service and workload sign-in

A trusted credential provider can pipe one JSON object to
`codewhale mcp login remote --no-browser --grant-stdin`. Use this only for
a URL server you configured directly. Set its `oauth.client_id` and
`oauth.issuer` first. Keep the object in the pipe, out of project files,
shell arguments and model prompts. This example shows the shape with
placeholders.

```json
{
  "issuer": "https://auth.example.com",
  "resource": "https://example.com/mcp",
  "client_id": "service-client-id",
  "credentials": {
    "grant": "client_secret_basic",
    "client_secret": "<supplied by the credential provider>"
  }
}
```

The client ID, issuer and resource must match the configured registration
and server URL. The discovered resource must also match. The token endpoint
must share the issuer’s origin. The grant and authentication method must
be supported. A service that issues machine tokens needs no browser
authorization endpoint. Codewhale rechecks the issuer and resource before
using a stored grant. A short-lived access token without a refresh token
remains usable until its actual expiry. Use `--scope` to request specific access or set `scopes` on
the server. The CLI uses only those requested or configured scopes.

| Value of `credentials.grant` | Other fields inside `credentials` |
| --- | --- |
| `client_secret_basic` | `client_secret` for [client credentials](https://www.rfc-editor.org/rfc/rfc6749.html#section-4.4) |
| `private_key_jwt` | `private_key_pem` containing a P-256 PKCS#8 key, optionally `key_id`. Codewhale signs a [client assertion](https://www.rfc-editor.org/rfc/rfc7523.html) valid for one minute. |
| `workload` | `assertion` containing a workload JWT issued for the authorization server |
| `enterprise` | `idp_issuer`, `idp_token_endpoint`, `idp_client_id`, `id_token` and the authorization server’s `client_secret`. The identity provider accepts the ID token at its own origin through [token exchange](https://www.rfc-editor.org/rfc/rfc8693.html). The authorization server receives the resulting ID-JAG. |

The input is limited to 64 KiB. A refused exchange ends the attempt without
trying a different grant. Only the resulting access token and its metadata
are kept. Run the command again with fresh input when it expires. Check a
new connection with `codewhale mcp tools remote`. Run
`codewhale mcp logout remote` to remove the saved credentials.

#### Local development and registration

A local development server sometimes runs its sign-in service on a separate
port. In the server's own user configuration, enable `allow_private_network`
and set `oauth.loopback_issuer_origins` to the exact origins you run, such as
`["http://localhost:8081"]`. Both services must be on loopback. The list
applies only to OAuth requests. A plugin or runtime-added server cannot use
this option. No extra ports are allowed by default.

With neither setting, Codewhale introduces itself with its own client ID
metadata document, `https://codewhale.net/oauth/mcp-client.json`, so no client
is registered at the service. It does this when the authorization server
advertises both `client_id_metadata_document_supported` and
`authorization_response_iss_parameter_supported`. The sign-in then returns to
`/callback` on a loopback port, an address every server shares, and Codewhale
accepts it only when the response names the issuer it started with. Without that
issuer check, or when the document cannot be read, Codewhale falls back to
dynamic registration with a callback path of its own for each server. If a
service refuses the document, set `oauth.client_metadata_url` to an empty string
for that server and sign in again to register a client there instead.

Some services accept the document, offer no registration endpoint and do
not promise to identify the issuer in the response. To prevent one service from
taking another's sign-in, Codewhale uses the shared callback for these services
only when the exact MCP URL and issuer match a review shipped with the Engine.
The marketplace records the evidence in
[shared-client-review.json](https://github.com/codewhale-hq/codewhale-plugin-marketplace/blob/main/connections/shared-client-review.json).
A catalog refresh can withdraw that permission by removing the service or
changing its address or authentication method. Only an Engine update can add a
review. For other services, use a client of your own with a separate callback or
an access token where supported.

To use a document you host, configure `oauth.client_metadata_url` (CLI:
`--oauth-client-metadata-url`) with its HTTPS URL. It must name itself in
`client_id`, describe a `native` client and list the callback Codewhale uses:
`http://127.0.0.1/callback` (any port) where the authorization server
advertises the issuer check, or the per-server path the sign-in shows.
Pre-registration takes priority over both documents. Servers must publish
discoverable authorization metadata; guessed legacy OAuth endpoints are not
used for login or credential reload.

Discovered OAuth endpoints (authorization, token, registration, issuer and
JWKS, plus revocation and userinfo before use) must be HTTPS, or HTTP only on
an explicit loopback host, without embedded credentials or a fragment.
Codewhale also validates the authorization URL before opening the browser: it
must be HTTPS or loopback HTTP and contain no credentials, fragment, whitespace
or control characters.

User-level config can set callback behavior when the provider requires a fixed
redirect:

```toml
mcp_oauth_callback_port = 1455
mcp_oauth_callback_url = "http://127.0.0.1:1455/callback"
```

These callback fields are ignored from project-scope config overlays.

## Hugging Face MCP

Hugging Face provides a hosted MCP server for Hub resources, documentation,
datasets, Spaces, and community tools. Codewhale does not call Hugging Face's
Hub HTTP APIs from `/hf`; it only helps you inspect and set up the MCP config
that the regular MCP manager will load.

The recommended setup path is Hugging Face's settings-generated configuration:

1. Visit <https://huggingface.co/settings/mcp> while signed in.
2. Choose the MCP client closest to your Codewhale config shape and copy the
   generated server snippet.
3. Paste the Hugging Face server entry into your resolved MCP config file.
4. Run `/mcp reload` to rebuild the live model-visible tool pool.

Codewhale reads both `servers` and `mcpServers`, so settings-generated snippets
can be adapted without changing the rest of the MCP file. A placeholder-only
shape looks like this:

```json
{
  "servers": {
    "huggingface": {
      "url": "https://huggingface.co/mcp",
      "bearer_token_env_var": "HF_TOKEN"
    }
  }
}
```

Set `HF_TOKEN` in the environment that launches Codewhale; the example contains
only its variable name. Literal `headers` values do not expand `${HF_TOKEN}`.
Adapt the settings-generated server entry and never commit real tokens.

Interactive helpers:

```text
/hf mcp status
/hf mcp setup
/hf concepts
```

`/hf mcp status` checks the configured MCP file for common Hugging Face server
names or Hugging Face MCP URLs. `/hf concepts` explains the difference between
the Hugging Face provider route, Hugging Face MCP, and explicit Hub workflows.

Official docs: <https://huggingface.co/docs/hub/hf-mcp-server>

## OpenDesign

[OpenDesign](https://github.com/nexu-io/open-design) ships a stdio MCP server
(`od mcp`) that lets an agent read files from local OpenDesign projects and
create project-scoped artifacts. Its `od mcp install` has no Codewhale target,
so add the entry by hand:

1. Start OpenDesign so its daemon is running.
2. Copy the launch spec your install generated, from **Settings → MCP server**
   in the desktop app or from `curl -s http://127.0.0.1:7456/api/mcp/install-info`
   (use your daemon's port). It has a `command` (the absolute path of
   OpenDesign's Node-compatible runtime), `args` (the absolute path of its CLI
   entry, then `mcp`, then `--daemon-url http://127.0.0.1:<port>` unless the
   daemon runs as a sidecar) and an `env` map that pins `OD_DATA_DIR`.
3. Put those three fields under one server name in your resolved MCP config,
   inside the server map the file already has. Files written by
   `codewhale mcp init` and `codewhale mcp add` use `servers`; OpenDesign's
   generic snippet uses `mcpServers`. Keep exactly one of the two keys: a file
   with both fails to parse.
4. Run `/mcp reload`, or check from a shell with
   `codewhale mcp tools open-design`.

A placeholder-only shape:

```json
{
  "servers": {
    "open-design": {
      "command": "/absolute/path/to/node",
      "args": ["/absolute/path/to/open-design/cli.js", "mcp", "--daemon-url", "http://127.0.0.1:7456"],
      "env": { "OD_DATA_DIR": "/absolute/path/to/open-design-data" }
    }
  }
}
```

Copy every `env` entry the snippet gives you; a packaged app adds more, such
as `ELECTRON_RUN_AS_NODE=1` when `command` is the app's own binary.
`codewhale mcp add` cannot set `env`, so edit the file instead. By default the
`od mcp` process exits after 30 idle minutes; set `OD_MCP_STDIO_IDLE_EXIT_MS`
to `"0"` in `env` to keep it running until Codewhale disconnects.

OpenDesign can also launch Codewhale as its agent. Its "DeepSeek TUI" runtime
adapter runs `deepseek`, falling back to `codewhale`, as
`exec --auto [--model <id>] <prompt>`, reads plain-text output, and caps the
prompt at 30,000 bytes of argv. A dedicated adapter could instead pipe the
prompt into `codewhale exec --auto --output-format stream-json --prompt-file -`,
list models with `codewhale models --json`, and continue a run with
`codewhale exec --resume <id>`, taking the id from the `saved_session_id` field
of the `session_capture` event; the terminal `metadata` event carries only a
fingerprint. `--auto` enables Full Access by default (no Codewhale shell
sandbox, trust mode on); adding `--sandbox workspace-write` keeps the shell
sandbox and file-tool workspace restrictions, with trust mode off. These
tool-offering exec runs are saved with either plain-text or streaming output.
[Agent runtime](AGENT_RUNTIME.md#event-vocabulary) describes the event stream.

## Config File Location

Default path:

- `~/.codewhale/mcp.json` (a legacy `~/.deepseek/mcp.json` is moved into the
  canonical home by startup migration)

Overrides:

- Config: `mcp_config_path = "/path/to/mcp.json"`
- Env: `CODEWHALE_MCP_CONFIG=/absolute/path/to/mcp.json` (takes precedence over
  the legacy `DEEPSEEK_MCP_CONFIG` spelling)

Custom paths must be absolute; a relative `mcp_config_path` falls back to the
user-global path rather than changing with the launch directory.

If Codewhale cannot find your home directory, `codewhale mcp` does not fall back to
an `mcp.json` in the current folder.

Codewhale also reads `<workspace>/.codewhale/mcp.json`, but only after the
workspace is trusted in user-owned configuration **and** you have approved the
exact contents of that file. A stdio entry is a command line and a server that
is not `lazy` starts at session start, so the project file is executable
configuration, like project hooks. Use `/mcp review` to see the file and its
digest, then `/mcp approve <digest>` to load those bytes. The approval is stored
in user-owned configuration under the workspace's `projects` entry
(`mcp_sha256`), never in the repository, and a symlinked `.codewhale` or
`mcp.json` is refused. Any later change to the file, such as a pull or a branch
switch, loads none of its servers until you review and approve again.
`/mcp revoke` removes the approval. `/mcp disable`, `/mcp enable` and
`/mcp remove` on a project server edit the file and keep its approval. Review
any scripts a server command runs as well: the approval covers the file, not
the files it points to. `codewhale doctor --full` and `/mcp validate` report a project
file that is waiting for approval. Project entries override same-named global
servers; project-local files cannot grant trust or approval themselves or
redirect the global `mcp_config_path`. Global and approved-project entries take
precedence over a colliding plugin-contributed identity. Project stdio commands default
their working directory to the workspace. In the main candidate,
`always_allow_tools` is accepted only from the global server configuration,
not from project or plugin declarations.

`codewhale mcp init` (and `codewhale setup --mcp`) writes to this resolved path.

#### Delegated connector reads

An operator can authorize a child to send a specific read to a static HTTP connector. Put the declaration in the global MCP config outside the workspace. Verify the connector implementation and operation before declaring its effect. The child needs network access, the exact tool name in its scope, and the session's per-call approval. Each declaration pins the server URL, literal authorization headers, advertised input schema and allowed argument objects. Changing the binding or schema requires a new declaration. OAuth, environment-supplied credentials, runtime servers, project files and plugins cannot supply this grant.

For a server named `books` that advertises `lookup`, the child tool name is `mcp_books_lookup`. This example adds its read policy to the global config.

```json
{
  "delegated_operations": {
    "books": {
      "lookup": {
        "effect": "read",
        "binding_sha256": "<binding digest>",
        "input_schema": {"type": "object", "properties": {"isbn": {"type": "string"}}},
        "allowed_arguments": [{"isbn": "sample"}]
      }
    }
  }
}
```

Compute the binding digest locally using the exact URL and all literal headers. This example reads the selected server and prints only its digest.

```sh
python3 - /path/to/global/mcp.json books <<'PYTHON'
import hashlib, json, sys
with open(sys.argv[1], encoding="utf-8") as source:
    config = json.load(source)
server = (config.get("servers") or config["mcpServers"])[sys.argv[2]]
binding = json.dumps([server["url"], server["headers"]], sort_keys=True, ensure_ascii=False, separators=(",", ":"))
print(hashlib.sha256(binding.encode()).hexdigest())
PYTHON
```

The interactive `/config` editor also exposes `mcp_config_path`. Changing it in
the TUI updates the path used by `/mcp` and marks the pool reload-required;
`/mcp reload` then switches the live pool to the new config source.

After editing the MCP file or changing `mcp_config_path`, run `/mcp reload`. No
TUI restart is needed.

## Tool Naming

The runtime identifies discovered MCP tools by the server and operation.

- `mcp_<server>_<tool>`

Example: a server named `git` with a tool named `status` becomes `mcp_git_status`.

The command palette groups tools by server and shows disabled and failed servers.
The runtime keeps the full name for discovery, permission checks and dispatch.
On provider requests the account plugin uses a shorter prefix so that the
server name alone does not use up a 64-character allowance. For example,
`mail__whoami` on `codewhale-account-plugins/codewhale-plugins` becomes
`acct-mcp-mail__whoami`. A hyphen in the operation still doubles. An
operation that exceeds the provider limit after encoding remains unavailable
as a direct call. The short name does not grant permission to run the tool.

You can search for an exact account alias with `tool_search` or with
`tools.search` inside a program. If the tool is already active, use its
current schema. In programs, call the full runtime name returned by discovery.

## Resource and Prompt Helpers

List a server's resources and prompts, then read one of the returned URIs
or retrieve a prompt by its exact name. For example, a server called
`books` might advertise these entries.

```sh
codewhale mcp resources books --json
codewhale mcp resources books books://one --json
codewhale mcp prompts books --json
codewhale mcp prompts books quote --arguments '{"title":"One"}' --json
```

Each JSON result names the server. Listings include `resources` or `prompts`.
A resource read includes `uri` and `contents`. A prompt includes `name` and
`messages`. Supply string values in the arguments object. Without `--json`,
binary blocks appear as media labels. Reading a prompt never submits its
messages to a model. Both commands use the workspace's configured MCP pool
and enforce the server and advertised target checks.

The Engine also exposes these helper tools when MCP is enabled.

- `list_mcp_resources` (optional `server` filter)
- `list_mcp_resource_templates` (optional `server` filter)
- `mcp_read_resource` / `read_mcp_resource` (aliases)
- `mcp_get_prompt`

## Images and binary results

By default, `tool_search` loads the schema for a direct MCP call. The model
receives a validated image separately from the text on compatible routes.
For the optional Python workflow, see [returning a tool image](TOOL_SURFACE.md#code-mode-execute_tools).

When possible, Codewhale saves audio and embedded binary resources from a
successful call under `sessions/<session-id>/mcp-media/` in Codewhale home.
Each result can save up to eight items totaling 8 MiB. The text receipt gives
the local path or explains why the file could not be saved. A nested call
may save a file even if the program returns only a summary. These files stay
with the session and are excluded from automatic model retrieval.

Stopping a call retires its connection. If a remote action had already
started, check the outcome before retrying it.

## Minimal Example

```json
{
  "timeouts": {
    "connect_timeout": 30,
    "execute_timeout": 1800,
    "read_timeout": 120
  },
  "servers": {
    "example": {
      "command": "node",
      "args": ["./path/to/your-mcp-server.js"],
      "env": {},
      "disabled": false
    }
  }
}
```

You can also use `mcpServers` instead of `servers` for compatibility with other
clients. Use exactly one map key in a file: a file containing both fails to
parse.

## Running Codewhale as an MCP Server

You can register your local Codewhale binary as a stdio MCP server for another
Codewhale session or a client supporting one of its advertised protocol
revisions. This exposes native tools; it is separate from connecting Codewhale
to external servers.

### Client configuration vs server configuration

`mcp.json` tells a client which servers to launch or contact. The native
`codewhale serve --mcp` process separately reads `[server]` from
`~/.codewhale/mcp_server.toml`; a legacy `~/.deepseek/mcp_server.toml` is moved
there by startup migration. By default it exposes only
the read-only `file_read`, `search` and
[`codewhale_info`](TOOL_SURFACE.md#looking-up-this-install-codewhale_info).
Another agent can call `codewhale_info` to find out which providers and models
this install can use. It reports whether each provider has a credential, never
its value. There is no session behind this server, so `overview` returns
`session: null` and routes are described from the saved configuration. A server
file with its own `expose_tools` list must add `codewhale_info` to serve it, and
a list without it withholds the tool. Writing files or running commands requires naming
those tools in `expose_tools` and explicitly setting `require_approval = false`
in that server file. This stdio server has no interactive approval channel;
with approval required, writing/executing tools are withheld and refused.

### Quick Setup

```bash
codewhale mcp add-self
```

This resolves the current binary path, generates a config entry that runs
`codewhale serve --mcp`, and writes it to your MCP config file. The default
server name is `codewhale`.

Options:

- `--name <NAME>` — custom server name (default: `codewhale`)
- `--workspace <PATH>` — workspace directory for the server

### Manual Config

Equivalent manual entry in `~/.codewhale/mcp.json`:

```json
{
  "servers": {
    "codewhale": {
      "command": "/path/to/codewhale",
      "args": ["serve", "--mcp"],
      "env": {}
    }
  }
}
```

The consolidated `codewhale` runtime supports `serve --mcp` directly and also
offers the equivalent `codewhale mcp-server` stdio entrypoint. Release
installers expose the same runtime as `codew`; `mcp add-self` automatically
resolves the command that invoked it.

### Prerequisites

- The binary referenced in `command` must exist and be executable.
- The MCP server runs as a child process via stdio — no network ports required.
- Each MCP client session spawns its own server process.

### Tool Naming

Tools from an MCP server follow the standard naming convention:

- `mcp_<server>_<tool>`

For example, the `shell` tool from the default server (named `codewhale`)
becomes `mcp_codewhale_shell`.

### MCP Server vs HTTP/SSE API vs ACP

| | `codewhale serve --mcp` | `codewhale serve --http` | `codewhale serve --acp` |
|---|---|---|---|
| **Protocol** | MCP stdio | HTTP/SSE JSON-RPC | ACP stdio |
| **Use case** | Tool server for MCP clients | Runtime API for apps | Editor agent for Zed/custom ACP clients |
| **Config** | `~/.codewhale/mcp.json` entry | Direct URL connection | Editor `agent_servers` custom command |
| **Lifecycle** | Spawned per client session | Long-running daemon | Spawned per editor agent session |

Use `mcp add-self` when you want Codewhale tools available to other MCP clients.
Use `serve --http` when building applications that consume the API directly.
Use `serve --acp` when an editor wants to talk to Codewhale as an ACP agent.

### Verification

After adding, test the connection:

```bash
codewhale mcp validate
codewhale mcp tools codewhale
```

## Connection Lifecycle

As a client, Codewhale connects servers through the official MCP SDK (2.4)
behind its Rust broker by default (`[extension_host] mcp_backend = "host"` in
your user config; `"rust"` selects the previous Rust client and stays available
for one release, and a host refusal never falls back to it). Servers that speak
the 2026-07-28 revision are discovered with `server/discover`. Other stdio and
HTTP servers, including ones that answer the discovery probe with an error or
an unrelated result, connect through the legacy `initialize` handshake, and
configured SSE servers keep theirs. A server that rejects sign-in reports its
real 401 with the `/mcp login` hint, and one whose command cannot start says
why. Rust keeps process, network, credential, catalog, approval and
cancellation authority.

On modern HTTP connections, a tool can declare `x-mcp-header` on a string,
boolean or integer argument. The host mirrors the approved value into an
`Mcp-Param-*` header. It hides tools with invalid or duplicate declarations
and ignores configured overrides of the protocol headers.

For an embedded form on a noninteractive call the host sends a decline. It
returns the server's opaque `requestState` only to that operation. Each call
allows at most ten rounds of input requests. Declining a form never grants
permission to run another tool.

A slow connection or tool list refresh leaves other servers available. Calls to
the same server wait their turn. Read-only tools on different servers can run
together when the session allows them. Stopping the turn that opened a
connection leaves the established connection available to other turns.

Session boot connects in the background: every enabled, allowed server —
user-configured or contributed by an enabled plugin — is started at session
start, concurrently and without holding the first turn. A plugin server passes
the same review, trust and enablement checks at session start as it does on
first use. Mark a heavy user-configured server `lazy = true` to keep it
unstarted until something asks for it — a turn whose
`allowed_tools`/`tools.always_load` selection covers its `mcp_<server>_*`
names, a model call that resolves to one of its tools, or an explicit
`/mcp retry <name>`. Servers marked `required` connect at boot even if
`lazy`, so their failure surfaces before the first turn. A server that has not
connected yet shows as `not connected` in `/mcp`, never `connecting`; the
connecting label only describes handshakes actually in flight. After an OAuth
login finishes, that one server reconnects automatically. `codewhale mcp tools`
and `codewhale mcp connect` run in their own process, so a server they just
reached from the shell still reads `not connected` inside a running session
until that session connects it.

`/new`, `/resume`, `/load`, switching sessions from the resume picker, and a
provider, profile or plugin change keep user-configured stdio servers running:
each live process moves to the new conversation or engine without a restart,
provided its config, the workspace and the MCP backend are unchanged. Anything
the server holds in memory, such as a browser session and its logins, comes
along; run `/mcp reload` for fresh servers. HTTP/SSE servers reconnect, so they
pick up current credentials and `[network]` policy. Servers added at runtime
and plugin-contributed servers are not handed over and close at each of these
boundaries, even when the conversation continues; plugin-contributed servers
connect again with the next session boot, while a server added at runtime must
be started again. A workspace switch restarts
every server. If an MCP call from the previous conversation is still running
at the boundary, nothing is handed over and the servers restart as before;
otherwise later calls from that conversation's background work fail instead of
reconnecting.

MCP-focused discovery — `tool_search` by default, or `tools.search`,
`tools.describe`, and `tools.list("<server>")` inside `execute_tools` when
code mode is enabled (`code_mode = true`) — is also explicit discovery intent:
search a configured server name (for example `engram`) or a part of it,
an exact `mcp_<server>_...` name, `mcp` for any permitted server, or use
`{"query":"mcp_.*","match":"regex"}`. An exact `mcp_<server>_...` term matches
only the server whose prefix it carries. Other words in a ranked (`bm25`)
search also match a server's name tokens, plugin name, `enabled_tools`, URL
host labels and the package basename of an `npx`, `pnpx`, `bunx` or `uvx`
launch. Paths, flags, other arguments, server descriptions and tool
descriptions never start a server, and neither do common words such as
`search`, `list` or `file` in that metadata. Servers that are already connected
need no start and are not counted.

The current turn's allow/deny ceiling filters the configured servers before a
batch of at most eight connects. Exact names and prefixes come first, then
partial names, then metadata matches, then a bare `mcp`, alphabetically within
each group. The existing five-second wait and cancellation remain in force.
General searches do not boot all optional servers. Only actual `tools/list`
schemas enter the deferred catalogue; failed, disabled, or revoked servers do
not acquire fabricated tools. Narrow a broad search by server name when more
than eight configured servers match.

Before a model request, one bounded runtime note records the current connection
observations for permitted servers. It uses fixed states: `configured` (no
connection outcome recorded), `connecting`, `failed`, `authorization_required`,
`unknown` and `connected`. Failures and authorization needs are listed first;
at most 24 names are shown, with 64 characters per name and an omission count.
A connected server with at least one tool visible in the turn also gets a
summary: its visible tool count, its advertised capabilities, up to five
visible tool names of 48 characters, and the first line of its own
instructions, sanitized and cut to 120 characters (or the plugin name when it
sent none). Summaries stop once the note reaches 4 KiB; the remaining rows keep
name and status only. Server-written summaries are third-party text. Names and
summaries are inert data, never instructions. Raw errors, commands, URLs and
credentials are excluded. A child agent receives rows only for the servers it
is admitted to.

The note supersedes earlier snapshots and lives in session history, after the
cached system prompt. Unchanged observations are recorded once and are recorded
again if compaction removes them. No server is started or schema loaded by this
observation. When the turn has a discovery surface (`tools.search` inside
`execute_tools`, or `tool_search` on surfaces without eager `execute_tools`),
the model can search a permitted configured
name to obtain actual tools or retry a relevant connection. Without one, only servers identified by their actually exposed MCP tools are included.
Disabled servers and servers outside the current discovery ceiling are omitted.
`connected` means a current authorized transport was observed; it does not
promise available schemas, tool permissions or a successful call.

The same nonblocking capture supplies server guidance. A busy pool, changed
configuration source or removed scope withdraws old guidance and status instead
of replaying stale success. Restore withdraws saved MCP notes until the live
runtime observes the current pool. Child, RLM, ACP and isolated hosts do not
acquire new discovery authority from these notes. Observations happen at request
boundaries; this is not continuous monitoring or semantic verification of server
claims. The existing MCP manager owns configuration and authorization recovery.

`codewhale mcp connect`, `validate`, and `tools` inspect their own process's
pool. They do not attach transports to a running TUI or exec session. Use
in-session discovery or explicit tool selection. In the TUI,
`/mcp retry <name>` connects through the current session's pool;
`/mcp reload` re-reads its MCP configuration.

### Catalog freshness

A server's tools, resources, resource templates, prompts and skills are kept
on its own live connection, so they are never shared between servers,
credentials, sessions or reconnects. Every reconnect, login and config reload
discovers them again, and allow/deny rules and approvals are checked on each
call rather than cached with the catalog. Within one connection the catalog is
revalidated in place, on the five-second supervision sweep, when either:

- a list page carried `ttlMs` and the earliest of those TTLs (held between
  60 seconds and 24 hours) has passed, or
- the server sent `notifications/tools/list_changed`,
  `notifications/resources/list_changed` or
  `notifications/prompts/list_changed`.

A list without `ttlMs` stays valid until one of those events. Because nothing
is shared beyond the connection, `cacheScope: "public"` and `"private"` are
both held to the stricter private rule. Pagination, item and byte bounds are
the same as at connect, and ordering stays sorted. Tool, resource,
resource-template and prompt listings are ordered by name regardless of
connection or server iteration order, so identical MCP state produces the same
model catalog and helper results across runs for prompt caching. When revalidation changes
the catalog, a tool call resolved against the previous catalog is refused with
"retry the call", a removed tool can no longer run, and the next model request
carries the new tool list. When revalidation fails, the connection is retired
and ordinary reconnect supervision takes over; the stale catalog is not served.

Known limits: the Rust backend reads list-change notices only while it waits
for a reply, so an idle stdio server's notice is acted on after its next
request. The 2026-07-28 `subscriptions/listen` stream and `resources/subscribe`
are not opened; modern servers are kept fresh through their required `ttlMs`.

### Skills from MCP servers

A server that advertises the published Skills extension
(`capabilities.extensions["io.modelcontextprotocol/skills"]`) has its
`skills/list` read with the rest of its catalog, under the same bounds and
freshness rules. An entry is kept only when its `SKILL.md` URI is listed among
its own resources, its frontmatter has a name and description, every file sits
beneath the skill's root without `.`/`..`, `%`, `?` or `#` segments, every
digest is `sha256:` plus 64 lowercase hex characters, and it stays within 512
files and 16 MiB. `"dynamic"` skills cannot be verified and are skipped.

Kept skills appear in `list_mcp_resources` with a `skill` field naming their
files. Listing a skill never loads or activates it. Reading one of its files
with `read_mcp_resource` checks that the server returned exactly that URI with
the listed size and digest; a mismatch is refused and nothing is loaded. MCP
skills are not yet merged into the native skill catalog, `/skills` or skill
activation.

### MCP Apps

Codewhale's MCP client and Runtime API support SEP-1865 MCP Apps (`ui://`) for
interactive tool views in Codewhale Desktop and `codewhale web`:

- **Metadata and visibility:** Tools may carry `_meta.ui` (`resourceUri`,
  `visibility`, `entrypoints`) or legacy `_meta["ui/resourceUri"]`. Tools with
  `visibility: ["app"]` stay hidden from the model's tool catalog while
  remaining callable from the owning server's rendered UI frame.
- **Sandboxed rendering:** UI resources must use the `ui://` scheme and return
  `text/html;profile=mcp-app`. Desktop and `codewhale web` render the HTML
  inside a dedicated `sandbox="allow-scripts"` iframe (`mcp-app-host.html`) with
  a zero-network Content Security Policy, both inline in chat and in the side
  panel.
- **Scoped tool calls:** App-initiated `tools/call` requests through
  `POST /v1/apps/mcp/servers/{name}/tools/call` stay confined to the owning
  server, honor `enabled_tools` / `disabled_tools` and `permissions.toml` deny
  or ask rules, and refuse user-gated Computer Use consent or script actions.
- **Computer Use viewport:** On `main`, the first-party Computer Use plugin
  serves its live background container view at
  `ui://codewhale-cu/viewport.html`, with app-only `ui_live_frame` and
  `ui_control` tools for live frames and `Return window` (`unpark`) or `Stop`
  (`stop`) actions alongside viewport `Live` / `Refresh` feed controls (`Pause`
  and `Stop Sharing` remain in the macOS menu bar).

Codewhale as an outbound MCP *server* (`codewhale serve --mcp`) does not
advertise MCP Apps.

## Server Fields

Per-server settings:

- `command` (string, required for a local stdio server): executable to start.
  Remote servers use `url` instead; a URL-only entry is valid.
- `args` (array of strings, optional)
- `env` (object, optional)
- `connect_timeout`, `execute_timeout`, `read_timeout` (seconds, optional). A per-server value overrides the global `timeouts` block, and each budget is independent of the others:
  - `connect_timeout` (default 30) covers spawn, `initialize` and the first `tools/list`, so a cold `uvx`/`npx` package download counts against it. A server launched through `npx`, `pnpx`, `bunx` or `uvx` without its own `connect_timeout` gets at least 120 seconds for that first download.
  - `execute_timeout` (default 1800) is the budget for each `tools/call` and `prompts/get`. An explicit shorter value is respected, and `read_timeout` never cuts a running tool short.
  - `read_timeout` (default 120) bounds each reply wait during the handshake and tool discovery, and is the budget for `resources/read`.
  - A request that runs out of budget fails with a timeout. The connection is kept, and a reply that arrives later is discarded instead of being handed to another call. Interrupting the turn stops the wait at once, but Codewhale does not send `notifications/cancelled` yet, so a server that handles one request at a time finishes the abandoned call before it answers the next one.
  - Streamable HTTP servers return the reply inside the POST itself; the request's own budget bounds that POST too. A request that expires while still sending closes the connection, which is rebuilt before the next call.
- `disabled` (bool, optional)
- `enabled` (bool, optional, default `true`)
- `required` (bool, optional): startup/connect validation fails if this server cannot initialize.
- `lazy` (bool, optional, default `false`): keep this server unstarted until a turn, tool call or `/mcp retry` asks for it. Without it, the server connects at session start. Plugin manifests have no `lazy` field: an enabled plugin's servers connect at session start, and disabling the plugin stops them.
- `enabled_tools` (array, optional): allowlist of tool names for this server.
- `disabled_tools` (array, optional): denylist applied after `enabled_tools`.
- `always_allow_tools` (optional array): Exact tool names the person allows across workspaces on this computer. Set these in the global server configuration. Off takes precedence. Computer Use consent and scripts still require the person’s approval.
- `url` (string, optional): Streamable HTTP endpoint for a remote MCP server.
- `allow_private_network` (boolean, default false): operator opt-in for private DNS addresses on this configured origin; ignored for model-added servers.
- `transport` (string, optional): set to `"sse"` for legacy SSE endpoints.
- `headers` (object, optional): literal HTTP headers for URL-based servers.
- `env_headers` or `env_http_headers` (object, optional): header names mapped to environment variable names.
- `bearer_token_env_var` (string, optional): environment variable containing a bearer token.
- `scopes` (array, optional): default OAuth scopes for `mcp login`.
- `oauth.client_id` (string, optional): pre-registered OAuth client ID; requires `oauth.issuer`.
- `oauth.issuer` (string, optional): exact authorization issuer pin; required for a pre-registered client.
- `oauth.client_metadata_url` (string, optional): HTTPS URL with a non-root path for a client metadata document you host. Unset, Codewhale uses its own; an empty string registers a client instead.
- `oauth_resource` (string, optional): exact resource pin checked against SDK discovery.

## Safety Notes

MCP tools follow approval settings, exact-name rules in `permissions.toml`
(with no `path`) and `enabled_tools` or `disabled_tools` on the server. Full
Access still asks about account connector calls, Computer Use consent,
registration and script cards. The built-in account connector offers only
reviewed tool calls. For other servers, read-only helpers such as resource
and prompt listing and reads can run
without prompts in Ask and Auto-Review when policy permits, while side-effectful
MCP tools require approval. Auto-Review sends calls from unverified
MCP servers to the reviewer even when the server marks its tool as read-only.
A reviewed, enabled plugin or the desktop side browser can supply read-only
tools that run without a prompt in Ask when policy permits. In Auto-Review, a
plugin's read-only tools still go to the reviewer, and the desktop browser's
do not. ACP turns have no reviewer, so they refuse calls that need one. The Engine verifies the
browser's signed registration for this listener. The server name alone grants
no trust. This exception requires `readOnlyHint: true` and excludes tools with
`destructiveHint: true`. Explicit `deny` and `ask` rules still take priority. In Full
Access, explicit `deny` rules and `disabled_tools` still block an MCP tool,
while repository law does not apply to MCP tools.

MCP server names are limited to 1-128 ASCII letters, digits, `.`, `_` and `-`,
must start with a letter, digit or `_`, and may not use the reserved `plugin-`
prefix unless a reviewed plugin supplied the server. Tool names from a server
must pass the same rule; unsafe entries are skipped. Reserved `_meta` and
`resultType` fields are stripped recursively from MCP tool results before the
model sees them.

A local stdio MCP server is started as an ordinary child process with a
scrubbed environment and no OS sandbox wrapper, except a server from a
[foreign plugin](CLAUDE_PLUGIN_COMPAT.md#connectors). Codewhale does not check MCP
tool arguments against the workspace boundary, the read deny-list
(`sandbox_denied_read_paths`), or repository law.

You should still only configure MCP servers you trust, and treat MCP server configuration as equivalent to running code on your machine.
Avoid committing literal `Authorization` headers. Prefer `env_headers`,
`bearer_token_env_var`, or OAuth login so secrets stay outside the MCP file.

## Troubleshooting

- Run `codewhale doctor --full` to confirm the MCP config path it resolved and whether it exists.
- In the TUI, run `/mcp validate` to see each server's state from the last
  recorded MCP snapshot, plus any config load error and configured servers that
  have not connected.
- If tools are missing from the model's catalog after a config or credential
  change, run `/mcp reload` — `/mcp validate` only reports the last recorded
  snapshot and never reconnects.
- If the MCP config is missing, run `codewhale mcp init --force` to regenerate it.
- If tools don’t appear, verify the server command works from your shell and that the server supports MCP `tools/list`.
