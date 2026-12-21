---
section: Security
credit: @Zechariah-0703
---
`codewhale config import` no longer accepts `external_agents` from a shared settings file, and `codewhale config export --portable` leaves it out. An external agent names a program to run, so choosing one that came with someone else's file could run their program without asking you. If you have imported a settings file from someone else, check `external_agents` in your `config.toml` and remove any entry you did not add.
