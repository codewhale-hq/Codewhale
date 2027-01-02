---
section: Changed
---
On OpenCode Go routes, Auto-Review now prefers `deepseek-v4-pro` as its reviewer model when the route offers it. A labelled 65-case evaluation (49 train, 16 held out) showed it missed no denials and wrongly blocked 2 of 21 allow cases on train and none of 7 on held-out; `grok-4.7`, `kimi-k3.1-pro` and `gpt-6-luna` were weaker on the same set.
