# Website build dependency mitigation

The lockfile inventory does not expose dependencies compiled into another
package. Three runtime bundles in the installed web npm graph contain the
minimatch preprocessing of
[GHSA-g3hv-75wg-m249](https://github.com/advisories/GHSA-g3hv-75wg-m249): Next 16.4.6's
`dist/compiled/@vercel/nft/index.js`, cf 1.2.0's
`dist/wrangler-migration-5c948e92.mjs`, and wrangler
4.169.0's `wrangler-dist/cli.js`. The Next NFT bundle also contains the glob
walkers of [GHSA-3g3m-2fjr-6pw4](https://github.com/advisories/GHSA-3g3m-2fjr-6pw4).
Its original bytes match the
[tagged upstream bundle](https://github.com/vercel/next.js/blob/v16.4.6/packages/next/src/compiled/@vercel/nft/index.js).

`scripts/patch-bundled-globs.mjs` applies the upstream
[preprocessing fix](https://github.com/isaacs/minimatch/commit/77a0f5c4b80bdc641c3c930a1d9edf5ad2db57f8)
to these three reviewed bundles. It caps generated patterns at `braceExpandMax`
(100,000 by default) and skips the quadratic deduplication pass for more than
1,000 patterns. It also applies the
[walker fix](https://github.com/isaacs/node-glob/commit/4682e8c9babee1b385202ede36389634e12076d7)
to NFT, preserving private variable and callback bindings. The fourth bundle,
cf's `dist/d1-036ee590.mjs`, already limits expansion and uses a different
deduplication pass. Its installed bytes are verified without edits. A closed table
requires the exact package versions, lock identities and complete
preimage/postimage hashes. Every file is validated before any write.
Postinstall applies the backports and the dependency audit always verifies all
four bundles, even though npm's advisory report does not list the embedded
copies. Unknown versions, changed bytes and unapplied patches fail closed.
Package licences and notices remain unchanged.

The backports cover those two advisories only. Other code embedded in these
bundles, including wrangler's and cf's own `ws` copies, is not covered by the
lockfile audit or by this patch and changes only when the bundling package is
upgraded. The literal-symbol inventory cannot prove absence of arbitrarily
renamed implementations.

## OpenNext file matching

The Cloudflare adapter 1.20.19 declares glob ^14.0.6. Its build and cache
commands use the named glob and globSync exports. The adapter alone overrides
glob to 15.0.20 because the affected range extends through 15.0.4. Remove
the override once the adapter declares a fixed version. This dependency is
separate from the embedded copies checked during postinstall.
