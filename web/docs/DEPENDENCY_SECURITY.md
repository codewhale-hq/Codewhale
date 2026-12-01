# Website build dependency mitigation

The existing GHSA-vfj7-8cjw-p6xm mitigation covers `braces` 3.0.3
and its build-tool dependents.
We retain the upstream package name, version and licence, and the complete raw
audit report. This is a local mitigation, not an upstream fixed version or a
claim of zero upstream findings.

`npm ci` runs `scripts/patch-braces.mjs`. It verifies the reviewed original or
patched SHA-256 of all four affected source files before writing any, limits
the parser's structural stack and every AST walker to 64 levels, and refuses
an unknown version or changed source. The normal expansion, compilation,
escaping and length limits remain intact. No package is published or replaced.

`npm run audit:dependencies` verifies the installed patched hashes before
auditing the complete lock. Only the exact reviewed advisories described here
and dependencies whose entire advisory chain ends in them can be classified
as mitigated. An unreviewed nested copy, another advisory, an incomplete audit,
or an unapplied/changed patch fails the check. CI saves the raw report,
including the mitigated upstream findings. Installation with `--ignore-scripts`
does not apply the mitigations and cannot pass this gate.

After an upstream fix becomes available, upgrade and verify it, then remove
the installation patch, its audit classification and tests in the same slice.
Never broaden the admitted advisory list to get a passing check.

References: [upstream advisory](https://github.com/advisories/GHSA-vfj7-8cjw-p6xm)
and [upstream issue and recommended depth guard](https://github.com/micromatch/braces/issues/70).

## Bundled runtime copies

The lockfile inventory does not expose dependencies compiled into another
package. Four runtime bundles in the installed web npm graph contain the
minimatch preprocessing of
[GHSA-g3hv-75wg-m249](https://github.com/advisories/GHSA-g3hv-75wg-m249): Next 16.4.6's
`dist/compiled/@vercel/nft/index.js`, cf 1.0.0-beta.12's
`dist/autoconfig-PfnbLuEO.mjs` and `dist/d1-MvAQMvvo.mjs`, and wrangler
4.161.0's `wrangler-dist/cli.js`. The Next NFT bundle also contains the glob
walkers of [GHSA-3g3m-2fjr-6pw4](https://github.com/advisories/GHSA-3g3m-2fjr-6pw4).
Its original bytes match the
[tagged upstream bundle](https://github.com/vercel/next.js/blob/v16.4.6/packages/next/src/compiled/@vercel/nft/index.js).

`scripts/patch-bundled-globs.mjs` applies the upstream
[preprocessing fix](https://github.com/isaacs/minimatch/commit/77a0f5c4b80bdc641c3c930a1d9edf5ad2db57f8)
to these four reviewed bundles. It caps generated patterns at `braceExpandMax`
(100,000 by default) and skips the quadratic deduplication pass for more than
1,000 patterns. It also applies the
[walker fix](https://github.com/isaacs/node-glob/commit/4682e8c9babee1b385202ede36389634e12076d7)
to NFT, preserving private variable and callback bindings. A closed table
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
