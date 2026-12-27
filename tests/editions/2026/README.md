# Frozen Edition 2026 corpus (AE-重构方案 §6.3 / Phase 4.4)

每个子目录是一个**不做任何源码修改**必须持续编译并通过的 2026 版程序：

- `src/main.ae`（或 `main.ae`）：冻结源码，收录后不得编辑。每个目录只能有一个入口。
- `expected.stdout`：当前编译器（JIT 与 `--interp` 两种模式输出一致）的基准输出。

验证入口：`tests/pure_cli_tests.rs` 的 `edition_2026_frozen_corpus_runs_unmodified`
对每个成员同时跑 `ae run` 与 `ae run --interp` 并比对 stdout。仅将 CRLF 统一为 LF，保留首尾空格和末尾换行。

收录规则：

1. 成员必须自包含。收录时可将依赖仓库布局的相对导入改成 `std/...`，并在源码中注明来源，参见 `csv_analytics` 和 `base64_demo`。
2. 输出必须确定（无时间、无随机、无环境依赖）。
3. 新增成员优先覆盖语言面：容器、枚举与方法、闭包、字符串、标准库。
4. 在 `tests/editions/mod.rs` 中登记新增的必保成员。CLI 测试与差异测试共用按名称排序的成员列表。
