# 语音输入

> 英文原文：[VOICE_INPUT.md](../VOICE_INPUT.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-31。

用口述代替打字，把内容说进输入框（composer）。Codewhale 用命令行录音工具从麦克风录音，把音频发给一个语音转文字后端，再把文字放到光标处。在你运行语音命令之前，不会进行任何录音。

本文讲终端里的语音输入。Codewhale 怎样写自己的消息，见[语气与终端章程](./VOICE.md)；语音合成与其他媒体路由见[语音、翻译与视频模型](./MEDIA_MODELS.md)。

## 开始之前

运行 `codewhale voice setup`，可以看到 Engine 能用哪些语音合成（TTS）与语音转写（ASR）后端。它可以直接复用已有的提供商凭据，既不改动你的聊天提供商，也不保存任何语音专用密钥。`--print-only` 只预览，`--yes` 跳过提问直接保存。输入或输出被重定向时，setup 只打印结果，除非你传入 `--yes`。

```sh
codewhale voice setup --print-only
codewhale voice setup --tts os --asr local-tiny --yes
```

共享配置表是 `[voice]`。`tts` 与 `asr` 的默认值都是 `"auto"`。可选的 `tts_model`、`tts_voice`、`asr_model` 用来设定后端默认值，`language` 用来设定 `local-tiny` 的识别语言。TTS 可选 `auto`、`deepseek`、`xiaomi-mimo`、`os`；ASR 可选 `auto`、`local-tiny`、`deepseek`、`xiaomi-mimo`、`groq`、`local-whisper`。已有的显式设置会保留，除非你覆盖它们。已保存的 `auto` 设置会继续探测当前可用的后端。

### 本地语音识别

`local-tiny` 在 Codewhale 内部运行 [TinyASR](https://github.com/dkaraush/tinyasr)，录音留在你的本机，也不需要其他程序。Codewhale 不附带模型。`codewhale voice setup` 会询问你是否从 `huggingface.co/TelegramMessenger/TinyASR` 下载一个语言包（约 29 至 38 MiB）和 Silero 语音检测模型（1.8 MiB），询问前会显示大小与来源。启动时和口述时都不会下载任何内容。

- 只有同时传入 `--asr local-tiny` 时，`--yes` 才表示同意下载。
- 每个文件都会与 Codewhale 中固定的大小和 SHA-256 核对。下载中断或核对不符时，不会安装任何内容。
- 语言包存放在 Codewhale 主目录下的 `models/tinyasr`。`codewhale voice packs` 列出语言包，`codewhale voice remove <pack>` 删除一个语言包。
- 语言包或语音检测模型损坏或缺失时，口述会停止并说明原因，不会改用云端服务。请再次运行 `codewhale voice setup --asr local-tiny`，它只会下载需要替换的文件。
- `[network]` 策略适用于下载用到的每个主机。`huggingface.co` 会重定向到 `hf.co` 下的主机。如果策略的 `default` 是 `deny` 或 `prompt`，请同时允许两者：`allow = ["huggingface.co", ".hf.co"]`。
- 本地识别无法在 32 位 ARM 处理器上运行。

每次录音只按一种语言识别，默认使用界面语言。要用其他语言口述，请运行 `codewhale voice setup --asr local-tiny --language es`，或在 `[voice]` 中设置 `language`。目前没有加泰罗尼亚语的语言包。我们只试用过英语、西班牙语、意大利语和葡萄牙语共用的那个语言包，且只测试了英语和西班牙语；下载其他语言包前，setup 会说明这一点。这个模型很小，发送前请检查名称、命令和代码用语。

请安装一个录音工具。Codewhale 使用找到的第一个：

| 系统 | 按顺序尝试的录音工具 |
| --- | --- |
| macOS | `sox`、`rec` |
| Linux | `arecord`、`sox` |
| Windows | `sox` |

如果均未安装，`/voice` 会返回 `Voice: no recording tool found. Install sox, arecord, or rec.`，且不会录音。

## 命令

| 命令 | 作用 |
| --- | --- |
| `/voice` | 录制一次口述并将文字插入光标处。别名：`/yuyin`、`/语音`。 |
| `/voicesend` | 开启或关闭自动发送。别名：`/voice-send`、`/yuyinsend`、`/语音发送`。 |
| `/voicecontrol` | 开启或关闭语音控制。别名：`/voice-control`、`/yuyincontrol`、`/语音控制`。 |

快捷键栏动作 `voice.toggle` 会运行 `/voice`。

### 口述

运行 `/voice` 后开始说话。状态栏会显示 `Recording... speak now · groq · pause to finish`。中间一项说明录音的去向：`local-tiny` 或 `local-whisper` 留在本机，其他名称（`groq`、`deepseek`、`xiaomi-mimo` 或你的提供商名称）会收到音频。静音 1 秒或录满 10 秒后自动停止，以先到者为准；没有按键能提前结束。说话时不会显示文字：录音转写完成后，文字才出现在输入框里，发送前你可以继续编辑。

每次 `/voice` 对应一次录音。说下一句时再次运行即可。

### 语音发送

开启自动发送后，如果口述内容以 `send it`、`发送` 或 `發送` 结尾，系统会去掉该触发词并直接提交：

- 说“ship the fix, send it”会提交 `ship the fix`。
- 只说“send it”会提交输入框里已有的内容。

如果没有这些结尾词，文字会照常插入输入框，不会自动发送。再次运行 `/voicesend` 可关闭自动发送。

### 语音控制

开启语音控制后，语音模型还会接收你当前的草稿，作为转写的上下文，例如你已经打好的名称和术语。结果仍然插入到光标处，不会改写你的草稿。该功能只适用于下文那个“当前激活提供商”后端，此时使用模型 `mimo-v2.5`。本地后端、Groq 和 DeepSeek 后端不会看到草稿，只返回纯转写文本。

## 音频去向

每次录音只由一个后端处理。Codewhale 按以下顺序选择后端，且不会更改你的聊天提供商：

1. 已设置 `CODEWHALE_ASR_MODEL` 时，使用其中指定的后端。
2. 配置中显式设置了 `[voice].asr` 时，使用该后端。
3. 已安装与口述语言对应的 TinyASR 语言包时，使用该语言包。音频留在你的本机。
4. 已安装的 `whisper-cli`、`whisper.cpp` 或 `whisper-cpp` 与模型文件同时可用时，使用本地 whisper.cpp。音频留在你的本机。程序必须位于系统目录中，仅在 `PATH` 中并不够：macOS 和 Linux 上使用 `/usr/bin`、`/usr/local/bin` 或 Homebrew 的 `bin` 等目录；Windows 上使用 `%LOCALAPPDATA%\Microsoft\WinGet\Links`、`%USERPROFILE%\scoop\shims` 或 `%ProgramData%\chocolatey\bin`。模型使用 Codewhale 主目录下的 `models/ggml-tiny.bin`，也可以将 `CODEWHALE_WHISPER_MODEL` 或 `[voice].asr_model` 设为绝对路径。
5. 已设置 `GROQ_API_KEY` 时，使用 Groq（默认 `whisper-large-v3-turbo`）。
6. 当前激活提供商（即你的聊天提供商）运行在本机或使用自定义端点时，录音发送到该端点，使用 `mimo-v2.5-asr` 或 `[voice].asr_model` 指定的模型。DeepSeek 提供商或位于 `api.deepseek.com` 的端点改用 DeepSeek 语音识别。录音不会发送给任何其他服务。
7. 否则依次尝试：已认证且当前激活的 Xiaomi MiMo、DeepSeek、官方路由上的 Xiaomi MiMo。即使该提供商不是你的聊天提供商，也会使用你已保存的密钥。没有可用的选择时，Codewhale 会提示你运行 `codewhale voice setup`。

如果已安装的 TinyASR 语言包属于其他语言，或者 `PATH` 中有 `whisper`、`faster-whisper`、`whisper-cli`、`whisper.cpp` 或 `whisper-cpp` 程序，但第 4 步无法运行（没有模型文件；程序是 `whisper` 或 `faster-whisper`，而 Codewhale 只运行 whisper.cpp；或 whisper.cpp 不在系统目录中），则跳过第 5 至 7 步。此时 Codewhale 会停止并说明缺少什么，既不上传录音，也不会运行该程序来探测。TinyASR 语言包损坏时，口述同样会停止。如仍要使用云端后端，请在 `CODEWHALE_ASR_MODEL` 或 `[voice].asr` 中指定。

`CODEWHALE_ASR_MODEL` 接受的值如下：

| 值 | 后端 |
| --- | --- |
| `local-tiny` | 与口述语言对应的已安装 TinyASR 语言包。 |
| `local-whisper` | 本地 whisper.cpp。可执行文件与模型必须已提前安装。 |
| `groq` | Groq。需要 `GROQ_API_KEY`。 |
| `deepseek` | DeepSeek Tools 语音识别。需要 DeepSeek 密钥；聊天提供商可以是另一个。 |
| `mimo` | 当前激活提供商端点配合 `mimo-v2.5-asr`。 |

`auto` 或空值等同于未设置。未知的后端或不兼容的覆盖值会在上传前停止口述。DeepSeek 的[语音识别](https://api-docs.deepseek.com/guides/asr/)在录音结束后接收整段录音。PCM16 WAV 或 Ogg Opus 的上限是 8 MiB、120 秒。只有转写出的文字会进入输入框。既没有流式识别，也不会把麦克风原始输入发给 DeepSeek 对话。

## 朗读

在终端里右键点击已完成的助手回复，选择 **Read this message**。终端与 Runtime API 使用同一套 TTS 选择。自动 TTS 先复用已认证的当前激活 Xiaomi MiMo 或 DeepSeek 路由，再检查另一个受支持提供商的官方端点。没有密钥时，改用宿主机自带的语音：macOS 用 `say`，Linux 用 `espeak-ng` 或 `espeak`，Windows 用 PowerShell 与系统语音合成器。Linux 终端播放还需要 `pw-play` 或 `aplay`。选择 `--tts os` 可让回复文字留在本机。

桌面端的朗读只在你请求时发送所选的回复文字。在官方 DeepSeek 路由上，[语音合成](https://api-docs.deepseek.com/guides/tts/)会边到达边播放 24 kHz 单声道 PCM。取消会停止播放并关闭请求；提供商可能已经处理了提交的文字。较旧的引擎与自定义路由仍为缓冲后播放。

如果选定的后端失败，Codewhale 会报告失败，不会把音频上传给另一个后端。

## 关闭麦克风

设置 `CODEWHALE_DISABLE_VOICE=1` 可在本机禁用麦克风采集。此时 `/voice` 的表现与未安装录音工具相同。客户端通过 Runtime API 上传的音频不受影响，参见 [Runtime API](./RUNTIME_API.md)。

## 常见提示信息

| 提示信息 | 含义 |
| --- | --- |
| `Voice: no recording tool found. Install sox, arecord, or rec.` | `PATH` 中未找到录音工具，或麦克风已被禁用。 |
| `Voice: no API key configured for the active provider` | 即将运行的后端需要尚未设置的密钥。请配置对应密钥，或通过 `CODEWHALE_ASR_MODEL` 选择其他后端。 |
| `Voice: run codewhale voice setup --asr local-tiny --language ... in a shell to download local speech recognition` | 选择了本地识别，或本机有本地语音程序，但没有安装与口述语言对应的语言包。请运行 setup，或通过 `CODEWHALE_ASR_MODEL` 或 `[voice].asr` 指定云端后端。 |
| `Voice: the local speech pack is damaged or incomplete. ...` | 语言包或语音检测模型无法使用。运行提示中的命令，即可重新下载需要替换的文件。 |
| `Voice: local speech recognition does not run on this processor. ...` | 当前是 32 位 ARM 处理器。请在 `[voice]` 中用 `asr` 选择其他后端。 |
| `Voice: no local speech recognition for ...` | TinyASR 没有该语言的语言包。请在 `[voice]` 中设置 `language` 或 `asr`。 |
| `Voice: whisper.cpp or its model is missing. ...` | 选择了 `local-whisper`，但它无法运行。请补齐缺少的部分，或改用 `local-tiny`。 |
| `Voice: no speech detected, recording too short` | 录音工具未检测到高于语音阈值的声音。 |
| `Voice: transcription request failed` | 后端返回错误，具体原因附在消息之后。 |
| `Voice: nothing to send` | 转写结果为空，或在输入框为空时说了“send it”。 |

## 从其他客户端使用

Runtime API 在 `/v1/voice` 下暴露了相同的录音器与后端选择逻辑，并在宿主机没有麦克风时接受上传的音频。路由列在 [Runtime API](./RUNTIME_API.md)。
