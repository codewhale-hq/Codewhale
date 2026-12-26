# `read_media` 操作指南

> 英文原文：[READ_MEDIA.md](../READ_MEDIA.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

`read_media` 是 Codewhale 中安全的一等图像读取与预处理工具。它让具备视觉能力的编程模型在严格的安全边界、内存限制和隐私防护下检查视觉资产（架构图、UI 原型、截图、渲染图表）。

---

## 1. 概览与适用范围

- **支持的格式：** PNG、JPEG、GIF、WebP。
- **不在范围内：** 刻意排除了视频文件、音频流以及后台／自动截屏监听。
- **提供商无关的接入方式：** 解码并规范化后的图像会转换为各受支持提供商的原生图像块（OpenAI Chat Completions、Anthropic Messages 与 OpenAI Responses API）。

### 向智能体展示截图

- 在输入框（composer）按 `Ctrl+V` 粘贴剪贴板中的图像，或对已有的 PNG、JPEG、GIF、WebP 运行 `/attach <path>`。
- 将图像文件拖入终端，或粘贴其绝对路径（纯路径、带引号、shell 转义格式或 `file://` URL），也会以同样方式附加。只有当粘贴内容中的每一个路径都指向已存在的图像文件时，才会转为附件；否则仍作为普通文本处理。仅支持文本的模型会收到一条提示，而不会收到图像本身。
- 每张已附加的图像都会在输入框上方以真彩色字符单元格缩略图绘制：从左到右排列，共用同一行，下方显示文件名（单张图像）或数量（多张图像）。
  图像就是普通的字符输出：`▀` 半块字符，上方像素作前景色，下方像素作背景色。
  它不依赖特定图形协议，因此在 Windows Terminal、iTerm2、Terminal.app、GNOME Terminal、Konsole 和 WezTerm 上都能渲染。
  只声明支持 256 色或 16 色的终端（包括 Terminal.app）会收到降采样调色板。
  在 ASCII 安全模式下会跳过缩略图；解码期间它不占用终端行数。
- macOS 临时的 `NSIRD_screencaptureui` 路径在导入时会被复制到 Codewhale 的稳定附件存储中。
- 请显式要求智能体检查该截图。图像只会在该显式回合操作中发送；仅仅存在截图路径或产物文件不会触发后台分析。

### 粘贴图像的存储

通过剪贴板粘贴的图像会以 `clipboard-<number>.png` 的形式保存在 `~/.codewhale/clipboard-images/`（当没有可用主目录时保存在 `<workspace>/clipboard-images/`），附件记录该绝对路径。图像字节会在构建请求消息时写入请求体，因此后续即使文件丢失也不会导致会话恢复失败；但如果编辑并重新发送一条旧消息，则会按路径重新附加，若图像已缺失则报错而不会发送。

Codewhale 不会自动删除这些文件。如需回收磁盘空间：

```sh
codewhale sessions prune-images                 # report only
codewhale sessions prune-images --apply         # delete what the report lists
codewhale sessions prune-images --older-than-days 30
```

该命令只列出同时满足两个条件的图像。一是 Codewhale 状态目录、会话目录和运行时任务存储下，已经没有任何文件再引用它：已保存会话、检查点、归档、运行时线程、输入框暂存与历史记录都算引用。二是它已经超过宽限期（默认 7 天）。这样草稿或正在运行的回合仍能保留自己的图片。
如果上述目录中有文件无法读取，该命令只报告发现的情况，不删除任何东西。若某个文件仍被其他进程占用，这在 Windows 上较常见，会报告并跳过。执行 `--apply` 前请先关闭打开中的 Codewhale 会话。

### `Ctrl+V` 如何传给 Codewhale

大多数终端会自行接管粘贴快捷键，而 Windows Terminal 会把 `Ctrl+V` 转换为粘贴剪贴板中的*文本*。当剪贴板中只有图片时没有文本内容——但 Windows Terminal 仍会发送一次**空的**括号粘贴（bracketed paste）事件。这是刻意设计的行为：其粘贴处理代码的注释就是 `// LOAD BEARING: Send an empty bracketed paste even if the clipboard was empty`。应用程序正是借此得知用户执行了粘贴，即便剪贴板里没有终端可读的内容。Codewhale 会把空粘贴视为“自行向剪贴板查询”，并将图片附加进来。

如果粘贴完全没有反应：

- 终端可能不支持或未响应括号粘贴。Codewhale 在启动时会启用该模式，但忽略该请求的终端不会发送对应事件。
- 在未转发图形显示的 SSH 会话中，远端主机无法读取你的本机剪贴板；粘贴仍由终端接管，只能传送文本。

`read_media` 是对应的智能体侧路径，用于在任务后续阶段检查另一张图像，无需操作者再次手动附加。日常使用的 `read` 工具同样会把 PNG、JPEG、GIF 或 WebP 作为图像内容返回（超过内联限制时会自动缩小）。这两个工具都可以打开用户从工作区外附加的图像——但仅限该确切文件本身，而不开放其所在目录。

---

## 2. 启用与目录策略

- **默认关闭／延迟加载：** 为节省模型上下文预算，`read_media` 注册为延迟加载工具（`defer_loading = true`），不占用默认核心工具目录中的活跃槽位。
- **模型显式调用：** 当模型或用户请求媒体检查时，按名称显式调用该工具。
- **预加载配置：** 如果希望在模型工具目录中始终预加载 `read_media`，可以按如下方式配置：

```toml
[tools]
always_load = ["read_media"]
```

---

## 3. 工具参数与 Schema

```json
{
  "path": "docs/architecture.png",
  "crop": {
    "x": 100,
    "y": 50,
    "width": 800,
    "height": 600
  },
  "detail": "auto"
}
```

| 参数 | 类型 | 必填 | 说明 |
|-----------|------|----------|-------------|
| `path` | string | **是** | 图像文件的工作区相对路径，或受信任的外部路径。 |
| `crop` | object | 否 | 可选的像素裁剪边界框 `{ "x": u32, "y": u32, "width": u32, "height": u32 }`（从 0 开始索引）。 |
| `detail` | string | 否 | 分辨率目标：`"auto"` 最大 2048px，为默认值；`"low"` 最大 1024px；`"high"` / `"original"` 最高 4096px。 |

---

## 4. 安全、隐私与护栏

### 4.1. 工作区边界与凭据保护
- **工作区隔离：** 路径必须解析在工作区或用户批准的受信任外部路径（`/trust`）之内。指向受信任根目录之外的符号链接逃逸会被拒绝。
- **凭据保护：** Codewhale 配置文件与敏感目录（`config.toml`、`.codewhale/`、`.deepseek/`、secrets 目录）不能通过 `read_media` 读取，调用时会以 `PermissionDenied` 失败。

### 4.2. 解压炸弹与内存限制
- **源文件字节上限：** 解码前允许的最大源文件大小为 **20 MiB**（`MAX_SOURCE_IMAGE_BYTES`）。超大文件在分配内存前即被拒绝。
- **尺寸护栏：** 允许的最大图像宽度与高度为 **8192 px**（`MAX_IMAGE_DIMENSION`）。
- **像素预算：** 允许的最大总像素数为 **33,554,432 像素**（约 3350 万像素，`MAX_IMAGE_PIXELS`）。
- **内存上限：** 解码期间的安全内存分配上限为 **64 MiB**（`MAX_DECODE_ALLOC_BYTES`）。
- **传输载荷上限：** 重新编码后的图像载荷上限为 **5 MiB**（`MAX_WIRE_IMAGE_BYTES`），以符合提供商限制。
- **交付预算：** 默认读取（`detail` 为 `auto`/`low`）会沿 JPEG/PNG 质量阶梯重新编码，以符合 **256 KiB** 的交付预算（`READ_IMAGE_BYTE_BUDGET`）；`high`/`original` 细节级别和裁剪读取保留完整的 5 MiB 传输预算。

### 4.3. 活跃路由的视觉能力检查
- 在读取图像前，`read_media` 会检查 `context.route_capabilities.image_input`。
- 如果当前活跃模型路由明确不支持视觉输入（`CapabilityState::Unsupported`），工具会返回一条可操作的错误提示，引导操作者切换至视觉模型：

```text
read_media: the active model route does not support image input. Switch to a route marked vision-capable with /model, or configure the route's image_input capability, then try again.
```

只有明确已知为 `Unsupported` 的能力状态才会阻止显式工具调用。`Unknown` 状态会被刻意放行，与常规附件路由行为一致：自定义与自托管提供商通常不会发布模态元数据，因此以提供商响应本身为准。需要默认拒绝（fail-closed）路由的操作者可以显式配置该路由的 `image_input` 能力。

---

## 5. 类型化回执与协议集成

每次成功执行都会产出：
1. **可读回执（`content`）：** 汇总原始格式、源尺寸与最终尺寸、裁剪详情和字节大小。
2. **类型化 JSON 元数据（`metadata`）：** 包含结构化的尺寸、裁剪与字节信息，不暴露凭据或内部令牌。
3. **富图像内容块（`content_blocks`）：** 附带标准化的 `ToolResultContentBlock::Image`，由各提供商适配器装配到出站请求中：
   - **OpenAI Chat Completions：** 在后续用户消息中添加 `image_url` 块。
   - **Anthropic Messages：** 在 `tool_result` 块内添加 `image` base64 来源。
   - **OpenAI Responses：** 在函数调用输出内添加 `input_image` 块。
