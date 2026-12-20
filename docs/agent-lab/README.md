# Agent 开发实验课

这套材料的目标：把一个只会写 ae 基础语法的开发者，带到能独立设计、实现、调试和交付一个 Agent 的水平。课程按"能运行、能修改、能扩展"三层组织，每一章都有一份可执行代码和明确的验收输出。

## 适用对象与前置条件

- 已读完 [Tutorial](../tutorial.md)，能写函数、结构体、枚举、`match`、`Vec[T]`、`Map`、模块导入。
- 能编译本仓库的 `ae` 可执行文件。
- 需要用真实模型时，需要一个提供 OpenAI 兼容流式接口的 API key（DeepSeek、Moonshot、Qwen、SiliconFlow、OpenAI 或本地 vLLM/Ollama 均可）。

## 构建与运行

Linux / macOS：

```sh
cargo build --release --locked
export AE=target/release/ae
```

Windows（MinGW 工具链）：

仓库路径包含非 ASCII 字符时，MinGW `ld` 找不到目标文件，需要把目标目录指向纯 ASCII 路径，并使用 GNU 工具链：

```powershell
$env:CARGO_TARGET_DIR = "D:/_cache/ae-target"
cargo +1.100.1-x86_64-pc-windows-gnu build --bin ae --locked
$env:AE = "D:/_cache/ae-target/debug/ae.exe"
```

`ae run` 需要一个 C11 GCC；`AE_CC` 可以指定其他编译器。构建成功后先验证：

```sh
$AE run examples/hello.ae      # 42
```

仓库提供了 PowerShell 包装脚本 `scripts/ae-local.ps1`，它固定 ASCII 构建目录并把 `AE_STD` 指向仓库的 `std/`：

```powershell
powershell -File scripts/ae-local.ps1 run examples/hello.ae
```

一键运行全部 Lab 与模板检查：

```powershell
python scripts/agent_lab_check.py --ae "$env:LOCALAPPDATA\ae-target\debug\ae.exe"
```

在仓库之外新建的包（`ae new my-agent`）需要 `AE_STD` 指向本仓库的 `std/` 目录，否则 `use "std/..."` 找不到标准库：

```powershell
$env:AE_STD = "D:/用户/trevv/桌面/ae/ae/std"
ae run
```

## 九个 Lab

| Lab | 主题 | 产出 | 验收标记 |
|---|---|---|---|
| [01_tool_registry.ae](../../examples/agent_lab/01_tool_registry.ae) | 工具契约 | 一个带 JSON Schema、参数校验和错误约定的工具 | `LAB01_OK` |
| [02_provider_stream.ae](../../examples/agent_lab/02_provider_stream.ae) | Provider 流 | 把 OpenAI 与 Anthropic 的 SSE 归一化成同一组事件 | `LAB02_OK` |
| [03_agent_loop.ae](../../examples/agent_lab/03_agent_loop.ae) | 多轮工具循环 | 本地 mock 模型驱动一次真实的工具调用与回填 | `LAB03_OK` |
| [04_connect_provider.ae](../../examples/agent_lab/04_connect_provider.ae) | 真实 Provider | 通过 HTTPS 调用任意 OpenAI 兼容端点 | `LAB04_OK` / `LAB04_SKIP` |
| [05_coding_agent.ae](../../examples/agent_lab/05_coding_agent.ae) | 编码 Agent | 带审批、会话、成本、上下文压缩的完整 Agent | `AGENT_DONE turn=… tools=…` |
| [06_mcp_tools.ae](../../examples/agent_lab/06_mcp_tools.ae) | MCP 工具 | 握手、发现、调用，并把远程工具包装成 `AgentTool` | `LAB06_OK` |
| [07_retry.ae](../../examples/agent_lab/07_retry.ae) | 限流与重连 | 429 分类、`Retry-After` 延迟、请求重开 | `LAB07_OK` |
| [08_subagents.ae](../../examples/agent_lab/08_subagents.ae) | 子代理调度 | 有界并发、任务 claim/complete、结果聚合 | `LAB08_OK` |
| [09_toolbox.ae](../../examples/agent_lab/09_toolbox.ae) | 生产工具箱 | 标准工具、记忆、检查点与技能目录组合 | `LAB09_OK` |

建议顺序 01 → 02 → 03 → 04 → 05 → 06 → 07 → 08 → 09。01–03 约 2 小时，04–05 约 2 小时，06–08 约 2 小时，09 约 1 小时。每个 Lab 先原样运行，再按 `exercises.md` 修改一处、重跑、观察输出变化。

运行：

```sh
$AE run examples/agent_lab/01_tool_registry.ae
$AE run examples/agent_lab/02_provider_stream.ae
$AE run examples/agent_lab/03_agent_loop.ae
$AE run examples/agent_lab/04_connect_provider.ae
$AE run examples/agent_lab/05_coding_agent.ae -- "read note.txt and summarize"
$AE run examples/agent_lab/06_mcp_tools.ae
$AE run examples/agent_lab/07_retry.ae
$AE run examples/agent_lab/08_subagents.ae
$AE run examples/agent_lab/09_toolbox.ae
```

Lab 04 与 05 在没有 `AE_API_KEY` 时打印 `LAB04_SKIP` / `LAB05_SKIP` 并退出 0，离线环境也能完成语法与结构学习。

## 第一章：工具契约

Agent 的能力边界由工具定义。一个工具需要回答四个问题：

1. 名字是什么（模型按名字调用）。
2. 做什么（模型据此选择工具）。
3. 参数结构是什么（JSON Schema，模型据此生成参数）。
4. 失败如何表达（统一 `error:` 前缀，上层据此判定 ok）。

`AgentTool` 把这些问题固定成四个方法：

```ae
pub trait AgentTool {
    fn agent_tool_name(&self) -> string;
    fn agent_tool_description(&self) -> string;
    fn agent_tool_schema(&self) -> string;
    fn agent_tool_call(&self, arg: string) -> string;
}
```

`agent_tool_schema` 返回的是**参数对象本身**，例如
`{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}`。
registry 负责把它包装成 OpenAI `tools[]` 或 MCP `tools/list` 的外层结构。返回完整包装会让
`agent_registry_call_checked` 的校验器看到错误的层级，参数校验会静默失效。

`agent_registry_add` 拒绝空名字与重名，`agent_registry_call` 把返回值前缀 `error:` 解释为失败，`agent_registry_call_checked` 先按 schema 检查 `required` 与顶层类型，再调用工具。模型可能给出缺字段、类型错误或完全无关的 JSON，校验层把这些情况变成一条可读的错误结果，回填给模型继续修正。

Lab 01 的关键代码路径：

- `NoteTool` 实现 `AgentTool`，用 `json_parse` 读参数，用 `safe_path` 限制文件留在沙箱内。
- `agent_registry_openai_json` 与 `agent_registry_mcp_json` 从同一个 schema 渲染两种协议。
- `MISSING=error: missing required argument: name` 是校验层的输出。

## 第二章：Provider 流

四个协议的线上格式不同，事件语义相同：

| 归一化事件 | OpenAI Chat | Anthropic Messages | Gemini |
|---|---|---|---|
| `text_delta` | `choices[0].delta.content` | `content_block_delta.text_delta.text` | `candidates[0].content.parts[].text` |
| `tool_end` | `choices[0].delta.tool_calls[]` 完成时 | `content_block_stop` | `functionCall` |
| `usage` | `usage.prompt_tokens/completion_tokens` | `message_start` / `message_delta` | `usageMetadata` |
| `done` | `[DONE]` 或 `finish_reason` | `message_stop` | 流结束 |

`provider_stream_feed` 接受任意切分的字节块，内部维护跨块的 SSE 边界；`provider_stream_finish` 处理 EOF 与缺失的结束标记。上层只依赖 `provider_event_kind_name` 与对应的读取函数。

Lab 02 用 5 到 7 字节的切片喂入两段完整 SSE，验证跨块解析。实际网络里一个事件可能被拆成十几个 TCP 段，这一步不能假设"一次读取等于一条事件"。

请求侧由 `provider_openai_chat_request`、`provider_anthropic_request`、`provider_gemini_request`、`provider_openai_responses_request` 生成。Gemini 的 model 在 URL 路径里，不在请求体里，所以 Lab 02 对 Gemini 只检查 `contents` 字段。

## 第三章：多轮工具循环

一个 Agent 回合的状态机：

1. 用当前消息列表构造请求（system + 历史 + 工具 schema）。
2. 流式读取，把事件折叠进 `AgentAccumulator`。
3. 没有工具调用：把 assistant 文本写入消息列表，回合结束。
4. 有工具调用：依次执行，把 assistant tool-call 消息与 tool 结果消息追加到列表，回到第 1 步。

`agent_executor_followup_openai` 完成第 4 步的消息拼装与工具执行。它要求调用顺序与 `AgentToolCall.id` 一致，OpenAI 的 `tool_call_id` 必须能对上，否则下一轮请求会被服务端拒绝。Anthropic、Gemini 与 OpenAI Responses 分别用 `agent_executor_followup_anthropic`、`agent_executor_followup_gemini`、`agent_executor_followup_responses`，`agent_executor_followup` 按 `ProviderProtocol` 统一分派。

Lab 03 的 mock 服务端会在第二回合检查请求里是否出现 `"role":"tool"` 与工具输出正文，这两个检查证明回填链路真的走通了。常见错误是只把工具结果写进会话文件，没有写进发给模型的消息列表，模型下一轮看不到结果。

会话与消息列表是两套状态：

- `AgentMessageList` 是发给模型的协议消息，必须严格符合 provider 的格式。
- `AgentSession` 是落盘的审计与恢复记录，允许更宽松的字段。

两者都要更新，但用途不同。

## 第四章：真实 Provider

Lab 04 从环境变量读取端点：

```
AE_API_KEY     必填
AE_BASE_URL    默认 https://api.openai.com
AE_MODEL       默认 gpt-4.1-mini
AE_PROVIDER    openai-chat | openai-responses | anthropic | gemini
AE_TARGET      覆盖默认请求路径，适用于网关自带版本前缀的端点
AE_PROMPT      默认一个固定问题
AE_SYSTEM      系统提示词
```

URL 由 `std/std/url.ae` 拆成 scheme、host、port、path，路径前缀与
`provider_request_target` 拼接。国内常用的 OpenAI 兼容端点：

| 服务 | AE_BASE_URL | AE_MODEL 示例 |
|---|---|---|
| DeepSeek | `https://api.deepseek.com` | `deepseek-chat` |
| Moonshot | `https://api.moonshot.cn` | `moonshot-v1-8k` |
| 智谱 | `https://open.bigmodel.cn` + `AE_TARGET=/api/paas/v4/chat/completions` | `glm-4-plus` |
| 阿里云百炼 | `https://dashscope.aliyuncs.com/compatible-mode` | `qwen-plus` |
| 硅基流动 | `https://api.siliconflow.cn` | `deepseek-ai/DeepSeek-V3` |
| 本地 Ollama | `http://127.0.0.1:11434` | `qwen2.5:7b` |

本地验证记录：DeepSeek、SiliconFlow、Moonshot 在无效密钥下返回 401，智谱在 `AE_TARGET=/api/paas/v4/chat/completions` 下返回 401，Anthropic 返回 403。这说明 TLS、请求路径与鉴权头已到达服务端；真实推理需要有效密钥。

TLS 路径在 Windows 上使用 SChannel，在 Linux 上使用 OpenSSL；两条路径都做了证书链与主机名校验。`provider_http_open_at` 接受显式请求路径，`provider_http_open_payload` 用协议默认路径。当前 `tls_dial` 只建立直连，代理支持属于后续工作。

## 第五章：编码 Agent

Lab 05 把前面四章拼成一个可用的非交互 Agent：

- 工具：`read`、`write`、`edit`、`grep`、`bash`。
- 审批：`approval_new` + `approval_add_rule`，默认只允许只读工具；`AE_APPROVE=1` 打开写与命令执行。
- 会话：JSONL 落盘，`AE_RESUME=1` 把上一轮摘要注入新任务。
- 上下文：`context_window_new`、`context_window_push`、`context_window_compact`。
- 成本：`cost_ledger_new`、`cost_record_usage`、`cost_format_usd`。
- 预算：`AE_MAX_TURNS` 限制模型回合，`agent_loop` 的错误熔断另见 `agent_state_new`。

运行示例：

```sh
export AE_API_KEY=sk-...
export AE_BASE_URL=https://api.deepseek.com
export AE_MODEL=deepseek-chat
export AE_WORKSPACE=/path/to/workspace
export AE_APPROVE=1
$AE run examples/agent_lab/05_coding_agent.ae -- "read src/main.ae and list the functions"
```

验收输出包含：

```
AGENT_TOOLS=tools=5 read write edit grep bash
TOOL read -> ...
MODEL: ...
TOKENS=... COST=$...
AGENT_DONE turns=... tools=...
```

## 第六章：MCP 工具

MCP 把远程工具暴露成 JSON-RPC 方法。一次会话的顺序固定：

1. `initialize`：交换协议版本与能力，服务端返回 `Mcp-Session-Id`。
2. `notifications/initialized`：客户端确认。
3. `tools/list`：拿到工具名、描述与 `inputSchema`。
4. `tools/call`：传 `name` 与 `arguments`，读 `content[].text` 与 `isError`。

`mcp_agent_client.ae` 把这四步收成 `mcp_agent_initialize`、`mcp_agent_refresh_tools`、`mcp_agent_call`。`mcp_agent_openai_tools` 直接产出模型可用的 `tools[]` 数组。

把 MCP 工具接进 `AgentToolRegistry` 需要一个适配器。`AgentTool::agent_tool_call` 的接收者是 `&self`，适配器不能持有需要 `&mut` 的会话状态。Lab 06 的写法是每次调用开一个短会话：初始化、调用、结束。长连接会话应放在调用方的循环里，由调用方负责重连与 `Last-Event-ID` 续传。

MCP 的 `inputSchema` 就是 `AgentTool::agent_tool_schema` 需要的参数对象，两者可以原样对接。

需要直接进 registry 时，`std/std/mcp_tool_adapter.ae` 提供 `mcp_http_tools_register` 与 `mcp_stdio_tools_register`：它把发现到的 `McpTool` 批量包装成 `AgentTool`，每次调用完成独立握手并调用目标工具，`isError` 结果转换为 `error:` 前缀。需要跨调用保持 `Mcp-Session-Id` 或 `Last-Event-ID` 时仍使用上文的持久会话写法。

本地 stdio MCP 服务用 `std/std/mcp_stdio_agent.ae`：传输层是 `mcp.ae` 的 `McpClient`，`mcp_stdio_agent_initialize`、`mcp_stdio_agent_refresh_tools`、`mcp_stdio_agent_call` 与 HTTP 版本的 `mcp_agent_*` 对应。stdin/stdout 长连接不会自行退出，结束时调用 `mcp_stdio_agent_close`（或 `mcp_terminate`）立即终止进程组；`mcp_close` 会等待服务端自行退出，只适用于读完一行就结束的短进程。`tests/run/mcp_stdio_agent.ae` 用脚本化 mock 服务覆盖握手、发现、普通/错误工具结果、未知工具与超时。

## 第七章：限流与重连

429 的处理分三步：

1. `provider_http_failure_kind` 返回 `RateLimit`，`provider_http_retryable` 为 true。
2. `provider_http_retry_delay_ms` 优先读取响应头 `Retry-After`，没有时按指数退避计算，并受最大延迟约束。
3. `provider_http_reopen` 用同一个请求体重开，`request.attempt` 递增；返回的 `ProviderHttpStep` 携带新会话与首批事件。

等待本身由调用方负责；工具可以在这段时间里执行其他任务或响应取消 token。重开次数用 `ProviderRetryPolicy` 限制，超过上限后把失败原因写进最终答复。

## 第八章：子代理调度

子代理分两层：

- `subagent_pool` 是**调度状态**：`pending → running → done/cancelled`，`max_parallel` 限制同时运行数，`claim`/`complete` 负责状态迁移，`results_json` 聚合结果。
- `pool` 是**执行层**：`pool_new(workers)` + `pool_spawn` + `pool_join`，工作线程数固定，任务按队列抢占。

两层分开的好处是：调度状态可以在崩溃后恢复，执行层可以替换为远程 worker。Lab 08 用 4 个搜索任务、2 个 worker 演示这个组合。

`pool_spawn` 的闭包不能捕获外部字符串（编译期报 `borrow captures are not allowed`）。把路径、命令等字符串在闭包内部由字面量与捕获的 `i64` 拼出来，或写入文件后让闭包读文件。

## 源码阅读路线

按依赖顺序读，不要从最大的文件开始：

| 顺序 | 文件 | 行数 | 关注点 |
|---|---|---|---|
| 1 | `std/std/agent_loop.ae` | 89 | 回合状态、错误熔断、取消 |
| 2 | `std/std/agent_context.ae` | 122 | token 估算与窗口压缩 |
| 3 | `std/std/agent_tool_registry.ae` | 211 | 工具契约、schema 包装、校验 |
| 4 | `std/std/agent_executor.ae` | 154 | 工具执行与会话写入 |
| 5 | `std/std/agent_session.ae` | 385 | JSONL 会话、恢复、压缩 |
| 6 | `std/std/agent_runtime.ae` | 621 | 消息拼装、流累加器 |
| 7 | `std/std/provider.ae` | 2248 | 先读 `provider_stream_feed`、`provider_http_open_at`、`provider_http_next`、`provider_retry_decision` 四处 |
| 8 | `std/net/http_stream.ae` | 755 | 传输层分帧与 SSE 字节流 |

`provider.ae` 的后半部分是重试与 OAuth 恢复，读到这里之前先跳过。

日常查接口用 [cheatsheet.md](cheatsheet.md)，也可以用 `ae doc std/std/agent_tool_registry.ae` 从源码注释生成 Markdown。语言层的常见坑见 [language-notes.md](language-notes.md)。需要更多可运行示例时查 [fixtures.md](fixtures.md)，它按主题索引了 `tests/run/` 下的 Agent 夹具。

## 项目模板

`examples/agent_template/` 是一个可复制的最小 Agent 包：`ae.toml`、`src/main.ae`、`src/tools.ae` 三个文件，覆盖端点配置、流式请求、工具注册与多轮回填。复制到仓库外后设置 `AE_STD` 即可运行。新增工具的步骤写在模板的 `README.md` 里。

`examples/agent_cli/` 是完整版起点：13 个标准/记忆/计划/技能/TODO/git 工具、审批门控（含 stdin 交互询问）、检查点与 `undo`、会话恢复与上下文回放、消息裁剪、重试、stdio/HTTP MCP 工具发现、`AE_BIN` 的 `check` 工具、`AE_OUTLINE` 的 `outline` 工具、`AE_CHAT` 多任务模式（`/clear`、`/status`、`/history`、`/compact`、`/model <name>`、`/approve`、`/exit`）与 `AE_TUI` raw-mode 行编辑（提示行上方显示模型状态条）、trace/event JSONL 与成本统计。它在 `scripts/agent_lab_check.py` 中被逐项验证，并证明可以用 `ae build -o <name> --release` 构建成独立可执行文件。

运行完整 CLI：

```sh
cd examples/agent_cli
AE_STD=<repo>/std AE_DRY_RUN=1 ae run                 # 检查 13 个工具与配置
AE_STD=<repo>/std AE_API_KEY=... AE_BASE_URL=https://api.deepseek.com \
AE_MODEL=deepseek-chat AE_WORKSPACE=. AE_APPROVE=1 \
ae run -- "read note.txt and summarize it"
```

全部环境变量（端点、审批、会话、检查点、MCP、trace/events、成本）列在 `examples/agent_cli/README.md` 的表格里。

## 平台差异

| 能力 | Windows | Linux |
|---|---|---|
| TLS | SChannel（`secur32.dll`） | OpenSSL（`libssl.so.3`） |
| `bash` 工具 | `cmd.exe` 语义 | `/bin/sh` 语义 |
| 终端 | Console API / ConPTY | termios / PTY |
| 进程信号 | 无 POSIX 信号 | `SIGTERM` 等可用 |

工具代码不要假设 POSIX 命令存在；跨平台任务用可执行文件或先探测平台。路径分隔符在 ae 的 `child` 与 `path_utils` 里处理，手写字符串拼接时两种分隔符都要考虑。

## 已知限制

- `tls_dial` 只建立直连，不支持 HTTP CONNECT 代理；需要代理的网络环境要先用其他方式转发。
- HTTP/1.1 是唯一的 HTTP 版本；HTTP/2 与 HTTP/3 未实现。
- 没有异步运行时；Provider 与工具调用都是阻塞式，取消通过 token 协作完成。
- MCP 适配器每次调用建立一个短会话；长连接会话由调用方维护。
- 交互式 TUI 需要真实终端；`scripts/agent_tui_pty_check.py` 用伪终端覆盖 `AE_TUI_SCREEN` 的备用屏幕路径，Lab 05 是非交互入口，界面示例见 `examples/pi_coding_agent.ae`。
- Windows 的证书校验依赖系统信任存储；企业自签 CA 需要预先安装。

## 项目结构

一个可维护的 Agent 包通常拆成五个模块：

| 文件 | 职责 | 依赖 |
|---|---|---|
| `src/main.ae` | 配置读取、循环、模型回合、最终输出 | 全部 |
| `src/provider.ae` | 端点解析、请求体构造、流读取 | `std/std/provider.ae` |
| `src/tools.ae` | `AgentTool` 实现与注册 | `std/std/agent_tool_registry.ae` |
| `src/session.ae` | 会话打开、追加、恢复、摘要 | `std/std/agent_session.ae` |
| `src/policy.ae` | 审批规则、工作区边界、脱敏 | `std/std/agent_approval.ae`、`tool_policy.ae` |

依赖方向保持单向：`main` 依赖其余四个，其余模块互不依赖。工具层不读环境变量，配置由 `main` 注入，测试时可以直接用假配置构造工具。

## 环境变量

| 变量 | 默认 | 作用 |
|---|---|---|
| `AE_API_KEY` | 空 | Provider 凭据；为空时 Lab 04/05 走跳过路径 |
| `AE_BASE_URL` | `https://api.openai.com` | 端点根地址，可带路径前缀 |
| `AE_MODEL` | `gpt-4.1-mini` | 模型名 |
| `AE_PROVIDER` | `openai-chat` | `openai-chat`、`openai-responses`、`anthropic`、`gemini` |
| `AE_TARGET` | 空 | 覆盖默认请求路径 |
| `AE_SYSTEM` | Lab 04 内置 | 系统提示词 |
| `AE_PROMPT` | Lab 04 内置 | 无命令行参数时的提示词 |
| `AE_WORKSPACE` | 当前目录 | Lab 05 的工具沙箱根 |
| `AE_APPROVE` | `0` | `1` 允许写文件与执行命令 |
| `AE_MAX_TURNS` | `8` | 模型回合上限 |
| `AE_SESSION` | `.ae-agent/session.jsonl` | 会话文件 |
| `AE_RESUME` | `0` | `1` 把上次摘要注入新任务 |

## 能力地图

| Agent 概念 | ae 模块 | 关键函数 | Lab |
|---|---|---|---|
| 工具契约与注册 | `std/std/agent_tool_registry.ae` | `agent_registry_*`、`AgentTool` | 01 / 03 / 05 |
| 参数校验 | `std/std/tool_args.ae` | `tool_args_validate` | 01 |
| Schema 渲染 | `std/std/tool_schema.ae` | `tool_spec_*` | 01 |
| Provider 请求 | `std/std/provider.ae` | `provider_*_request`、`provider_http_*` | 02 / 04 |
| 流事件归一化 | `std/std/provider.ae` | `provider_stream_*` | 02 |
| 多轮消息 | `std/std/agent_runtime.ae` | `agent_messages_*`、`agent_accumulator_*` | 03 |
| 工具执行 | `std/std/agent_executor.ae` | `agent_executor_followup` | 03 |
| 会话 | `std/std/agent_session.ae` | `agent_session_*` | 03 / 05 |
| 上下文窗口 | `std/std/agent_context.ae` | `context_window_*` | 05 |
| 上下文包 | `std/std/agent_context_pack.ae` | `context_pack_build` | 进阶 |
| 标准工具 | `std/std/agent_standard_tools.ae` | `coding_tool_registry` | 05 / 09 |
| 记忆 | `std/std/agent_memory.ae`、`agent_memory_tool.ae` | `memory_*`、`memory_tool_new` | 09 |
| 计划 | `std/std/agent_plan.ae`、`agent_plan_tool.ae` | `plan_*`、`plan_tool_new` | 进阶 |
| 技能 | `std/std/agent_skill_registry.ae`、`agent_skill_tool.ae` | `skill_registry_*`、`skill_tool_new` | 09 |
| 回滚 | `std/std/agent_checkpoint.ae` | `checkpoint_*` | 09 |
| TODO 扫描 | `std/std/agent_todo_tool.ae` | `todo_tool_new` | 进阶 |
| 审批 | `std/std/agent_approval.ae` | `approval_*` | 05 |
| 成本 | `std/std/agent_cost.ae` | `cost_*` | 05 |
| 重试 | `std/std/agent_retry.ae`、`provider_retry_*` | | 进阶 |
| 子代理 | `std/std/agent_subagent_pool.ae` | `agent_subagent_pool_*` | 进阶 |
| MCP | `std/std/mcp_agent_client.ae` | `mcp_agent_*` | 进阶 |
| TUI | `std/std/term_event.ae`、`term_editor.ae`、`term_screen.ae`、`agent_tui_prompt.ae`、`agent_tui_status.ae`、`agent_tui_transcript.ae` | `tui_prompt_*`、`status_bar_render`、`tui_transcript_*` | 进阶 |
| 插件 | `std/std/plugin.ae` | `Plugin` | 进阶 |

## 从 Lab 到产品

- 交互界面：用 `term_event.ae` 的 `KeyStream` 读键，用 `agent_tui_prompt.ae` + `term_editor.ae` 维护输入，用 `agent_tui_status.ae` 渲染状态条，用 `agent_tui_transcript.ae` 保留有界滚动窗口，用 `term_screen.ae` 差分渲染。`examples/pi_coding_agent.ae` 演示了这些模块的组合方式。
- MCP：`mcp_agent_client.ae` 提供 `initialize`、`tools/list`、`tools/call` 的会话状态，工具描述可以直接并入 `agent_registry_openai_json` 的输出。
- 子代理：`agent_subagent_pool.ae` 提供有界并发、claim/complete/cancel 与 JSON 结果聚合，适合把检索、测试、审查拆成并行任务。
- 评估：`agent_eval.ae` 提供最小基准框架；`agent_trace.ae` 输出 JSONL 时序，`agent_events.ae` 输出生命周期事件。
- 发布：`ae build -o <name> --release` 生成单文件可执行程序；插件与动态库的边界见 `std/std/plugin.ae` 与 `docs/handoff/2026-12-18-pi-parity-final.md`。
- 回滚：`agent_checkpoint.ae` 在写入前 `checkpoint_capture`，结束时 `checkpoint_restore` 恢复原内容并删除新建文件，`checkpoint_discard` 提交结果。
- 标准工具：`agent_standard_tools.ae` 用 `coding_tool_config_new` + `coding_tool_registry` 直接得到带工作区边界、审批、输出上限、工作区根目录与命令超时的 `read`/`write`/`edit`/`patch`/`grep`/`bash`/`list`/`undo` 注册表；`patch` 按 `patch_apply_unified` 的精确上下文校验应用 unified diff；`coding_tool_config_set_checkpoint` 让 write/edit/patch 在首次修改前捕获原状态，`undo` 工具可查询、恢复或丢弃本次写入。
- 模型可调用工具：`agent_memory_tool.ae`、`agent_plan_tool.ae`、`agent_skill_tool.ae`、`agent_todo_tool.ae` 把记忆、计划、技能与 TODO 扫描直接接入 registry。

## 验证记录

- Linux `eva`（2026-12-20）：`cargo test --test execution` 427/427 通过；`cargo test --test snapshots` 6/6；`cargo test --test pure_e2e_corpus_gate` 573 项；`scripts/interp_parity.py` 664 agreed、0 diverged；`scripts/agent_lab_check.py` 全部通过（含 OpenAI/Responses/Anthropic/Gemini、stdio/HTTP MCP、交互审批、chat 命令含 `/model` 与 `/history`、自定义 system prompt、TUI 输入、OAuth 加载/刷新/401 恢复与独立二进制）；`https_get` 对 example.com、Microsoft、百度、httpbin（gzip）与 `api.github.com` 返回 200/301/403 等预期状态。
- Linux `eva`：同一提交上 `execution` 427/427、`snapshots` 6/6、pure 语料 573 项、interp parity 664 agreed/0 diverged、Agent Lab 全通过，Clippy 与静态门禁通过。
- CI：Ubuntu 与 Windows 在包含全部 Lab 与 SChannel 修复的提交上通过 `Test` 工作流（Agent lab 步骤在两端均为 success）。
- `ae doc`、`docs_lint`、`arch_lint`、`std_layering`、`std_doc_check`、`api_diff` 均通过。

## 完成标准

能独立完成以下事项即可认为达到课程目标：

1. 为一个新工具写出 schema、实现、注册与参数校验，并让模型在两轮内正确调用它。
2. 接入一个未在示例中出现过的 OpenAI 兼容端点，不需要修改 `provider.ae`。
3. 用 `AgentSession` 恢复一次中断的会话，并解释消息列表与会话记录的区别。
4. 在预算耗尽、HTTP 429、工具连续失败三种情况下各给出一个可观测的终止路径。
5. 用 `term_event` + `term_screen` 做一个最小交互界面，能显示流式文本与工具状态。

练习题见 [exercises.md](exercises.md)，测试方法见 [testing.md](testing.md)，结业项目见 [capstone.md](capstone.md)，设计与上线检查见 [design-guide.md](design-guide.md)，故障排查见 [troubleshooting.md](troubleshooting.md)。
