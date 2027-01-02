# First-party plugin marketplace

> 阅读简体中文版：[zh_hans/PLUGIN_MARKETPLACE.md](zh_hans/PLUGIN_MARKETPLACE.md)

Codewhale includes an offline snapshot of the `codewhale` catalog in the same
marketplace store consumed by the terminal screen, recommendations, and
Runtime API. Browse the [public first-party marketplace](https://github.com/codewhale-hq/codewhale-plugin-marketplace)
for current entries and their prerequisites. Its contents can be newer than
the snapshot in your installed CLI. Browsing a catalog does not fetch or
execute a plugin.

```text
/plugin marketplace list
/plugin marketplace show codewhale
/plugin marketplace preview codewhale whalewiki
/plugin marketplace install codewhale whalewiki
/plugin show whalewiki
/plugin trust whalewiki
```

`preview` shows what the plugin says it does, who made it and where it comes
from, then asks before it installs anything. The Marketplace list opens the same
page. The last command prints a review. Run its exact confirmation command containing
both full hashes, then `/plugin enable whalewiki`. Review the manifest and
capabilities before trust and enablement. Installation
uses the existing size-limited, traversal-safe installer and starts disabled
and untrusted. An update with changed bytes requires review again. Official
catalog provenance grants no execution or network permission. Removing the
catalog persists the choice and leaves installed plugins untouched; a locally
added catalog named `codewhale` takes precedence over the bundled snapshot.

The bundle source uses a gzip tarball URL with `#path=plugins/whalewiki` (or
`#path=skills`). The fragment selects exactly one bundle inside the shared
repository archive. Only that subtree is installed. Empty paths, traversal,
ambiguous roots, links, oversized archives, and changed plugin identities are
rejected. The install receipt preserves the source, including its selector,
so `/plugin update` retains the same bundle selector and reviewed revision.

## Catalog freshness and pinned installs

The bundled catalog is a build-time snapshot and can trail the public
marketplace. Use `/plugin marketplace show codewhale` to inspect the catalog
your session actually has.

It does not poll the public repository. To use a separately reviewed catalog revision, obtain a local copy
of the public marketplace, inspect its changes, then add its local document:

```text
/plugin marketplace add codewhale /absolute/path/codewhale-plugin-marketplace/marketplace.json
/plugin marketplace show codewhale
```

Re-adding the same document refreshes its saved contents. If `codewhale` already
names a different local source, remove that catalog first with
`/plugin marketplace remove codewhale`, then add the intended document. Catalog
removal does not remove installed plugins or change their trust.

Repository entries in the bundled snapshot pin an immutable marketplace commit.
Remote entries keep their declared URL and any archive checksum. The current
public Computer Use entry pins a versioned `computer-use.tar.gz` asset and its
SHA-256; it does not follow GitHub's latest-release address. `/plugin update`
re-reads the installed bundle's recorded source, including its pin. It does not
select a new source from a refreshed catalog.

### Changing an installed pin

For a user-scope bundle installed by Codewhale, retain its original source and
any local changes before replacing it: uninstall deletes the installed copy.
After refreshing and reviewing the catalog, this example selects its current
WhaleWiki entry:

```text
/plugin show whalewiki
/plugin disable whalewiki
/plugin uninstall whalewiki
/plugin marketplace install codewhale whalewiki
/plugin trust whalewiki
```

Run the exact hash-bound confirmation printed by the new review, then
`/plugin enable whalewiki`. Do not apply this sequence to built-in or workspace
bundles: update and uninstall accept only user-scope installed bundles. A local
catalog's `path:` source records that local directory, so keep it available for
future `/plugin update` calls. A changed source still needs review and does not
silently inherit an earlier receipt.

## Computer Use across versions

On macOS and Windows x64 preview, open `/plugin` and select **Computer Use**.
The switch is built in and starts **Off**. Opening the list does not download
anything. The plugin requires Node.js 20 or later. On a Mac, install the
[native helper](https://codewhale.net/computer-use) to grant Accessibility
and Screen Recording access.

1. **Turn on** with the switch or `/plugin computer-use on`. If the plugin is
   missing, approve one download from GitHub. Codewhale checks the official
   stable release against the bundled minimum version, GitHub asset digests,
   the release checksums and the plugin manifest. The installed plugin stays
   off while you review its capabilities. Closing the review leaves it off.
2. **Confirm access** to trust and enable that exact version. Your operating
   system still controls its permissions. An unchanged, reviewed copy can be
   switched back on offline. A copy installed from the Mac companion app is
   checked against the signed app. Keep the app installed and use it to update
   that copy. Codewhale leaves unrelated plugins with the same name alone.
   Run `/mcp` to check the connection. Try `/computer status` to check the
   helper and system permissions without sending input. A connected server
   can still require your approval for a particular action.
3. **Turn off** with the same switch or `/plugin computer-use off`. Codewhale
   stops the plugin's MCP server and keeps the installed files. This does not
   quit the companion app, revoke system permissions or stop an independent
   MCP connection you configured yourself.
4. **Check for updates** on a downloaded copy with the row action or
   `/plugin computer-use update`. A new version replaces the previous pin
   and requires another review. If the version is unchanged, your current
   setting stays in place. Generic `/plugin update` keeps the recorded pin.

The explicit catalog command `/plugin marketplace install codewhale computer-use`
still selects the version in that catalog. Older built-in copies and receipts
stay intact. Their approvals do not transfer to a downloaded plugin.

Older CLI releases (such as `v0.10.2`) embedded an older built-in copy of
Computer Use. On those older releases, follow the
[direct MCP setup](https://github.com/codewhale-hq/codewhale-cu-plugin#codewhale-cli-setup)
(disabling any enabled built-in first) or upgrade Codewhale to install the
catalog bundle. Built-in bundles cannot be updated or uninstalled through the
user-plugin commands.

Computer Use has its own [published releases](https://github.com/codewhale-hq/codewhale-cu-plugin/releases)
and [contribution guide](https://github.com/codewhale-hq/codewhale-cu-plugin/blob/main/CONTRIBUTING.md).
The helper, plugin and Engine have independent versions. Check the helper's
Pause and Stop controls before using it with a new plugin version.

## Chromewhale

Chromewhale (listed as "Codewhale for Chrome") is in the catalog bundled with
Core from marketplace revision `ae3dd22` on, where its checks pass on macOS,
Linux and Windows. It is a developer preview: installing the plugin does not
install the browser side, so you load its bundled Chrome extension unpacked
yourself. It then reads and acts on the tab you are looking at, one granted
site at a time. Like every catalog entry, it installs disabled and untrusted
until you review it.

## Keeping the repositories current

| Content | Authoritative source | Copies to check |
| --- | --- | --- |
| Catalog, WhaleWiki, Whalesong, Cloudflare Docs | `codewhale-hq/codewhale-plugin-marketplace` | Core catalog snapshot |
| Connector catalog | `connections/` in `codewhale-hq/codewhale-plugin-marketplace` | `crates/engine/assets/connector-catalog.json`, and the copy the account service serves |
| Six starter skills | Engine `crates/skills/assets/skills` | Shared marketplace copies listed in `skills/upstream.json` |
| Optional skills | Marketplace `skills/` and plugin skill directories | Engine marketplace catalog snapshot |
| Computer Use | `codewhale-hq/codewhale-cu-plugin` | Versioned release archive and checksum in the catalog; no current runtime mirror |

The `Marketplace connection` workflow validates the exact catalog revision on
catalog changes. Its weekly and manual runs compare the current public
marketplace, bundled snapshot, and skills. Drift fails
the check with a maintenance instruction; it does not rewrite user installs
or grant new permissions. It uses read-only repository access.

For each intentional update, review the upstream diff, synchronize the
source-owned copies, and run the marketplace checks:

```sh
# From codewhale-plugin-marketplace, with sibling source checkouts:
# After committing canonical skill changes, when intentionally updating skills:
npm run sync:skills
npm run check -- --core ../codewhale
npm test && npm run check:web
```

Commit the reviewed marketplace changes, then update Core from that committed
revision (the generator never copies an uncommitted marketplace document):

```sh
# From codewhale:
python3 scripts/sync-marketplace.py --marketplace ../codewhale-plugin-marketplace
python3 scripts/sync-marketplace.py --marketplace ../codewhale-plugin-marketplace --check
python3 scripts/sync-connector-catalog.py --marketplace ../codewhale-plugin-marketplace
python3 scripts/sync-connector-catalog.py --marketplace ../codewhale-plugin-marketplace --check
npm test && npm run check:web
```

Review the generated snapshot and rebuild Core. Its provenance records the
exact marketplace commit. Local bundle URLs pin that immutable revision; remote
entries retain their declared source. Remote archives require a version, SHA-256
and an explicit host OS filter. A DSH npm archive can omit the filter when its
canonical URL, version and digest match an admitted Engine intake pin whose
package manifest declares no OS filter. The snapshot preserves cost-meter’s
declared macOS, Linux and Windows list. Host eligibility describes where a
package can be considered for installation. Activation, native dependencies and
client panels have separate [qualification results](DSH_COMPATIBILITY.md).

Updating the bundled catalog requires a
new Core snapshot; users may explicitly add a reviewed local catalog without
rebuilding Core. Neither change retargets an existing pinned install. Push the
reviewed marketplace revision before publishing a Core release that references it. Hosted CI must be green for the
actual published revisions; local checks do not prove a public URL works.

Computer Use source and checks belong to its canonical repository. Publish its
qualified `computer-use.tar.gz` release asset before publishing a catalog that
references that address. Do not copy its runtime or native helper into Core.

Skill wording changes also need behavioral evaluation before claiming better
outcomes. See [Skill evaluation](SKILL_EVALUATION.md).
