# Codewhale 中文术语表

本表用于 TUI 语言包、`docs/zh_hans/` 和网站中文词典的编辑与复核。
产品名称与行为以当前英文源码和[产品语气](VOICE.md)为准；本表统一译法，不另行定义产品权限或运行时契约。

## 翻译规则

- 保留命令、配置键、环境变量、文件路径、按键名、模型名、提供商名称、JSON 字段、错误码和 `{named}` 占位符。不要把可执行示例中的标识符翻译成中文。
- 产品模式保留 `Plan`、`Work`、`Operate`，权限姿态保留 `Ask`、`Auto-Review`、`Full Access`，团队功能保留 `Fleet`。文档首次出现时可以加中文释义；界面已有本地化标签时使用对应的统一译法。
- 面向用户使用“智能体”；只有说明父子关系、代码结构或协议时才使用“子智能体”。`subagent`、`lane` 等标识符按源码保留英文。
- 简体与繁体分别审校，不把字符转换当作完整翻译。繁体语言包仍待母语者审核；键和占位符检查通过不代表自然度或地区用语已经合格。
- 同一概念在同一文档内使用同一译法。根据上下文区分模型 token 与认证令牌、会话与对话、凭据与回执、智能体与网络代理。
- 本表与正文冲突时以本表为准；修译法时同一次改动内改完同义异形，并同步正文中指向被改标题的锚点链接。
- 译文不能扩大权限、削弱拒绝条件、把未知说成成功，或把尚未实现、仅本地验证的行为说成已上线。
- 英文源码与实现冲突时，应修正共同来源并同步译文，不以翻译悄悄消解冲突。

## 产品与交互

| 英文 | 简体中文 | 繁体中文 | 说明 |
| --- | --- | --- | --- |
| Codewhale | Codewhale | Codewhale | 保留产品名。 |
| Agent | 智能体 | 代理 | 网络 proxy 另译为代理服务器／代理伺服器。 |
| Worker | worker | worker | 保留英文；与 Agent 是两个概念。 |
| Subagent（源码标识符） | subagent | subagent | 保留英文。 |
| Sub-agent（产品词汇） | 子智能体 | 子代理 | 说明父子关系时使用。 |
| Fleet | Fleet | Fleet | 首次可释为“智能体团队”／“代理團隊”；不要以“舰队”或泛称“团队”替代产品名。 |
| Plan / Work / Operate | Plan / Work / Operate | Plan / Work / Operate | `Act`、`Agent`、`yolo` 等旧配置值按兼容性契约保留，不把它们当作当前模式名称。 |
| Ask | 询问 | 詢問 | 权限姿态的中文释义；不用“权限档位”“权限级别”。 |
| Auto-Review | 自动审核 | 自動審核 | 文档保留英文产品标签。 |
| Reviewer | 审查者 | 審查者 | 审查代码的角色；Auto-Review 判定工具调用的模型作“审核者”。 |
| Full Access | 完全访问 | 完整存取 | 不代表绕过显式拒绝、仓库保护规则或执行沙箱。 |
| Coordinator | 协调者 | 協調者 | 协调 Fleet 的会话。 |
| Advisor | 顾问 | 顧問 | 提供第二意见的模型。 |
| Tasks panel | 任务面板 | 任務面板 | 替代面向用户的 Workbar／工作栏名称；配置键不变。 |
| Settings | 设置 | 設定 | 设置界面；简体中的配置文件内容称“配置”。 |
| Thinking | 思考 | 思考 | 思考强度设置；模型类别中的 reasoning model 仍可译为推理模型。 |
| Reasoning effort | 思考强度 | 思考強度 | 对应 `/effort`（别名 `/thinking`）与 wire 字段 `reasoning_effort`；不要译为“推理强度”。 |
| Constitution | 宪章 | 憲章 | 不用“宪法”“教义”等法律或宗教类比；宪章不能授予运行时权限。 |
| Repository law | 仓库保护规则 | 儲存庫保護規則 | 保留源码中的 `repo_law` 等标识符。 |
| Allow once | 仅允许本次 | 僅允許一次 | 审批选项。 |
| Allow for this conversation | 在本次对话中允许 | 在本次對話中允許 | conversation 与 session 不混用。 |
| Always for this command | 此命令始终允许 | 此命令一律允許 | 只保存这条命令，不扩大到其他仓库。 |
| Don't allow | 不允许 | 不允許 | 拒绝是执行结果，不必作为按钮名称。 |
| Stop | 停止 | 停止 | 不把停止回合误译为删除会话。 |
| Second person | 你 | 你 | 面称读者一律用“你”。 |

## 运行时与数据

| 英文 | 简体中文 | 繁体中文 | 说明 |
| --- | --- | --- | --- |
| Engine | 引擎 | 引擎 |  |
| Runtime | 运行时 | 執行階段 |  |
| Session | 会话 | 工作階段 |  |
| Conversation | 对话 | 對話 |  |
| Turn | 回合 | 回合 | 一次请求—响应循环；不要译为“轮次”。 |
| Pass | 轮次 | 輪次 | 同一任务的多遍评审或生成（如 `--max-passes`），与 Turn 分开计数。 |
| Provider | 提供商 | 供應商 |  |
| Model route | 模型路由 | 模型路由 |  |
| Context window | 上下文窗口 | 上下文視窗 |  |
| Compaction | 压缩 | 壓縮 |  |
| Token（模型用量） | token | token |  |
| Token（认证） | 令牌 | 權杖 |  |
| Skill | 技能 | 技能 |  |
| Plugin | 插件 | 外掛 |  |
| Extension（编辑器等） | 扩展 | 擴充功能 |  |
| Hook | 钩子 | 掛鉤 |  |
| Workflow | 工作流 | 工作流程 |  |
| Receipt（执行或审查记录） | 回执 | 回執 |  |
| Approval（名词） | 审批 | 核准 |  |
| Approve（动词） | 批准 | 核准 |  |
| Authorization | 授权 | 授權 |  |
| Sandbox | 沙箱 | 沙箱 |  |
| Credential | 凭据 | 憑證 |  |
| API key | API 密钥 | API 金鑰 |  |
| Trust | 信任 | 信任 |  |
| Memory（智能体笔记） | 记忆 | 記憶 |  |
| Memory（RAM） | 内存 | 記憶體 |  |
| Repository / repo | 仓库 | 儲存庫 |  |
| Worktree | 工作树 | 工作樹 |  |
| Usage（token／费用） | 用量 | 用量 |  |
| Diff | diff | diff |  |
| Account | 账号 | 帳號 | 不用“账户”“帐号”。 |
| Gate | 门禁 | 門禁 | 准入或验证的检查点；不用“关卡”“闸门”；通知的 attention gate 另作“门控”。 |
| Posture（权限） | 姿态 | 姿態 | 与 permission 连用；不用“档位”（档位留给 Thinking tier 等分级）。 |
| Artifact | 产物 | 產物 | 不用“工件”“制品”。 |
| Transcript | 对话记录 | 對話記錄 | 语音转写仍是“转录”。 |
| Composer | 输入框 | 輸入框 | 其他界面元素另行标注时保留其专名。 |
| Modal | 弹窗 | 彈窗 | 与 dialog（对话框）区分。 |
| Overlay | 覆盖层 | 覆蓋層 | 不用“叠加层”“浮层”。 |
| Panel | 面板 | 面板 | pane 才是“窗格”，bar 才是“栏”。 |
| Envelope（协议） | 信封 | 信封 | 不用“包络”（信号处理）。 |
| Invariant | 不变量 | 不變量 | 不用“不变式”。 |
| Checkpoint | 检查点 | 檢查點 | 断点（breakpoint）另计。 |
| Quota | 配额 | 配額 | 额度（allowance、credit）另计。 |
| Subscription | 订阅 | 訂閱 | 计费套餐（plan）另作“套餐”。 |
| Billing | 计费 | 計費 | 不用“结算”“账单”。 |
| Roster | 名册 | 名冊 | 名单（list、allowlist）另计。 |
| Finding | 发现项 | 發現項 | 审查产出的问题条目。 |
| Setup（首次配置） | 设置向导 | 設定精靈 | 初始化（initialize）另计。 |
| Delegation | 委派 | 委派 | 动词 delegate 视语境可为“委托”。 |
| Onboarding | 引导 | 引導 | 不用“入门”“上手”。 |
| Streaming | 流式 | 串流 | 不用“流式传输”。 |
| Settle（自动化运行） | 了结 | 了結 | 确认启动本次运行的运行时已退出后，将本次运行标记为失败并恢复调度。 |
| Continuation（流式回答的接续） | 续写 | 續寫 | 与重放（replay）、重新发送（re-send）区分，不混用。 |
| Rate limit | 限流 | 限流 | 不用“速率限制”。 |
| Feature flag | 功能开关 | 功能開關 | 不用“特性开关”“功能标志”。 |
| Verifier | 验证器 | 驗證器 | validator 才是“校验器”。 |
| Wire protocol | 线协议 | 線協議 | 不用“传输协议”（transport protocol）。 |
| Endpoint | 端点 | 端點 | 不用“接口地址”。 |
| Registry | 注册表 | 註冊表 | 不用“登记表”。 |
| Digest（哈希） | 摘要 | 摘要 | 文件哈希时才用“指纹”。 |
| Slot | 槽位 | 槽位 | 并发位、Fleet 位置。 |
| Offload（上下文） | 转存 | 轉存 | 不要与 archive、uninstall 共用一个词。 |
| Purge（上下文） | 清理 | 清理 | 命令总称；删减历史那一步见下条。 |
| Prune（上下文） | 修剪 | 修剪 | 只指删减历史那一步，不作命令总称。 |
| Checkout | 检出 | 檢出 | `git checkout -b` 这类命令原样保留；check in 另作“检入”。 |
| Usage counting / usage reporting | 使用统计 | 使用統計 | counting 与 reporting 同作“使用统计”，不要拆成“计数”“统计”。 |

“回执”指关于执行结果的记录，不是付款收据。“凭据”指认证材料，不是执行证据。

容易撞车的几组：

- “档位”留给 Thinking tier 等分级，权限 posture 一律作“姿态”。
- “负载”指系统负载，协议 payload 作“载荷”。
- “名单”涵盖 list 与 allowlist，Fleet roster 作“名册”。
- “转录”指语音转写，会话 transcript 作“对话记录”。

## 地区用语

| 英文 | 简体中文 | 繁体中文 |
| --- | --- | --- |
| Server | 服务器 | 伺服器 |
| File | 文件 | 檔案 |
| Project | 项目 | 專案 |
| Software / program | 软件／程序 | 軟體／程式 |
| Default | 默认 | 預設 |
| Network | 网络 | 網路 |
| Support | 支持 | 支援 |
| Message | 消息 | 訊息 |
| Queue | 队列 | 佇列 |
| Terminal | 终端 | 終端機 |
| Clipboard | 剪贴板 | 剪貼簿 |
| Paste | 粘贴 | 貼上 |
| Byte | 字节 | 位元組 |
| Command | 命令 | 指令 |

## 复核与同步

1. 对照当前英文文案和调用处，检查否定、范围、默认值、失败行为、权限与费用含义。
2. 检查键集、占位符、命令、配置键、代码示例和相对链接；网站词典更改后重新导出本地 catalog。
3. 文档同步日期只反映实际完成的源码对照，不代表真实提供商调用、各平台实机验证或发布验收。
4. 将未完成的母语审校、布局检查或平台验证明确留在状态记录中，不用机械检查的通过代替它们。
