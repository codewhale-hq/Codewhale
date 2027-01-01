# Changelog fragments

A user-visible change adds one file here instead of editing `CHANGELOG.md`:

```markdown
---
section: Fixed
issues: #1234
prs: #1240
credit: @handle
---
One entry, written for users. It may wrap across lines.
```

`section` is one of `Added`, `Changed`, `Deprecated`, `Removed`, `Fixed` or
`Security`. `issues`, `prs` and `credit` are optional comma-separated lists.
Add `highlight: One short line` to list the change in the nightly highlights,
and `highlight.<locale>: ...` (such as `highlight.zh-Hans`) to translate it.
Name the file with a unique lowercase slug, such as `fix-speech-output.md`.

`python3 scripts/release/compile-changelog.py --check` validates the
fragments (the fast gates run it in CI and on every landing). At release time
`scripts/release/prepare-release.sh` folds them into `## [X.Y.Z]` and deletes
them. See [CONTRIBUTING.md](../CONTRIBUTING.md#changelog-fragments).
