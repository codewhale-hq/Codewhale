# 原生运行时（Native Runtime）接入

> 英文原文：[NATIVE_RUNTIME.md](../NATIVE_RUNTIME.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

`native_runtime_v1` 是一项范围很窄的能力，用来扩展已通过认证的本地 Control。
它不会启用已暂停的 App Server v2 迁移，也不会改变兼容模式 Control 的无工具权限边界。
使用之前，必须已经有一个正在运行、且已被捕获的 owner 进程。

用下面的命令启动 Desktop 选定的可执行文件：

```
codewhale app-server --stdio --attach-only --native-runtime
```

第一帧 JSONL 是 JSON-RPC 2.0 请求 `runtime/attach`，必须带请求 ID 和一组封闭参数：
`contract_version:1`、`target_id`、正整数 `selection_revision`、规范化的绝对路径 `workspace`，
以及 `expect_owner`，也就是现有的 `RuntimeOwnerReceipt`。
确认响应会回显全部绑定字段，以及 `capabilities:["native_runtime_v1"]`。
收到确认后，发送现有的 `initialize` 请求。辅助进程会校验这条确认响应，再向 owner 发送 `initialized` 通知。
初始化完成前，不接受任何操作。遇到 EOF 会解除所有观察（observation）订阅。
没有启动回退机制，也不会自动重放变更（mutation）操作。

Desktop 可以在同一次调用上加 `--describe-target`。此时标准输入只发送一条 `runtime/describe-target` 请求，
参数包括 `contract_version:1`、`workspace`、`expected_pid`、`expected_data_dir`，以及可选的 `config_path`。
该进程会继承所选 supervisor 被捕获的环境变量。其中 `CODEWHALE_HOME` 和 `CODEWHALE_RUNTIME_DIR`
决定 Engine 自身端点解析器的取值。`expected_data_dir` 必须是 Runtime 存储目录的实际规范化路径，而不是哈希值。
这次探测在不创建存储目录的前提下完成认证，返回 `contract_version`、`workspace`、`expect_owner` 和 `capabilities`。
这个操作是异步的，完成后 Desktop 必须重新校验当前选中的 supervisor 和目录。
目标记录（target-record）的路径、以及携带凭据的描述符，都不属于这套 API。

封闭的请求 DTO 和方法名统一定义在 `crates/app-server-protocol/src/runtime.rs` 的 `NativeRuntimeRequest` 中。
现有的 Runtime 返回结果保持不变。未知字段和未知方法一律拒绝。
一条连接最多允许 64 个并发请求和 16 个观察订阅，单帧及输出字节上限均为 8 MiB。
未完整的 JSONL 输入与已受理的请求体共用 8 MiB 字节预算。现有的 WebSocket 传输层和 JSON 解码器，
另外各自有有限的单帧缓冲区。这只是待处理输入的上限，不是整个进程的堆内存上限。
订阅确认响应先发出，随后才是携带原始日志帧（journal frame）的 `runtime/event` 通知。
`stream.end` 帧保留其可空序号。取消订阅只解除附着关系。出现背压时会终止该观察订阅，或关闭通道。
`last_sent_sequence` 只在写入器成功刷新（flush）后才更新，并不代表客户端已经处理完。
重新连接需要重新获取选中回执，且不会重放此前的变更操作。

账号状态只读。以下能力都不对外暴露：账号租约（lease）、导入、退出登录、配置写入、认领（claim）、
关机、任意 HTTP/RPC 调用、动态工具注入、权限提升，以及提交用户输入。
待处理的交互式输入仍可在 Runtime 的线程详情中查看，也可以在 Desktop 中作答。
Chrome 原生消息分块与目标记录的文件校验，由 native-host 安装器和适配器负责。
本 Engine 接口不授权执行来自未校验目标记录的二进制路径。
源码层面支持跨平台，不等于 Windows 上已安装环境的 ACL 或命名管道验收通过。
