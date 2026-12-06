# 语音输入

> 英文原文：[VOICE_INPUT.md](../VOICE_INPUT.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-06。

用口述代替打字输入到编辑器（composer）。Codewhale 会调用命令行录音工具从麦克风录音，把音频发送给一个语音转文字后端，并将识别结果插入光标位置。在你运行语音命令之前，不会进行任何录音。

本文档介绍终端中的语音输入。关于 Codewhale 自身消息的写作规范，请参见[语气与终端章程](./VOICE.md)；语音合成与其他媒体路由见[语音、翻译与视频模型](./MEDIA_MODELS.md)。

## 开始之前

请先安装一个录音工具。Codewhale 会按以下顺序使用找到的第一个工具：

| 系统 | 按顺序尝试的录音工具 |
| --- | --- |
| macOS | `sox`、`rec` |
| Linux | `arecord`、`sox` |
| Windows | `sox` |

如果均未安装，`/voice` 会返回 `Voice: no recording tool found. Install sox, arecord, or rec.` 且不会录音。

## 命令

| 命令 | 作用 |
| --- | --- |
| `/voice` | 录制一次语音并将识别文字插入光标处。别名：`/yuyin`、`/语音`。 |
| `/voicesend` | 开启或关闭自动发送。别名：`/voice-send`、`/yuyinsend`、`/语音发送`。 |
| `/voicecontrol` | 开启或关闭语音控制。别名：`/voice-control`、`/yuyincontrol`、`/语音控制`。 |

快捷键栏动作 `voice.toggle` 会运行 `/voice`。

### 口述

运行 `/voice` 后即可说话。状态栏会显示 `Recording... speak now · pause to finish`，说话过程中编辑器里会实时出现文字预览。停顿 1 秒或录音满 10 秒后自动停止（以先到者为准），没有提前终止按键。最终识别文本会替换预览，发送前你可以继续编辑。

每次 `/voice` 对应一次录音。说下一句时再次运行即可。

### 语音发送

开启自动发送后，如果口述内容以 `send it`、`发送` 或 `發送` 结尾，系统会去掉该触发词并直接提交：

- 说“ship the fix, send it”会提交 `ship the fix`。
- 只说“send it”会提交编辑器里已有的内容。

如果没有这些结尾词，文字会照常插入编辑器，不会自动发送。再次运行 `/voicesend` 可关闭自动发送。

### 语音控制

开启语音控制后，语音模型还会接收你当前的草稿作为转写上下文（例如你已经打好的名称和术语）。结果仍然插入到光标处，不会改写你的草稿。该功能仅适用于下文的“当前激活提供商”后端，此时使用模型 `mimo-v2.5`。本地 Whisper、Groq 和 DeepSeek 后端不会看到草稿，只返回纯转写文本。

## 音频去向

每次录音只由一个后端处理。Codewhale 按以下顺序选择后端，且不会更改你的聊天提供商：

1. 已设置 `CODEWHALE_ASR_MODEL` 时，使用其中指定的后端。
2. 当 `PATH` 中存在 `whisper`、`whisper.cpp`、`whisper-cpp` 或 `faster-whisper` 可执行文件时，使用本地 Whisper。音频留在你的本机。
3. 已设置 `GROQ_API_KEY` 时，使用 Groq（`whisper-large-v3-turbo`）。
4. 当当前激活提供商为 `deepseek` 或 `deepseek-anthropic` 时，使用 DeepSeek（`deepseek-asr`）。
5. 使用当前激活提供商的端点与模型 `mimo-v2.5-asr`。

`CODEWHALE_ASR_MODEL` 接受的值如下：

| 值 | 后端 |
| --- | --- |
| `local-whisper` | 使用 `tiny` 模型的本地 Whisper。可执行文件与模型必须已提前安装。 |
| `groq` | Groq。需要 `GROQ_API_KEY`。 |
| `deepseek` | DeepSeek Tools 语音识别。需要 DeepSeek 密钥。 |
| `mimo` | 当前激活提供商端点配合 `mimo-v2.5-asr`。 |

其他任何值都会被忽略，并按上述默认顺序选择。该环境变量只用于选择后端，不能指定任意模型 ID，也没有对应的配置文件选项。

如果选定的后端失败，Codewhale 会直接报告失败，不会把音频上传给其他后端。

## 关闭麦克风

设置 `CODEWHALE_DISABLE_VOICE=1` 可在本机禁用麦克风采集。此时 `/voice` 的表现与未安装录音工具相同。客户端通过 Runtime API 上传的音频不受影响，参见 [Runtime API](./RUNTIME_API.md)。

## 常见提示信息

| 提示信息 | 含义 |
| --- | --- |
| `Voice: no recording tool found. Install sox, arecord, or rec.` | `PATH` 中未找到录音工具，或麦克风已被禁用。 |
| `Voice: no API key configured for the active provider` | 即将运行的后端需要尚未设置的密钥。请配置对应密钥，或通过 `CODEWHALE_ASR_MODEL` 选择其他后端。 |
| `Voice: no speech detected, recording too short` | 录音工具未检测到高于语音阈值的声音。 |
| `Voice: transcription request failed` | 后端返回错误，具体原因附在消息之后。 |
| `Voice: nothing to send` | 转写结果为空，或在编辑器为空时说了“send it”。 |

## 从其他客户端使用

Runtime API 在 `/v1/voice` 下暴露了相同的录音器与后端选择逻辑，并在宿主机没有麦克风时支持上传音频。完整路由列表见 [Runtime API](./RUNTIME_API.md)。
