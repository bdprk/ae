# 可执行参考：tests/run 里的 Agent 相关夹具

`tests/run/` 下的每个 `.ae` 文件都是可独立运行的程序，覆盖对应模块的最小用法。运行方式：

```sh
ae run tests/run/<name>.ae
```

输出与同目录的 `.stdout` 文件一致。

## 工具与会话

| 夹具 | 主题 |
|---|---|
| `agent_tool_registry.ae` | 注册、重名拒绝、OpenAI/MCP schema 渲染、派发 |
| `tool_args.ae` | 参数校验：required、类型、非法 JSON |
| `tool_args_nested.ae` | 嵌套对象、数组元素与 enum 校验 |
| `tool_schema.ae` | `ToolSpec` 到 MCP/OpenAI/裸 schema 的三种渲染 |
| `tool_schema_utf8.ae` | schema 名称/描述的控制字符与 Unicode 转义 |
| `tool_policy.ae` | 命令与写入路径的安全判定 |
| `tool_policy_shell.ae` | Windows 破坏性命令、reset/clean/管道脚本确认 |
| `tool_policy_workspace.ae` | 工作区边界：前缀、`..` 段、相对路径与符号链接逃逸 |
| `agent_approval.ae` | allow/deny/ask 规则与优先级 |
| `agent_approval_store.ae` | 审批规则 JSON 持久化与恢复 |
| `agent_executor.ae` | 批量执行工具并写入会话 |
| `agent_executor_checked.ae` | schema 校验后的批量执行与会话写入 |
| `agent_executor_approval.ae` | 审批门控派发、会话记录与 follow-up 回填 |
| `agent_executor_protocols.ae` | 四协议工具回合回填与统一分派 |
| `agent_session.ae` | 会话打开、追加、恢复、摘要 |
| `agent_session_context.ae` | 会话回放到上下文窗口 |
| `agent_context.ae` | token 预算、pinned 消息、压缩 |

## Provider 与流

| 夹具 | 主题 |
|---|---|
| `provider_openai_chat.ae` | OpenAI Chat 请求体与 SSE 事件 |
| `provider_openai_responses.ae` | OpenAI Responses 请求体与事件 |
| `provider_anthropic.ae` | Anthropic Messages 请求体与事件 |
| `provider_gemini.ae` | Gemini `generateContent` 请求体与事件 |
| `provider_http.ae` | 真实 HTTP 流：状态、事件、token 统计 |
| `provider_http_target.ae` | 显式请求路径 `provider_http_open_at` |
| `provider_retry.ae` | 失败分类与 `Retry-After` |
| `provider_protocol_parse.ae` | 协议名/别名解析 |
| `provider_retry_policy.ae` | 重试决策状态机 |
| `agent_runtime.ae` | 流累加器：文本、工具调用、usage |
| `agent_runtime_protocols.ae` | 四协议的多轮消息构造 |
| `agent_protocol_dispatch.ae` | 协议分派的用户消息与请求体 |
| `agent_provider.ae` | OAuth 凭据刷新后重开请求 |
| `agent_provider_flow.ae` | 刷新 + 重试的组合流程 |
| `agent_auth.ae` | 凭据加载、刷新、持久化 |

## 循环、计划与记忆

| 夹具 | 主题 |
|---|---|
| `agent_loop.ae` | 回合上限、连续错误熔断、取消 |
| `agent_loop_store.ae` | 循环预算/计数/历史的 JSON 持久化 |
| `agent_plan.ae` | 任务清单与进度 |
| `agent_plan_store.ae` | 计划 JSON 持久化与恢复 |
| `agent_plan_tool.ae` | 计划维护工具（new/add/status/show/next/progress） |
| `agent_summary.ae` | 历史压缩摘要 |
| `agent_summary_utf8.ae` | UTF-8 边界安全的摘要裁剪 |
| `agent_memory.ae` | JSONL 持久化记忆与召回 |
| `agent_memory_tool.ae` | 记忆读写/删除/检索/渲染工具 |
| `agent_memory_advanced.ae` | 转义、删除、重新激活、排序检索、渲染与压缩 |
| `agent_events.ae` | 生命周期事件总线 |
| `agent_events_surface.ae` | 事件计数、末序号、清空与 JSONL 保存 |
| `agent_trace.ae` | span 时序与 JSON 导出 |
| `agent_trace_surface.ae` | 多 span JSONL 导出与原子保存 |
| `agent_trace_utf8.ae` | span JSON 的转义与控制字符回环 |
| `agent_cost.ae` | token 与 micro-USD 账本 |
| `agent_cost_surface.ae` | 分侧 token/费用、调用数、归并与重置 |
| `agent_cache.ae` | 有界工具结果缓存 |
| `agent_cache_surface.ae` | 容量、命中计数、peek/remove/keys |
| `agent_ratelimit.ae` | 令牌桶限流 |
| `agent_retry.ae` | HTTP 限流状态与退避 |
| `agent_retry_budget.ae` | 会话级重试预算 |

## 子代理与 MCP

| 夹具 | 主题 |
|---|---|
| `agent_subagent.ae` | 子任务信封与 JSON 结果 |
| `agent_subagent_pool.ae` | 有界并发调度状态机 |
| `agent_subagent_pool_store.ae` | 子代理池 JSON 持久化与恢复 |
| `mcp_agent_client.ae` | MCP 初始化、工具发现、调用 |
| `mcp_tool_adapter.ae` | MCP stdio 工具包装为 AgentTool 并注册 |
| `mcp_http_tool_adapter.ae` | MCP Streamable HTTP 工具包装与注册 |
| `mcp_stdio_agent.ae` | MCP stdio 握手、工具发现、调用、错误与超时 |
| `mcp_http.ae` | Streamable HTTP POST + SSE |
| `mcp_http_cancel.ae` | 取消中的 MCP 请求 |
| `mcp_http_reconnect.ae` | `Last-Event-ID` 续传 |
| `mcp_server.ae` | 有状态 MCP 服务端会话 |
| `mcp_server_stream.ae` | 服务端流式响应 |
| `mcp_tools.ae` | MCP 工具描述与结果解析 |

## 提示词、技能与代码操作

| 夹具 | 主题 |
|---|---|
| `agent_prompt_pack.ae` | 分段系统提示词与 token 估算 |
| `agent_skills.ae` | `SKILL.md` frontmatter 与正文解析 |
| `agent_skill_registry.ae` | 技能目录扫描、去重、检索与 prompt 渲染 |
| `agent_skill_tool.ae` | 技能列表/检索/加载工具 |
| `agent_config.ae` | 分层配置加载 |
| `agent_config_json.ae` | JSON/KV 配置加载与 provider/target 字段 |
| `agent_hooks.ae` | 密钥脱敏与输出裁剪 |
| `agent_hooks_utf8.ae` | UTF-8 边界裁剪与扩展密钥前缀 |
| `agent_output.ae` | 大工具输出落盘、预览与字节统计 |
| `agent_markdown.ae` | 代码块提取 |
| `agent_outline.ae` | 源码符号大纲 |
| `agent_outline_tool.ae` | `outline` AgentTool：声明列表与输出上限 |
| `agent_tui_prompt.ae` | raw-mode 行编辑：submit/cancel/edit 与 `> ` 渲染 |
| `agent_chunker.ae` | 大文件重叠切片 |
| `agent_context_pack.ae` | 搜索命中扩展为有界上下文片段 |
| `agent_diff_apply.ae` | 行范围替换与插入 |
| `agent_diff_apply_unified.ae` | 多 hunk 统一 diff 应用与上下文校验 |
| `agent_workspace.ae` | 文件指纹与并发一致性 |
| `agent_file_tree.ae` | `.gitignore` 感知的工作区文件列表 |
| `agent_standard_tools.ae` | 标准 read/write/edit/patch/grep/bash/list/undo 注册表与检查点回滚 |
| `agent_toolbox.ae` | 标准工具 + memory/plan/skills/todo/git 的完整 13 工具注册表 |
| `agent_checkpoint.ae` | 文件检查点：首次捕获、恢复与丢弃 |
| `agent_diagnostics.ae` | 编译器诊断解析 |
| `agent_diagnostics_json.ae` | `ae check --json` 结构化诊断与错误码查询 |
| `agent_git.ae` | `git status --porcelain` 解析 |
| `agent_git_tool.ae` | git status/diff stat/完整 diff/log 只读工具 |
| `agent_check_tool.ae` | `ae check --json` 作为 AgentTool，返回结构化诊断 |
| `agent_todo.ae` | TODO/FIXME 扫描 |
| `agent_todo_tool.ae` | 单文件/整树 TODO 扫描工具 |
| `agent_env_check.ae` | 环境变量预检 |
| `agent_eval.ae` | 最小评估框架 |
| `agent_eval_json.ae` | 评估报告 JSON 导出与保存 |

## 终端与渲染

| 夹具 | 主题 |
|---|---|
| `agent_tui_status.ae` | 显示宽度安全的单行状态栏 |
| `agent_tui_transcript.ae` | 有界 transcript 缓冲：按行追加、保留上限与尾部窗口渲染 |
| `term_event.ae` | 按键、鼠标、paste 解析 |
| `term_editor.ae` | 字素感知的多行编辑器 |
| `term_screen.ae` | 差分帧渲染 |
| `pi_tui_components.ae` | 组合 TUI 组件 |
| `pi_agent_callbacks.ae` | 回调式工具 |
| `pi_agent_core.ae` | Pi 核心组合 |
| `pi_agent_stdlib_full.ae` | 全部 Agent 模块的符号冲突检查 |

## 端到端

| 夹具 | 主题 |
|---|---|
| `pi_coding_agent_e2e.ae` | 完整 Pi 级 Agent 的端到端路径 |
| `pi_provider_dyn.ae` | `dyn Trait` provider 组合 |
