---
section: Added
issues: #7206
---
Opt-in incremental, cache-stable context fold (`[compaction] strategy = "fold"`): appends one summary block per consumed increment while keeping earlier blocks and a recent verbatim workspace stable, with block provenance pointing at the existing context archive. Legacy one-shot compaction stays the default and the emergency path is unchanged.
