# ae Agent CLI

一个用 ae 写成的完整编码 Agent 包，组合 `agent_toolbox`、审批引擎、会话恢复、上下文压缩、流式输出与成本记录；可选通过 stdio MCP 服务器扩展工具。不依赖 Python、Node 或任何外部 Agent 框架，`ae build -o agent.exe --release` 后是一个独立可执行文件。

## 本地依赖

本例使用 Edition 2027，依赖仓库内的 `packages/ae-agent`、`ae-http`、`ae-mcp` 和 `ae-tui`。从仓库根目录执行 `ae check examples/agent_cli`。如果复制示例，请保留 `examples/agent_cli`、`packages` 和 `std` 的相对位置。源码或依赖变更后，在示例目录执行 `ae update` 更新 `ae.lock`，然后运行 `ae build -o agent.exe --release`。

## 运行

```sh
cd examples/agent_cli
export AE_STD=<repo>/std
export AE_API_KEY=sk-...
export AE_BASE_URL=https://api.deepseek.com
export AE_MODEL=deepseek-chat
export AE_WORKSPACE=.
export AE_APPROVE=1
ae run -- "read note.txt and summarize it"
```

不设置 `AE_API_KEY` 或 `AE_OAUTH_STORE` 时不能运行模型；先用 dry run 检查工具与配置：

```sh
AE_DRY_RUN=1 ae run
```

输出包含 `AGENT_TOOLS=tools=13 ...` 与 `DRY_RUN_OK`。`ae run -- --help` 在不需要密钥的情况下打印用法与可选工具开关。

## 环境变量

| 变量 | 默认值 | 作用 |
|---|---|---|
| `AE_API_KEY` | 空（必填） | Provider API key；设置 `AE_OAUTH_STORE` 时可省略 |
| `AE_OAUTH_STORE` | 空 | OAuth token JSON 文件；存在时优先用其 access token，并在每次请求前按过期窗口刷新 |
| `AE_OAUTH_TOKEN_ENDPOINT` | 空 | OAuth 刷新端点 |
| `AE_OAUTH_CLIENT_ID` | 空 | OAuth client id |
| `AE_OAUTH_SCOPE` | 空 | 刷新请求的 scope |
| `AE_OAUTH_SKEW_MS` | `60000` | 提前刷新的时间窗口 |
| `AE_OAUTH_TIMEOUT_MS` | `30000` | 刷新请求超时 |
| `AE_BASE_URL` | `https://api.openai.com` | 端点；可带路径前缀，例如 `https://gateway/v1`（与协议默认路径共有的版本段只保留一次：`/v1` + `/v1/chat/completions` 仍是 `/v1/chat/completions`） |
| `AE_MODEL` | `gpt-4.1-mini` | 模型名 |
| `AE_SYSTEM` | 空 | 覆盖默认 system prompt；空值使用内置编码代理提示 |
| `AE_PROVIDER` | `openai-chat` | `openai-chat` / `openai-responses` / `anthropic` / `gemini` |
| `AE_TARGET` | 空 | 覆盖请求路径（网关需要显式 `/v1/chat/completions` 时使用） |
| `AE_WORKSPACE` | `.` | 工具的工作区根目录，相对路径按当前目录解析为绝对路径 |
| `AE_APPROVE` | `0` | `1` 放开 write/edit/patch/bash/undo；`0` 时这些工具返回 `approval required` |
| `AE_INTERACTIVE` | `0` | `1` 时对 `ask` 决策在 stdin 上询问 `approve <tool>? [y/N]`，回答 `y` 后为该工具写入 allow 规则 |
| `AE_APPROVALS` | `.ae-agent/approvals.json` | 审批规则文件；存在时优先于 `AE_APPROVE` |
| `AE_STATE_DIR` | `.ae-agent` | 会话、记忆、计划、技能、检查点与审批的默认目录 |
| `AE_SESSION` | `.ae-agent/session.jsonl` | JSONL 会话文件 |
| `AE_RESUME` | `0` | `1` 时把上次摘要注入新任务，并把会话消息回放到上下文窗口 |
| `AE_SESSION_KEEP` | `200` | 成功结束时把会话 JSONL 压缩到最近若干条 |
| `AE_MAX_TURNS` | `8` | 模型回合上限 |
| `AE_CHAT` | `0` | `1` 时每轮成功后从 stdin 读取下一行任务，空行或 EOF 结束（会话、消息与上下文跨任务保留） |
| `AE_TUI` | `0` | `1` 时用 raw mode 与 `TuiEditor` 读取任务行，支持方向键/退格/粘贴；Ctrl-C/Ctrl-D 或 Esc 取消；提示行上方显示模型状态条 |
| `AE_TUI_SCREEN` | `0` | `1` 时在真实终端进入备用屏幕，在任务回合后和读取 prompt 前用 `TermScreen` 渲染 transcript 与状态条，终端宽度变化时重绘；管道输入退化为现有行编辑或普通输出 |
| `AE_MAX_TOKENS` | `2048` | 单次回复的 `max_tokens` |
| `AE_CONTEXT_TOKENS` | `8000` | 上下文窗口预算 |
| `AE_MAX_MESSAGES` | `60` | 协议消息列表上限；超过时保留首条与最近 `AE_KEEP_MESSAGES` 条 |
| `AE_KEEP_MESSAGES` | `40` | 裁剪后保留的尾部消息数 |
| `AE_TIMEOUT_MS` | `180000` | 单次流式读取超时 |
| `AE_RETRY_MAX` | `3` | 可重试 HTTP 失败的最大请求次数（含首次） |
| `AE_RETRY_BASE_MS` | `500` | 指数退避基数 |
| `AE_RETRY_MAX_DELAY_MS` | `8000` | 退避上限；`Retry-After` 同样受此上限约束 |
| `AE_MAX_OUTPUT_BYTES` | 12288 | 工具输出截断 |
| `AE_BASH_TIMEOUT_MS` | 60000 | bash 工具超时 |
| `AE_SHELL` | 空 | bash 工具使用的 shell 可执行文件；Windows 默认在 PATH 中查找 Git Bash / MSYS / Cygwin 的 `bash.exe`，找不到时退回 `cmd.exe` |
| `AE_CHECKPOINT` | `.ae-agent/checkpoint.jsonl` | write/edit/patch 的检查点；`undo` 工具据此恢复 |
| `AE_TRACE` | 空 | 非空时把 `provider.turn`/`tools.batch` 时序 JSONL 写到该路径 |
| `AE_EVENTS` | 空 | 非空时把 `agent.start`/`tool.call`/`agent.done` 事件 JSONL 写到该路径 |
| `AE_MCP_COMMAND` | 空 | 非空时启动该 stdio 命令，完成 MCP 初始化后把 `tools/list` 工具注册进 registry |
| `AE_MCP_URL` | 空 | 非空时连接 Streamable HTTP MCP 端点，注册其工具 |
| `AE_MCP_AUTH` | 空 | HTTP MCP 的 `Authorization` 头（如 `Bearer ...`） |
| `AE_MCP_TIMEOUT_MS` | `30000` | MCP 握手与工具调用超时 |
| `AE_BIN` | 空 | 非空时注册 `check` 工具，用该 ae 可执行文件运行 `ae check --json` 并返回诊断 |
| `AE_CHECK_TIMEOUT_MS` | `30000` | `check` 工具超时 |
| `AE_OUTLINE` | `0` | `1` 时注册 `outline` 工具，按行列出 fn/struct/enum/trait/impl 声明 |
| `AE_MEMORY` / `AE_PLAN` / `AE_SKILLS` | `.ae-agent/...` | memory / plan / skills 工具的存储位置 |
| `AE_INPUT_PER_1K_MICRO` | `0` | 输入价格，微 USD/1K tokens |
| `AE_OUTPUT_PER_1K_MICRO` | `0` | 输出价格，微 USD/1K tokens |

## 工具

`read`、`write`、`edit`、`patch`、`grep`、`bash`、`list`、`undo`、`memory`、`plan`、`skills`、`todo`、`git`，共 13 个；设置 `AE_BIN` 后额外注册 `check`（第 14 个，运行 `ae check --json` 并返回结构化诊断）；`AE_OUTLINE=1` 再注册 `outline`（第 15 个，列出源码声明）。全部经过 `tool_policy` 的工作区边界与破坏性命令筛查；写类工具在未批准时返回错误，模型可据此调整。工具输出进入模型上下文前会遮蔽 `sk-`/`Bearer` 等凭据前缀，以及 `NAME=value` 中名字含 `KEY`/`TOKEN`/`SECRET`/`PASSWORD` 的环境变量值。`bash` 工具在 POSIX 平台走 `/bin/sh -c`，在 Windows 上优先用 PATH 里的 POSIX bash（命令写入临时脚本后执行），因此 `$VAR`、`&&`、管道等写法在两端都成立。

## 数据流

1. 环境变量构造 `AgentToolboxConfig` 与 registry；`AE_BIN`、`AE_OUTLINE`、`AE_MCP_COMMAND`、`AE_MCP_URL` 依次追加可选工具。
2. 审批引擎、`AgentSession`、`AgentMessageList` 与 `ContextWindow` 初始化；`AE_RESUME` 恢复摘要和上下文。
3. `agent_request_from_list` 生成协议请求，`provider_http_open_at` 打开流；失败按 `provider_http_retry_delay_ms` 重开。
4. 事件先经 `agent_events_text` 实时写出，再折叠进 `AgentAccumulator`。
5. 最终工具调用由 `agent_executor_run_session_approval` 执行，结果追加到会话、上下文和协议消息；消息超限时由 `agent_messages_trim` 裁剪。
6. 结束时 `agent_session_compact`、`trace_save`、`event_bus_save` 与成本汇总统一落盘/输出。

## 行为

- **流式输出**：文本增量通过 `write_stdout` 直接写出，不额外插入换行。
- **多协议**：同一套消息列表通过 `agent_request_from_list` 构造 OpenAI Chat/Responses、Anthropic 与 Gemini 请求。
- **MCP 扩展**：设置 `AE_MCP_COMMAND`（stdio）或 `AE_MCP_URL`（Streamable HTTP）后，启动时完成 `initialize` 与 `tools/list`，把远程工具注册为 `AgentTool` 并自动加入 allow 规则。
- **OAuth**：`AE_OAUTH_STORE` 指向 `oauth_store_save` 写出的 token 文件时，CLI 用 `agent_auth_load` 载入；有效 token 直接以 Bearer 发送，进入 `AE_OAUTH_SKEW_MS` 窗口时通过 `AE_OAUTH_TOKEN_ENDPOINT` 刷新并原子写回，每次模型请求前复查一次；模型端点返回 401 时强制刷新并重开一次请求。
- **审批门控**：`agent_executor_run_session_approval` 在 schema 校验前执行 `deny`/`allow`/`ask` 规则；`AE_INTERACTIVE=1` 时 `ask` 在 stdin 上询问并即时写入 allow 规则。
- **会话**：每次运行追加 JSONL；`AE_RESUME=1` 注入上次摘要并把消息回放到上下文窗口，成功结束时按 `AE_SESSION_KEEP` 压缩。
- **多任务**：`AE_CHAT=1` 时输出 `> ` 提示并从 stdin 逐行读取下一个任务，会话、协议消息与上下文窗口持续累积；支持 `/clear`、`/status`、`/history`、`/compact`、`/model <name>`、`/approve <tool>` 与 `/exit`，其中 `/compact` 同时压缩会话 JSONL 与上下文窗口；`AE_TUI=1` 把任务输入换成 raw-mode 行编辑，并在提示行上方显示模型状态条。任务文件可以这样喂入：`AE_CHAT=1 ae run -- "first task" < tasks.txt`，省略首个任务参数时第一行 stdin 就是首个任务。
- **全屏 transcript**：`AE_TUI_SCREEN=1` 在输出为真实终端时进入备用屏幕并隐藏光标，把用户任务、模型最终文本与每次工具调用的摘要写入 `TuiTranscript`；每轮任务结束以及读取 prompt 前，用 `TermScreen` 按终端 rows/cols 裁剪重绘正文与模型状态条，流式文本仍在回合中直接输出。退出时恢复光标与主屏幕；管道输出不写任何备用屏幕转义序列。
- **上下文**：`context_window_*` 跟踪预算，每次写入 user/assistant/tool 消息后调用 `context_window_compact`，按 `AE_CONTEXT_TOKENS` 丢弃最旧的非固定消息；协议消息超过 `AE_MAX_MESSAGES` 时由 `agent_messages_trim` 保留首条和最近若干条，并避开工具回合的中间位置。
- **成本**：输出 `AGENT_DONE turns=... tools=... tokens=... cost=...`。
- **退出码**：`0` 完成，`1` 运行失败，`2` 参数错误。

## 已知边界

- `AE_TUI_SCREEN` 只在输出为真实终端时启用；管道输入验证退化路径，`scripts/agent_tui_pty_check.py` 在 Linux/macOS 的伪终端下验证备用屏幕进入/退出、状态条与正常退出。备用屏幕内的进程被强杀时无法恢复主屏幕，正常退出、Ctrl-C 与运行失败路径会先恢复终端。
- 重试覆盖 HTTP 失败重开与 `Retry-After` 退避；语义层重试未接入 CLI，OAuth 刷新在每次模型请求前按过期窗口执行，后台定时刷新未接入。
- `AE_APPROVALS` 只支持 `approval_to_json` 的文件格式；非交互模式下 `ask` 按拒绝处理。
