# 本地模型推理控制

> 英文原文：[LOCAL_MODEL_REASONING.md](../LOCAL_MODEL_REASONING.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-06。

`vllm` 的 Chat Completions 路由也服务于本地 SGLang 部署。服务端协议本身并未定义模型模板的推理强度档位（reasoning ladder）。经过审定的模板事实存放在 `crates/config/src/local_reasoning.json` 中，用于细化该路由的行为：

| 服务的模型系列 | 可选控制项 | 协议传输值 |
| --- | --- | --- |
| Qwen3.8-27B、Qwen3.8-Flash-Next | off、low、medium、max | 思考开关；low、medium、xhigh |
| Ornith-1.5-35B-A3B、Qwen3.6-35B-A3B | off、high (on) | 仅思考开关 |
| GLM-5.3-Flash | low、high、max | low、high、max |
| DeepSeek-V4-Flash-Vision-Exp | off、low、high、max | 既有思考开关；low、high、max |

Qwen3.8 的 `high` 偏好是其最高档位的旧名称，现会发送 `xhigh`；其模板会拒绝字面值 `high`。仅消费思考开关的模板不再接收虚构的强度级别。GLM 和 DeepSeek 的旧 `medium` 偏好会映射到它们支持的中间档位 `high`。在始终开启思考的 GLM 档位上，过时的 `off` 偏好会被规范化为 `low`。DeepSeek-V4-Vision 保留其原有的 Off 请求写法；这项兼容性改动不会仅凭强度枚举就推断出新的“无法关闭思考”限制。模型特定的思考强度通过 `chat_template_kwargs.reasoning_effort` 传递；顶层的 effort 字段会被省略，以免较旧的 OpenAI schema 在渲染模板前拒绝 `xhigh`/`max`。注册表记录了来源版本和旧别名；规范化处理不会改写已保存的设置。

规范化后的服务模型 ID 必须匹配某个经过审定的名称系列（允许带有可选的仓库前缀以及量化／部署后缀）。未知 ID、不相关的版本以及其他提供商路由均保持原有行为。使用规范名称的自定义模板可能与上述事实不同；不要假定任意本地别名或自定义模板会被自动识别。

此项机制仅修改思考相关字段。端点选择、凭据、消息、工具、流式传输、采样、token 限制、重试和权限检查均保留各自原有的负责模块。该逻辑不会启动、探测或重新部署任何模型。
