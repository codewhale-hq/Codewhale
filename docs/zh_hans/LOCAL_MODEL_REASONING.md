# 本地模型推理控制

> 英文原文：[LOCAL_MODEL_REASONING.md](../LOCAL_MODEL_REASONING.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

`vllm` 的 Chat Completions 路由也用于服务本地 SGLang 部署。
服务器协议本身不定义模型模板的思考强度阶梯（reasoning ladder）。
经审定的模板事实记录在 `crates/config/src/local_reasoning.json` 中，用来细化这条路由的行为：

| 服务的模型系列 | 可选控制项 | 协议传输值 |
| --- | --- | --- |
| Qwen3.8-27B、Qwen3.8-Flash-Next | off、low、medium、max | 思考开关；low、medium、xhigh |
| Ornith-1.5-35B-A3B、Qwen3.6-35B-A3B | off、high (on) | 仅思考开关 |
| GLM-5.3-Flash | low、high、max | low、high、max |
| DeepSeek-V4-Flash-Vision-Exp | off、low、high、max | 既有思考开关；low、high、max |

Qwen3.8 的 `high` 偏好是它最深档位的旧名称，现在发送 `xhigh`；它的模板拒绝字面值 `high`。
只消费思考开关的模板，不再收到虚构的强度级别。
GLM 和 DeepSeek 的旧 `medium` 偏好，会映射到它们支持的中间档位 `high`。
在 GLM 这种始终开启思考的档位上，过时的 `off` 偏好会被规范化为 `low`。
DeepSeek-V4-Vision 保留原有的 Off 请求写法。这项兼容性改动不会仅凭强度枚举，
就推断出新的「无法关闭思考」限制。模型特定的思考强度通过 `chat_template_kwargs.reasoning_effort` 传递；
顶层的 effort 字段会被省略，以免较旧的 OpenAI schema 在渲染模板之前拒绝 `xhigh`/`max`。
注册表记录来源版本和旧别名；规范化处理不会改写已保存的设置。

规范后的服务模型 ID 必须匹配某个经审定的名称系列。名称系列允许带可选的仓库前缀，
以及量化或部署后缀。未知 ID、不相关的版本以及其他提供商路由，都保持原有行为。
自定义模板如果用了规范名称，可能与上面这些事实不同；不要假定任意本地别名或自定义模板会被自动识别。

这项机制只修改思考相关字段。端点选择、凭据、消息、工具、流式、采样、token 限制、重试和权限检查，
各自保留原有的负责模块。这段逻辑不会启动、探测或重新部署任何模型。
