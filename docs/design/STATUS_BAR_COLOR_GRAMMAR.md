# Status-bar color grammar

The active theme supplies the colors in `crates/palette/src/grammar.rs`.
`SemanticFamily` describes the purpose of an element and `ChromeInk` maps it
to a theme color. The current mappings are below.

| Family | Role | Existing theme slots |
| --- | --- | --- |
| Surface | Field, plate, selection and depth | Background and selection shades |
| Neutral | Body, values, labels and secondary context | Body/soft/muted/hint/dim text |
| Action | Identity, navigation, mode, effort and context | `accent_primary` |
| Live | Active work and settled outcomes | `status_working` |
| Attention | Human decisions, permissions, warnings and failure | Existing permission, warning and danger shades |

Warnings and failures use distinct words, symbols and colors. The status
chip uses the permission colors for Ask, Auto-Review and Full Access. When
the composer displays the mode, it spells it out in the same ink as its
other hints. Keep the mode selection separate from failure red. `Failure` resolves to the theme's
error color. Visual grouping cannot turn a failure into a warning or change
permission authority.

Check the text against its rendered background, including selected items
and light themes. The terminal may supply colors with unknown contrast.
Verify that labels and symbols still explain the state with ASCII,
`NO_COLOR` and reduced motion.

## Repo / worktree honesty

Repository chrome is derived from Git's common directory and the cached
`GitStatusSnapshot` (`crates/tui/src/tui/git_status.rs`). The render path
never probes. The label is:

- main checkout: `repo · branch*`
- linked worktree: `repo/worktree · branch*`
- unknown branch, known location: `repo` or `repo/worktree` (no invented
  ref)
- not a git repository: omit the segment

`*` is dirtiness. Ahead / behind stay on the same metadata string. Narrow
widths truncate the label by `ShellTier` and drop the segment rather than
wrap.

## Theme examples

Shoreline pairs glacial action blue (`#67B8D6`) with warm charcoal; its light
variant uses deep ocean blue (`#006684`) on warm paper. Selection surfaces
use the same blue family. These replace the earlier periwinkle/cobalt pair;
Underwater retains its existing ocean ramp and accent palette.
