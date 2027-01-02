# DeepSeek Harness composition sources

`@deepseek-ai/cordis-plugin-loader`, `-include` and `-group` are published on
npm, so the host bundles those packages at the versions pinned in
`package.json` and `package-lock.json` instead of keeping edited copies here.

The behaviour the edited copies carried is kept outside the packages:

- The loader's optional native addon probe resolves to
  `../no-native-internals.js`, so the loader has no access to Node internals.
- The host overrides `EntryTree.import`, so the loader's own specifier
  resolution, which writes a `.cordis/resolve.mjs` helper, is not reached for a
  reviewed composition. Row imports stay inside the module closure that Rust
  approved.
- `EntryTree.commit` does nothing, so a reviewed composition is never rewritten.
- `../fiber-state.ts` carries the values of the const enum that Cordis erases
  from its published JavaScript.

`UPSTREAM.json` records the source of the mount audit adapted in
`../composition.ts`. The folders beside this file are separate pins with their
own records. Every bundled package's licence is in `dist/LICENSES.txt`.
