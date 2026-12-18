# Agent 实验课练习

练习题按难度分为三档：

- A 档：改参数、加断言，验证理解。
- B 档：新增功能，需要读 SDK 源码。
- C 档：设计与权衡，需要写文档说明取舍。

每题的验收以"能运行 + 输出可核对"为准，不要求特定实现。

## 第一章 工具

**1.1（A）** 把 Lab 01 的 `NoteTool` 改成同时支持 `list` 动作，返回沙箱内的文件名列表。验收：`read`/`write`/`list` 三个动作各有一条成功输出，缺参数仍返回 `error:`。

**1.2（A）** 给 `NoteTool` 的 schema 增加 `mode` 枚举（`"read" | "write"`），用 `tool_args_validate` 检查非法枚举值被拒绝。

**1.3（B）** 实现 `DiffTool`：参数 `path`，返回该文件相对上一次 `write` 的 LCS 差异行数。可用 `std/std/text_diff.ae`。验收：先写后改，`diff_ops > 0`。

**1.4（B）** 让 registry 的记录顺序可观察：实现 `agent_registry_names_sorted`，按字典序返回工具名，不改变注册顺序。

**1.5（C）** 阅读 `agent_registry_call_checked`，说明为什么 `agent_tool_schema` 必须返回参数对象而不是 OpenAI 包装对象。写一段 200 字以内的分析，附一个会让校验失效的最小 schema。

## 第二章 Provider 流

**2.1（A）** 把 Lab 02 的 OpenAI SSE 改成每 1 字节喂入，确认事件序列不变。

**2.2（A）** 增加一个 `finish_reason: "length"` 的用例，验证 `provider_event_stop_reason` 返回 `length`。

**2.3（B）** 构造一个 Gemini `streamGenerateContent` 的 SSE 片段（`candidates[0].content.parts[0].text` 与 `usageMetadata`），让 `provider_stream_new(GeminiGenerateContent)` 产生 `text_delta` 与 `usage`。

**2.4（B）** 在 Lab 02 中统计每个事件的协议字段（`provider_event_protocol`），确认四个协议的请求体都能被解析，并打印一张协议 × 事件矩阵。

**2.5（C）** 设计一个"乱序 SSE"防护：当 `tool_end` 早于 `tool_start`、或 `usage` 在 `done` 之后到达时，说明当前实现的处理方式，并给出一个不破坏正常流的修正方案。

## 第三章 多轮循环

**3.1（A）** 把 Lab 03 的 `max turns` 从 3 改成 2，观察工具回合尚未结束时会发生什么，给出终止路径。

**3.2（A）** 给 mock 服务端增加第三轮：模型继续输出第二个工具调用，验证 `tool_rounds == 2` 且第二次请求包含第一个工具结果。

**3.3（B）** 把 `agent_executor_followup_openai` 替换为手写拼装：使用
`agent_openai_assistant_tool_calls_message` 与 `agent_openai_tool_message` 两个函数，保持行为不变。

**3.4（B）** 实现工具失败注入：当 `NoteTool` 收到空 `body` 时返回 `error: empty body`，验证错误结果被回填进第二轮请求，模型仍能给出最终答复。

**3.5（C）** 比较两种终止策略：固定回合上限与连续错误熔断（`agent_state_new` + `agent_should_stop`）。说明在什么负载下各自更合适，并给出一个同时启用两者的配置。

## 第四章 真实 Provider

**4.1（A）** 用一个本地 OpenAI 兼容服务（vLLM、Ollama 或 Python mock）跑通 Lab 04，确认 `ENDPOINT` 拼接正确。

**4.2（A）** 把 `AE_BASE_URL` 设置成带路径前缀的地址（如 `https://open.bigmodel.cn/api/paas/v4`），确认最终请求路径是 `/api/paas/v4/v1/chat/completions` 或服务实际要求的路径，并记录差异。

**4.3（B）** 增加 `AE_TIMEOUT_MS`：把 `provider_http_next` 的超时传给 `provider_http_open_payload` 之后的每次读取，验证超时返回错误事件而不是挂死。

**4.4（B）** 接入 `agent_retry` 的 `Retry-After` 解析：当服务端返回 429 时，打印建议等待毫秒数并重试一次。

**4.5（C）** 设计一个多 Provider 回退链：主端点 5xx 时切到备用端点，保持同一个会话与消息列表。说明如何在 `AgentSession` 中记录切换事实。

## 第五章 编码 Agent

**5.1（A）** 关闭 `AE_APPROVE` 运行 Lab 05，确认 `write`/`bash` 返回 `error: ... requires AE_APPROVE=1`，只读任务仍能完成。

**5.2（A）** 给 `bash` 工具增加 `AE_BASH_TIMEOUT_MS` 环境变量，验证超时返回 `error: command timed out`。

**5.3（B）** 增加 `todo` 工具：扫描工作区的 `TODO:` 与 `FIXME:`，返回文件、行号与文本。参考 `std/std/agent_todo.ae`。

**5.4（B）** 实现 `AE_SESSION` 的 `--resume` 端到端：第一次运行完成两个工具调用，第二次运行 `AE_RESUME=1` 后摘要出现在本轮请求里。验收：两次运行共用同一个 session 文件，第二次的 `prompt` 包含 `Previous session`。

**5.5（B）** 把 `AE_MAX_TURNS` 的预算失败改成可恢复：达到上限时先让模型输出总结，再退出；验收：失败路径仍有 `MODEL:` 文本。

**5.6（C）** 设计一个工作区边界策略：`write`/`edit` 只能落在 `AE_WORKSPACE` 内，`bash` 的工作目录固定为工作区，符号链接与 `..` 都要被拒绝。给出实现位置与测试用例清单。

## 第六章 MCP

**6.0（A）** 把 Lab 06 的 `tools/list` 响应改成两个工具，确认 `mcp_agent_tool_count == 2`，并打印 `mcp_agent_openai_tools` 的数组长度。

**6.1（B）** 给 Lab 06 的适配器增加 `isError: true` 的处理：服务端返回错误时，`agent_tool_output_ok_flag` 必须为 false，`agent_tool_output_text` 以 `error:` 开头。

**6.2（B）** 把 Lab 06 的短会话改成复用会话：在 `main` 里初始化一次，把 `McpHttpClient` 与 `McpAgentClient` 传给一个 `dispatch_mcp` 函数，代替 `AgentTool` 适配器。比较两种方式的握手次数。

**6.3（C）** 设计 `Last-Event-ID` 续传：服务端断开后，客户端用上一次的事件 id 重新打开 GET 长监听。说明 `mcp_http_set_last_event_id` 的调用时机与失败回退。

## 第七章 限流与重连

**7.1（A）** 把 Lab 07 的 `Retry-After` 改成 2 秒，确认 `DELAY_MS=2000`；再删除该响应头，确认退避按 `base_ms` 增长。

**7.2（B）** 给 Lab 07 增加最大重试次数：用一个始终返回 429 的 mock，验证第 N 次后停止并打印最终失败原因。

**7.3（C）** 设计一个按失败类型分流的重试策略：`RateLimit` 等待后重开，`Server` 指数退避，`Auth` 不重试并提示刷新凭据，`Client` 直接返回。写出决策表与测试用例。

## 第八章 子代理

**8.1（A）** 把 Lab 08 的 worker 数改成 1 和 4，确认 `pool_join` 都返回 4，且 `running` 从不超限。

**8.2（B）** 给 Lab 08 增加一个失败任务：输入文件不存在时写入 `error` 结果，`subagent_pool_results_json` 中出现 `ok:false`。

**8.3（C）** 把 `subagent_pool` 的状态持久化成 JSONL，进程重启后恢复 pending 任务。说明哪些字段必须持久化、哪些可以从结果重算。

## 综合题

**9.1（B）** 用 `agent_subagent_pool.ae` 把 `grep` 搜索拆成三个并行子任务，主 Agent 汇总结果。验收：每个子任务有 claim/complete 记录，主流程只读取聚合结果。

**9.2（B）** 用 `mcp_agent_client.ae` 连接一个本地 MCP stdio 服务，把 `tools/list` 的结果转换成 `AgentTool` 注册到 registry。验收：模型能调用一个来自 MCP 的工具。

**9.3（C）** 用 `term_event.ae` + `term_screen.ae` 给 Lab 05 增加一个最小的流式界面：显示用户输入、模型文本增量、当前工具名与耗时。要求不引入新的编译器内建。

**9.4（C）** 为 Lab 05 写一份故障复盘模板：记录一次工具失败、一次 429、一次会话恢复，各自的状态迁移与观测点。模板字段至少包含时间、输入、决策、输出、下一步。
