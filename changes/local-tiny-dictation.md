---
section: Added
credit: @dkaraush, @ilyakabakov
---
Dictation can now run inside Codewhale with TinyASR, so recordings stay on your machine and you no longer need whisper.cpp. Run `codewhale voice setup` to download a language pack of about 30 MiB; it shows the size and source and asks first. `codewhale voice packs` lists packs and `codewhale voice remove` deletes one. If a pack is damaged, dictation stops instead of using a cloud service, and running setup again repairs it. The download follows your `[network]` policy. Set `language` under `[voice]` to dictate in a language other than your interface language. A working whisper.cpp setup keeps working. Thanks to Dmytro Karaush and the TinyASR contributors for the engine and models, and to @ilyakabakov for the short-phrase fix.
