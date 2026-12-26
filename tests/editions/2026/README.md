# Frozen Edition 2026 corpus (AE-重构方案 §6.3 / Phase 4.4)

每个子目录是一个**不做任何源码修改**必须持续编译并通过的 2026 版程序：

- `src/main.ae`（或 `main.ae`）：冻结源码，逐字来自 `examples/`，不得编辑。
- `expected.stdout`：当前编译器（JIT 与 `--interp` 两种模式输出一致）的基准输出。

验证入口：`tests/pure_cli_tests.rs` 的 `edition_2026_frozen_corpus_runs_unmodified`
对每个成员同时跑 `ae run` 与 `ae run --interp` 并比对 stdout。

收录规则：

1. 成员必须自包含——不得依赖仓库内其他路径的相对导入
   （`use "../std/..."` 的成员需要等 harness 支持 std 相对解析后再收录，
   例如 `csv_analytics`、`base64_demo`）。
2. 输出必须确定（无时间、无随机、无环境依赖）。
3. 新增成员优先覆盖语言面：容器、枚举与方法、闭包、字符串、标准库。