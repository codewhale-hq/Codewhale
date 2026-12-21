---
section: Fixed
prs: #7896
credit: @SparkofSpike
---
A custom or relay provider whose model list does not mention tools no longer makes Codewhale refuse tool use for that model. Codewhale now blocks tools only when the provider says the model does not support them.
