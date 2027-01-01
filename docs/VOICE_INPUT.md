# Voice input

> 阅读简体中文版：[zh_hans/VOICE_INPUT.md](zh_hans/VOICE_INPUT.md)。

Dictate into the composer instead of typing. Codewhale records from your
microphone with a command-line recorder, sends the audio to one speech-to-text
backend, and puts the text at the cursor. Nothing is recorded until you run a
voice command.

This page covers the terminal. How Codewhale writes its own messages is in the
[voice and terminal charter](VOICE.md). Speech synthesis and the other media
routes are in [Media models](MEDIA_MODELS.md).

## Before you start

Run `codewhale voice setup` to see which speech (TTS) and transcription
(ASR) backends the Engine can use. It can reuse existing provider credentials
without changing your chat provider or storing any voice-specific keys.
Use `--print-only` to preview, or `--yes` to save without a prompt. With
redirected input or output, setup only prints unless you pass `--yes`.

```sh
codewhale voice setup --print-only
codewhale voice setup --tts os --asr local-tiny --yes
```

The shared config table is `[voice]`. Both `tts` and `asr` default to
`"auto"`; optional `tts_model`, `tts_voice`, and `asr_model` set backend
defaults, and `language` sets the language for `local-tiny`. TTS choices are `auto`, `deepseek`, `xiaomi-mimo`, and `os`.
ASR choices are `auto`, `local-tiny`, `deepseek`, `xiaomi-mimo`, `groq`, and
`local-whisper`. Existing explicit settings are kept unless you override
them. Saved `auto` settings keep detecting what's available.

### Local speech recognition

`local-tiny` runs [TinyASR](https://github.com/dkaraush/tinyasr) inside Codewhale,
so recordings stay on your machine and no other program is needed. Codewhale does
not include the model. `codewhale voice setup` offers to download one language
pack (about 29 to 38 MiB) and the Silero voice detector (1.8 MiB) from
`huggingface.co/TelegramMessenger/TinyASR`. It shows the size and source, then asks.
Nothing is downloaded at startup or while you dictate.

- `--yes` agrees to the download only together with `--asr local-tiny`.
- Every file is checked against a size and SHA-256 fixed in Codewhale. A download
  that is interrupted or does not match installs nothing.
- Packs are stored under `models/tinyasr` in the Codewhale home.
  `codewhale voice packs` lists them, and `codewhale voice remove <pack>` deletes one.
- If a pack or the voice detector is damaged or missing, dictation stops and says so
  instead of using a cloud service. Run `codewhale voice setup --asr local-tiny` again:
  it downloads only the files that need replacing.
- A `[network]` policy applies to every host the download uses. `huggingface.co`
  redirects to a host under `hf.co`. When your policy's `default` is `deny` or `prompt`,
  add both with `allow = ["huggingface.co", ".hf.co"]`.
- Local recognition does not run on 32-bit ARM processors.

Each recording is recognized in one language. By default that is your interface
language. To dictate in another, run `codewhale voice setup --asr local-tiny
--language es`, or set `language` under `[voice]`. There is no Catalan pack. We have
tried only the English, Spanish, Italian and Portuguese pack ourselves, with English
and Spanish; setup says so before it downloads any other. It is a small model, so
check names, commands and code words before you send.

Install one recorder. Codewhale uses the first one it finds:

| System | Recorders tried, in order |
| --- | --- |
| macOS | `sox`, `rec` |
| Linux | `arecord`, `sox` |
| Windows | `sox` |

If none is installed, `/voice` answers `Voice: no recording tool found.
Install sox, arecord, or rec.` and records nothing.

## Commands

| Command | What it does |
| --- | --- |
| `/voice` | Records one dictation and inserts the text at the cursor. Aliases: `/yuyin`, `/语音`. |
| `/voicesend` | Turns auto-send on or off. Aliases: `/voice-send`, `/yuyinsend`, `/语音发送`. |
| `/voicecontrol` | Turns voice control on or off. Aliases: `/voice-control`, `/yuyincontrol`, `/语音控制`. |

The hotbar action `voice.toggle` runs `/voice`.

### Dictate

Run `/voice` and speak. The status line shows `Recording... speak now · groq ·
pause to finish`. The middle part says where the recording goes: `local-tiny` or
`local-whisper` stays on this machine, and anything else (`groq`, `deepseek`, `xiaomi-mimo` or
your provider's name) receives the audio. Recording stops after one second of
silence or after 10 seconds, whichever comes first. No key stops it early. The
words are not shown while you talk: the text appears in the composer after the
recording has been transcribed, and you can edit it before you send.

Each `/voice` is one recording. Run it again for the next sentence.

### Send by voice

With auto-send on, a dictation that ends in `send it`, `发送` or `發送` is
submitted without the phrase:

- "ship the fix, send it" submits `ship the fix`.
- "send it" alone submits what is already in the composer.

Without one of those phrases the text is inserted as usual and nothing is
sent. `/voicesend` again turns it off.

### Voice control

With voice control on, the speech model also receives your current draft as
context for the transcription, for example the names and terms you have
already typed. The result is still inserted at the cursor; your draft is not
rewritten. This works only with the configured-provider backend below, which
then uses the model `mimo-v2.5`. The local, Groq and DeepSeek backends
never see the draft and return a plain transcription.

## Where the audio goes

One backend handles each recording. Codewhale picks it in this order and does
not change your chat provider:

1. The backend named in `CODEWHALE_ASR_MODEL`, when set.
2. An explicit `[voice].asr` selection, if set.
3. The installed TinyASR pack for your dictation language. The audio stays on your
   machine.
4. Local whisper.cpp, when an installed `whisper-cli`, `whisper.cpp` or
   `whisper-cpp` and a model file are both available. The audio stays on your
   machine. The program must be in a system location; being on `PATH` is not
   enough. On macOS and Linux use a folder such as `/usr/bin`, `/usr/local/bin`
   or Homebrew's `bin`. On Windows use `%LOCALAPPDATA%\Microsoft\WinGet\Links`,
   `%USERPROFILE%\scoop\shims` or `%ProgramData%\chocolatey\bin`. Use
   `models/ggml-tiny.bin` under the Codewhale home, or set
   `CODEWHALE_WHISPER_MODEL` or `[voice].asr_model` to an absolute path.
5. Groq, when `GROQ_API_KEY` is set (defaults to `whisper-large-v3-turbo`).
6. Your chat provider, when it runs on this machine or uses a custom endpoint.
   The recording goes to that endpoint with `mimo-v2.5-asr`, or the model in
   `[voice].asr_model`. A DeepSeek provider, or an endpoint at
   `api.deepseek.com`, uses DeepSeek speech recognition instead. The recording
   is not sent to any other service.
7. Otherwise, authenticated active Xiaomi MiMo, then DeepSeek, then Xiaomi
   MiMo on its official route. These use your saved key even when that provider
   is not your chat provider. Without a usable selection, Codewhale points you to
   `codewhale voice setup`.

Steps 5 to 7 are skipped when a TinyASR pack is installed for another language, or
when a `whisper`, `faster-whisper`, `whisper-cli`, `whisper.cpp` or `whisper-cpp`
program is on your `PATH` but step 4 cannot run:
there is no model file, the program is `whisper` or `faster-whisper` (Codewhale
runs only whisper.cpp), or whisper.cpp is outside the system locations.
Codewhale then stops and says what is missing. It does not upload the recording,
and it does not run the program to find out. To use a cloud backend anyway, name
it in `CODEWHALE_ASR_MODEL` or `[voice].asr`.
A damaged TinyASR pack stops dictation in the same way.

`CODEWHALE_ASR_MODEL` accepts:

| Value | Backend |
| --- | --- |
| `local-tiny` | The installed TinyASR pack for your dictation language. |
| `local-whisper` | Local whisper.cpp. The binary and model must already be installed. |
| `groq` | Groq. Needs `GROQ_API_KEY`. |
| `deepseek` | DeepSeek Tools speech recognition. Needs a DeepSeek key; your chat provider can be a different one. |
| `mimo` | The active provider's endpoint with `mimo-v2.5-asr`. |

`auto` or an empty value is the same as not setting it.
An unknown backend or an incompatible override stops dictation before upload.
DeepSeek [speech recognition](https://api-docs.deepseek.com/guides/asr/) accepts
a complete recording after capture ends. The limit is 8 MiB and 120 seconds
for PCM16 WAV or Ogg Opus. Only the resulting text goes into the composer.
There is no streaming recognition or raw microphone input to DeepSeek chat.

## Read aloud

Right-click a finished assistant reply in the terminal and choose **Read
this message**. The terminal and the Runtime API use the same TTS selection.
Automatic TTS reuses an authenticated active Xiaomi MiMo or DeepSeek route,
then checks the other supported provider on its official endpoint. Without a
key, it uses the host voice: macOS `say`, Linux `espeak-ng` or `espeak`, or
Windows PowerShell and the system speech synthesizer. Linux terminal playback
also needs `pw-play` or `aplay`. Select `--tts os` to keep reply text local.

Desktop Read Aloud sends the selected reply text on request. On the official
DeepSeek route, [speech synthesis](https://api-docs.deepseek.com/guides/tts/)
plays 24 kHz mono PCM as it arrives. Cancellation stops playback and closes the
request. The provider may have processed the submitted text already. Older
engines and custom routes keep buffered playback.

If the selected backend fails, Codewhale reports the failure. It does not
upload the audio to a different backend.

## Turn the microphone off

Set `CODEWHALE_DISABLE_VOICE=1` to disable microphone capture on this machine.
`/voice` then behaves as if no recorder were installed. Audio that a client
uploads through the Runtime API is not affected; see
[Runtime API](RUNTIME_API.md).

## Messages you may see

| Message | Meaning |
| --- | --- |
| `Voice: no recording tool found. Install sox, arecord, or rec.` | No recorder on `PATH`, or the microphone is disabled. |
| `Voice: no API key configured for the active provider` | The backend that would run needs a key you have not set. Set the key, or choose another backend with `CODEWHALE_ASR_MODEL`. |
| `Voice: run codewhale voice setup --asr local-tiny --language ... in a shell to download local speech recognition` | Local recognition was selected, or a local speech program is present, but no pack is installed for your dictation language. Run setup, or name a cloud backend with `CODEWHALE_ASR_MODEL` or `[voice].asr`. |
| `Voice: the local speech pack is damaged or incomplete. ...` | The pack or the voice detector cannot be used. The command in the message downloads the files that need replacing. |
| `Voice: local speech recognition does not run on this processor. ...` | This is a 32-bit ARM processor. Choose another backend with `asr` under `[voice]`. |
| `Voice: no local speech recognition for ...` | TinyASR has no pack for that language. Set `language` or `asr` under `[voice]`. |
| `Voice: whisper.cpp or its model is missing. ...` | `local-whisper` was selected but cannot run. Add the missing part, or switch to `local-tiny`. |
| `Voice: no speech detected, recording too short` | The recorder heard nothing above the speech threshold. |
| `Voice: transcription request failed` | The backend returned an error; the reason follows the message. |
| `Voice: nothing to send` | The transcript was empty, or you said "send it" with an empty composer. |

## From another client

The Runtime API exposes the same recorder and backend selection under
`/v1/voice`, and accepts uploaded audio when the host has no microphone. The
routes are listed in [Runtime API](RUNTIME_API.md).
