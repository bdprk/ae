# `ae` 对标 Pi 的底座交接

## 交接对象与目的

本文面向继续推进 `ae` 的另一个 Agent，说明完整目标、已经落地的能力、验证证据、仍然存在的缺口以及下一阶段的执行顺序。当前阶段把语言核心、协议网络、终端与 Unicode、子进程与 PTY、工程设施五条线推进到了可以组合出 Pi 级 coding agent 的底座阶段；产品化仍以实现“剩余缺口”中列出的边界能力为准。

## 仓库与环境

- 仓库：`D:\用户\trevv\桌面\ae\ae`
- 分支：`main`
- 远程默认分支：`origin/main`，已推送本轮修改。
- 构建主机：InstaBox `eva`
- 服务器源码目录：`/data/workspace/ae-server/lang-core`
- 服务器目录不是 Git 仓库，本地与服务器之间需要显式同步。
- 所有 Rust 构建、测试、格式化在 `eva` 执行；本机没有默认 Rust toolchain。
- 每次 PowerShell 工具调用必须显式指定 `"shell":"powershell"`。

## 完整目标

把 `ae` 推进到能够编写完整 Pi 级 coding agent 的底座，覆盖以下五块能力。

1. **语言核心**
   - 泛型容器、递归类型、`dyn Trait`、闭包与 `Fn`/`FnMut`/`FnOnce` 回调、自动 `Drop`。
   - 泛型 `Result[T, E]`、`?` 传播、跨模块错误转换和错误上下文。
   - 原生动态库或 WASM 插件宿主，用于扩展工具、Provider、生命周期钩子和 TUI 组件。
2. **网络与协议**
   - TLS/HTTPS、HTTP/1.1 Keep-Alive 连接池、gzip/deflate、Base64 与大字节缓冲。
   - 可取消的 SSE 流与 HTTP 流读取。
   - JSON-RPC 2.0 双向消息路由、本地 MCP stdio 长连接、远程 Streamable HTTP/SSE MCP。
3. **终端与 Unicode**
   - 跨平台 raw mode、异常退出恢复、resize 事件。
   - 完整按键与组合键、鼠标、bracketed paste 事件解析。
   - 剪贴板读写、Unicode 显示宽度、字素簇和差分渲染。
4. **高级子进程**
   - 独立 stdin/stdout/stderr 流、非阻塞/超时/取消读取、双向写入。
   - POSIX PTY 与 Windows ConPTY、窗口调整和进程组/Job Object 清理。
   - 流式缓冲有界，关闭后不泄漏线程、描述符或子进程。
5. **工程基础设施**
   - 统一事件循环或可组合调度层，协调 UI、网络、进程与取消。
   - 结构化日志、崩溃回溯、文件锁、原子替换、符号链接和 `.gitignore`。
   - 进入 TUI 后仍能把诊断可靠写入文件，并确认异常路径不损坏会话数据。

## 已完成能力

### 语言核心与插件

- `Vec[T]`、`Map[K, V]`、`Option[T]`、`Result[T, E]` 和泛型实例化已存在；递归值可以通过 `Box[T]` 或 raw pointer 形成间接递归布局。
- `dyn Trait` 已覆盖 `value as dyn Trait`、trait object 参数/返回值、结构体字段和 `Vec[dyn Trait]`，并在 legacy、pure MIR/C 后端生成 vtable、适配函数和释放 thunk。
- 闭包覆盖直接调用、非捕获函数指针、捕获环境、`Fn`/`FnMut`/`FnOnce` 约束和拥有捕获的 `impl Fn*` 返回。
- 自动 `Drop`、字段/容器元素释放、move 后清理和 trait-object 析构已接入运行时。
- `?` 支持同错误类型传播、`TargetError::from(source_error)` 的 inherent 或 `From` trait 转换，以及内建 `string -> ErrorContext` 转换。
- `std/core/error_chain.ae` 提供结构化 `ErrorChain`：根 code/message 与有序上下文层分离，支持文本和 JSON 格式化。
- `std/std/plugin.ae` 提供原生动态库加载与 C ABI `const char *entry(const char *input)`；结果上限 16 MiB，最多 32 个库。POSIX pure C 在 re-exec worker 中隔离崩溃与超时，支持可选 `ae_plugin_abi_version`/`ae_plugin_init`/`ae_plugin_shutdown`。
- 嵌套结构体字段赋值按 partial move 处理：`dest = source.field` 与 `dest.field = source.field` 只复制一次叶子，源叶子作废，避免浅拷贝导致的 double free。

### 网络、流与 MCP

- HTTP/1.1 Keep-Alive、连接池、gzip/deflate、Base64 字节接口和流式 HTTP body 读取已具备。
- pure C TLS 路径在 POSIX 使用 OpenSSL 证书链与主机身份校验：DNS 使用 `SSL_set1_host`，IP 使用 IP SAN；Windows 使用 SChannel hostname 校验。
- `http_stream_next_cancel`、`tls_wait_read_cancel`、`io_wait_proc`、`io_wait_tcp`、`io_wait_tls` 组成统一可取消等待接口，预算使用单调时钟。
- `std/std/json_rpc.ae` 提供数值/字符串/null 标识符严格校验、可跨 chunk 的 `JsonRpcLineDecoder`、按请求类型路由的 `JsonRpcInbox`、服务端主动请求与响应匹配。
- `std/std/mcp_server.ae` 是有状态双向 MCP 会话，支持批量、通知、`initialize`、`ping`、`tools/list` 和 server-initiated request。
- `std/std/mcp_http.ae` 支持 POST 流式请求、GET 长监听、`Mcp-Session-Id`、`Mcp-Protocol-Version`、`Last-Event-ID`、逐事件读取、取消与超时；`McpHttpReconnect` 支持断线重连并保留会话与事件游标。
- `std/std/http_sse.ae` 支持跨 chunk 解析、事件字段组合和 `sse_finish`。
- `std/std/provider.ae` 提供 OpenAI Chat/Responses、Anthropic Messages 和 Gemini `generateContent` 的请求构造与增量 SSE 归一化；包含 API key/Bearer 鉴权、失败分类、`Retry-After`/指数退避、请求重开，以及非阻塞 `ProviderRetryPolicy` 与 `provider_http_flow_begin`/`next`/`resume` 驱动。
- `std/std/oauth.ae` 提供 OIDC/RFC 8414 discovery、RFC 8628 device authorization/token polling、refresh-token grant、过期判断与刷新令牌合并；`std/std/oauth_store.ae` 提供带 advisory lock 与原子替换的凭据持久化。

### 终端、Unicode 与渲染

- `std/std/term_event.ae` 的 `KeyStream` 可跨读取解析 CSI、SS3、kitty keyboard protocol、UTF-8 与 bracketed paste，覆盖方向键、Home/End、F1-F24、Ctrl/Alt/Shift/Super/Hyper/Meta、鼠标与 Alt/control 字节。
- paste 缓冲上限 1 MiB；溢出状态显式可见，`term_key_stream_flush` 处理超时后的不完整序列。
- `std/std/term_input.ae` 复用同一个解析器生成统一按键名。
- pure C 运行时：POSIX raw mode 保存完整 `termios`，在正常退出、`atexit` 与 SIGINT/SIGTERM/SIGHUP/SIGQUIT 路径恢复；Windows 保存输入/输出 console mode 并注册 `SetConsoleCtrlHandler`。
- POSIX `SIGWINCH` 与 Windows `WINDOW_BUFFER_SIZE_EVENT` 驱动 `TermResizeWatch`；Windows 检测 resize 时不丢弃队首按键。
- `term_clipboard_query` 与 `term_clipboard_parse` 支持 OSC 52 查询、噪声跳过、BEL/ST 终止和 Base64 解码。
- `term_kitty_query`、`term_kitty_push`、`term_kitty_pop` 与 `term_kitty_parse_response` 提供 kitty 键盘协议握手；`term_resize_dispatch` 提供单次 poll 的非捕获回调封装，`event_loop` 提供 `TerminalReady` 与 `event_loop_take_terminal_input`。
- `std/core/unicode_width.ae` 由 Unicode 18.0.0 UCD 数据生成，覆盖完整 `Grapheme_Cluster_Break`、`Extended_Pictographic`、`Indic_Conjunct_Break`、`East_Asian_Width` 和 general category 表；`tests/run/unicode_uax29_cases.ae` 跑官方 `GraphemeBreakTest.txt` 全量语料。
- `std/std/term_editor.ae` 提供字素感知的多行编辑器；`std/std/term_select.ae` 提供弹窗选择器；`std/std/syntax_highlight.ae` 提供基础多语言行级高亮；`std/std/term_frame.ae`、`term_screen.ae`、`term_table.ae` 提供差分渲染组件。

### 子进程与 PTY

- `std/std/proc.ae` 提供独立三流 `Child`：stdout/stderr 各自读取线程、stdin 双向写入、`proc_read`/`proc_read_timeout`/`proc_wait_read`、进程组与 `terminate`。
- POSIX 输出 reader 使用 `poll(100 ms)` 与停止标志，关闭时线程可在约 100 ms 内退出；每流缓冲约 1 MiB，满时形成背压。
- spawn/PTY 使用同步 pipe，确保父进程返回前子进程已建立进程组/会话；父进程忽略 SIGPIPE，子进程 exec 前恢复 `SIG_DFL`。
- Windows 使用 `CreateProcessW` + `CREATE_SUSPENDED` + Job Object + `ResumeThread`，三流 reader 使用 `PeekNamedPipe`/`ReadFile` 轮询、SRW + condition variable、有界缓冲和停止标志。
- `std/std/pty.ae` 提供 `Pty` 的 read/write/resize/finish/terminate/close；Windows 使用 `CreatePseudoConsole`、`ResizePseudoConsole`、`ClosePseudoConsole` 与 `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE`。

### 工程设施

- `std/std/event_loop.ae` 提供协作式非阻塞事件循环，复用定时器、TCP/TLS socket、子进程 stdout/stderr 与终端输入，支持槽位复用、删除和单调时钟 deadline。
- `std/std/log.ae` 提供结构化日志文本行；`std/std/log_file.ae` 提供文件 sink，对 target/message 的换行转义，保证一条事件一行。
- `AE_BACKTRACE=1` 在 pure C 运行时主线程与工作线程失败路径输出原生回溯；POSIX 通过 `dladdr` + `addr2line` 解析函数与 `file:line`，失败时回退模块偏移。
- `std/std/fs_lock.ae` 提供跨进程 advisory lock；`std/std/fs_atomic.ae` 提供 temp + rename + `fsync`；`std/std/fs_link.ae` 提供符号链接读写；`std/std/gitignore.ae` 提供 `.gitignore` 规则匹配。
- `std/std/io_cancel.ae` 提供进程/TCP/TLS 等待与取消组合；`std/std/sync/cancel.ae` 提供原子取消 token。

### 自举与示例

- `selfhost/typechecker.ae` 的整数字面量 cast 越界检查覆盖括号剥离、下划线规范化、u64/i64 上限比较，诊断与主编译器逐字对齐；`scripts/typechecker_parity.py` 的 pure/legacy 结果均为 `24 agreed, 0 diverged`。
- `examples/pi_coding_agent.ae` 组合了 7 个工具、两轮模型流、连接池、会话压缩、JSONL 日志、`.gitignore` 扫描和差分帧渲染。

## 验证证据

以下验证均在 `eva:/data/workspace/ae-server/lang-core` 执行。

- `cargo test --test execution --locked`：`421 passed; 0 failed`。
- `cargo test --workspace --locked`：通过（含 doc-tests）。
- `cargo clippy --workspace --all-targets --locked -- -D warnings`：通过。
- `python3 scripts/arch_lint.py --check`：通过，342 个 Rust 文件，最大 747 行。
- `python3 scripts/std_doc_check.py`：240 个 public stable item 全部有文档。
- `python3 scripts/std_layering.py`：通过。
- `pure_e2e_corpus_gate`、`pure_route_coverage`、`pure_mir_p31`、`pure_mir_e2e_p32`、`pure_cli_tests`、`snapshots`：全部通过。
- `pure_examples_gate -- --ignored`：232/232 示例与 legacy 后端输出一致。
- `scripts/verify_generated_c.py --leak`：PASS，leak blocks=0，bytes=0。
- 新增 fixture 在 pure 与 legacy 后端输出一致；`emit-pure-c` 生成代码通过 `gcc -std=c11 -Wall -Wextra -Werror`。
- `struct_field_assign_move` 通过 ASan/UBSan，无 double free、无泄漏报告。
- `unicode_uax29_cases` 对官方 `GraphemeBreakTest.txt` 全量语料 0 mismatch。
- 终端恢复路径实测：正常退出、除零 trap、阻塞读取时 SIGTERM 三条路径均恢复 termios；raw mode 下 Ctrl-C 字节作为普通输入读取。
- TLS 校验实测：自签 CA 仅含 `DNS:localhost` 时 `localhost` 成功、`127.0.0.1` 失败；加入 IP SAN 后 IP 连接成功。
- Windows 目标：`proc_streams`、`proc_event`、`proc_cancel`、`proc_run_cancel`、`pty`、`term_event` 通过 Zig 交叉编译；非交互语料由 Windows CI 运行。交互式 ConPTY 与 raw-console 行为仍需在原生 Windows 控制台手工验证。

## 剩余缺口与优先级

### P1：Pi 级产品仍需要的边界能力

1. **插件沙箱与完整扩展 ABI。** POSIX pure C 已隔离崩溃与超时，但仍是文本 C ABI；Windows 与 legacy 仍为进程内加载。当前不支持回调、ae struct、所有权句柄、Provider lifecycle hook、第三方 WASM 沙箱、签名校验或能力/内存配额；解释器不支持加载原生库。
2. **通用 trait/错误系统。** `dyn Trait` 不支持 associated types、泛型方法或外部 ABI；`?` 要求一个显式可发现的单参数 `from` 转换；`ErrorContext` 仍只有 `code/message/context`，不会自动保存 source chain、位置或回溯。
3. **事件循环性能与覆盖。** 当前循环是单线程、逐源探测、每轮最多等待一个源 5 ms 的协作调度器，不是 epoll/kqueue/IOCP reactor。终端输入已接入 `TerminalReady`，`HttpBody` 与 channel 仍需调用方在循环外组合。
4. **HTTP/MCP 生产策略。** 已有失败分类、重试延迟、请求重开、OAuth discovery/device/refresh 与 `Last-Event-ID` 恢复；自动重试调度循环、MCP 自动重连、凭据持久化已补齐，HTTP/2 与 HTTP/3 仍未实现。
5. **终端协议覆盖。** 当前解析器覆盖常见 xterm/VT 与 kitty keyboard protocol 序列，不覆盖任意终端专有键表或完整 UAX #29 字素规则之外的终端扩展；OSC 52 查询依赖终端策略；标准库没有 raw stdout writer，`print` 的换行不能用于查询；resize 仍是轮询或单次 poll 回调。
6. **崩溃诊断的符号化。** POSIX pure C 已调用 `addr2line`；legacy 后端仍只有模块/帧信息；Windows 未接入 PDB 或源码行解析。
7. **跨后端一致面。** 新事件循环、进程、终端和 Windows 运行时能力主要属于 pure C 后端；legacy 运行时未获得 Windows 子进程、ConPTY、raw-mode 和 resize 入口。Windows CI 已覆盖非交互语料，交互式 ConPTY 与 raw-console 恢复仍需手工验证。

### P2：进一步产品化

- 把 Provider 的失败分类、OAuth refresh 与 `provider_http_reopen` 组合成自动重试/刷新调度，并把凭据持久化接入真实登录流程。
- 把工具执行、MCP、取消、日志和 TUI 组合成可恢复的 session state machine，定义插件故障隔离与热更新策略。
- 为长时间运行进程增加可配置背压上限、终止升级策略和资源统计。
- 扩展 Unicode 测试到各脚本的完整 UAX #29 属性；当前属性表已由 UCD 生成，测试语料仍需覆盖更多边界。
- 在交互式 Windows runner 验证 ConPTY、Job Object 和 raw-console 恢复，并纳入持续门禁。

## 后续建议顺序

1. 先锁定跨后端一致面：为 legacy 运行时补齐 Windows 子进程、ConPTY、raw-mode 与 resize 的最小入口，或者明确把 legacy 标记为不支持这些能力。
2. 设计插件 ABI v2：在现有文本 C ABI 之上增加结构化输入输出、能力声明、超时与崩溃隔离、版本协商，并给出第三方扩展示例。
3. 把 `event_loop` 升级为平台 reactor：POSIX `epoll`/`kqueue`，Windows IOCP 或 `WaitForMultipleObjects`，保留现有协作式 API 作为 fallback。
4. 补齐 HTTP/2 客户端与 MCP 传输的生产策略：连接复用、流量控制、自动重连、认证刷新和限流。
5. 把 TUI 组件、编辑器、选择器、语法高亮和差分渲染组合成可测试的终端应用框架，并增加真实终端录制回放测试。

## 验证与构建命令

```powershell
# 同步单个文件
instabox cp .\std\std\provider.ae eva:/data/workspace/ae-server/lang-core/std/std/provider.ae

# 修改运行时源码后强制重建
instabox ssh eva -- 'cd /data/workspace/ae-server/lang-core && touch crates/ae-codegen-c/src/runtime/core.c crates/ae-codegen-c/src/runtime.rs && cargo build --bin ae --message-format short'

# 全量回归
instabox ssh eva -- 'cd /data/workspace/ae-server/lang-core && cargo test --test execution --locked'
instabox ssh eva -- 'cd /data/workspace/ae-server/lang-core && cargo test --workspace --locked'

# pure 门禁
instabox ssh eva -- 'cd /data/workspace/ae-server/lang-core && cargo test --test pure_e2e_corpus_gate --locked && cargo test --test pure_route_coverage --locked && cargo test --test pure_mir_p31 --locked && cargo test --test pure_mir_e2e_p32 --locked && cargo test --test pure_cli_tests --locked && cargo test --test snapshots --locked && cargo test --test pure_examples_gate --locked -- --ignored'

# 静态检查
instabox ssh eva -- 'cd /data/workspace/ae-server/lang-core && cargo clippy --workspace --all-targets --locked -- -D warnings && python3 scripts/arch_lint.py --check && python3 scripts/std_doc_check.py && python3 scripts/std_layering.py'
```

新增 fixture 至少需要在 pure 与 legacy 后端比较输出，并对 pure C 使用：

```powershell
gcc -std=c11 -Wall -Wextra -Werror generated.c -lm -o generated
```

文件系统、终端、协议和 Pi 示例还应运行 ASan/UBSan/LSan；`scripts/verify_generated_c.py` 已支持 `--pure` 与 `--filter`。

## 关键文件索引

### 编译器与运行时

- `crates/ae-compiler/src/frontend/lower_stmt/assign.rs`：字段移动赋值 lowering。
- `crates/ae-compiler/src/frontend/lower_stmt/partial_moves.rs`：partial move 状态。
- `crates/ae-compiler/src/frontend/typed_tree/stmt.rs`：`AssignFromField` typed tree。
- `crates/ae-compiler/src/frontend/movewalk/stmt.rs`：move walk。
- `crates/ae-compiler/src/frontend/mir_pure/stmt.rs`：pure MIR lowering。
- `crates/ae-codegen-c/src/runtime/core.c`：pure C 运行时（TLS、终端、进程、PTY、文件系统、回溯）。
- `crates/ae-compiler/src/runtime.c`：legacy 运行时。

### 标准库

- `std/std/provider.ae`、`std/std/oauth.ae`、`std/std/oauth_store.ae`、`std/std/mcp_http.ae`、`std/std/mcp_server.ae`、`std/std/json_rpc.ae`、`std/std/http_sse.ae`、`std/std/http_stream.ae`。
- `std/std/event_loop.ae`、`std/std/io_cancel.ae`、`std/std/sync/cancel.ae`。
- `std/std/term_event.ae`、`term_input.ae`、`term_editor.ae`、`term_select.ae`、`term_frame.ae`、`term_screen.ae`、`term_table.ae`、`term_ansi.ae`、`term_caps.ae`、`term_size.ae`。
- `std/core/unicode_width.ae`、`std/core/error_chain.ae`、`std/core/error.ae`。
- `std/std/plugin.ae`、`std/std/proc.ae`、`std/std/pty.ae`。
- `std/std/fs_lock.ae`、`fs_atomic.ae`、`fs_link.ae`、`std/std/gitignore.ae`、`log.ae`、`log_file.ae`、`log_fmt.ae`。

### 测试与示例

- `tests/run/`：运行时与标准库 fixture；新增 fixture 需要 `.stdout`。
- `tests/ui/`：编译诊断负例；新增 fixture 需要 `.stderr`。
- `tests/plugin/`：原生插件 ABI 示例。
- `examples/pi_coding_agent.ae`：Pi 级综合示例。
- `scripts/typechecker_parity.py`：自举类型检查器对齐。
- `scripts/generate_unicode_tables.py`：Unicode 18.0.0 UCD 表生成。
- `scripts/arch_lint.py`、`scripts/std_doc_check.py`、`scripts/std_layering.py`、`scripts/verify_generated_c.py`：工程门禁。

## 提交与同步状态

- 本轮提交按主题拆分：Provider 重试/MCP 重连/OAuth 持久化、结构化错误链、结构体字段移动赋值、Unicode UAX #29、自举 cast 诊断、POSIX 回溯符号化、文档更新。
- 提交前 `git diff --check` 通过；工作区不包含 `result_probe.ae`、`result_probe2.ae` 或临时探针文件。
- 服务器 `/tmp/*.leftover` 与调试文件保留，不删除、不提交。
- 推送后使用 `git ls-remote origin refs/heads/main` 与 `gh run list --branch main` 确认默认分支与 CI 状态。
