# 构建与测试性能

> 英文原文：[BUILD_PERFORMANCE.md](../BUILD_PERFORMANCE.md)。

## 选择检查范围

在仓库根目录运行以下命令。最后一行是局部测试示例，请按需替换包名、路径或筛选条件。

```sh
scripts/dev-test.sh --status
scripts/dev-test.sh --list
scripts/dev-test.sh crates/command-contract/src/elapsed.rs
```

[dev-test.sh](../../scripts/dev-test.sh) 选择对应的包，在临时主目录下运行测试。
若已安装 nextest，脚本会优先使用它。设置 `CODEWHALE_DEV_NEXTEST=0` 可改用 Cargo
测试运行器。请核对实际执行的测试名称和数量。包括文档测试在内的完整检查见
[推送前验证](../../CONTRIBUTING.md#pre-push-verification)。

## 隔离构建

[dev-cargo.sh](../../scripts/dev-cargo.sh) 和 [dev-test.sh](../../scripts/dev-test.sh)
共用[缓存设置](../../scripts/dev-cache.sh)。默认情况下，各工作树在 `CODEWHALE_CACHE_ROOT`
下使用独立的中间目录。显式指定的 Cargo 目标目录和构建目录优先。并发构建共用目标目录
可能导致锁等待。运行 `scripts/dev-cache.sh --status` 查看实际路径和编译器包装器。
只有关闭增量编译后，脚本才会自动启用 sccache。

### 低内存构建（内存小于 16 GB 或交叉构建）

限制并发任务数可以避免同时构建 TUI 库和测试二进制文件。可仅对单条命令设置限制。

```sh
CARGO_BUILD_JOBS=1 scripts/dev-test.sh tui
```

筛选测试只能缩小执行范围，仍然需要编译测试二进制文件。如果单个编译器进程仍然超出
内存限制，请保持 `CARGO_BUILD_JOBS=1`，再尝试设置 `CARGO_PROFILE_DEV_CODEGEN_UNITS=4`。
这样可能增加构建时间。
交叉构建时可以给 Cargo 传入 `-j1`。

## 测量本地构建

保持机器、工具链、构建配置、功能开关和测试范围一致，记录缓存状态和其他并发任务。
分别比较全新构建和重复编辑。构建时加上 `--timings`，区分编译、链接和测试耗时。
更改依赖关系时，请检查[运行时与终端的边界](../design/TUI_DECONSTRUCTION.md)
和对应的 Cargo 依赖树。

托管缓存键、保存条件和测试分片以 [CI 工作流](../../.github/workflows/ci.yml) 为准。
重新运行时如果意外重编译了依赖，请检查失败任务中恢复和保存缓存的日志。
