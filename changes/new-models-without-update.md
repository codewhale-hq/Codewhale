---
section: Added
---
Codewhale checks codewhale.net for new models in the background and when you
open the model picker. Your selection stays put. If the site is unavailable,
Codewhale can use its saved list or check Models.dev. Set `[catalog]`
`auto_refresh = false` to turn off automatic model checks. Codewhale also
verifies signed provider updates from the website. Set `[cloud_facts]`
`enabled = false` to disable provider downloads.
