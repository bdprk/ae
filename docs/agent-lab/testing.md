# Agent 测试方法

Agent 的测试分四层：工具、协议、循环、端到端。每层都能脱离真实模型运行。

## 工具层

直接调用 registry，不经过模型：

```ae
let output = agent_registry_call_checked(&registry, "read", "{\"path\":\"note.txt\"}");
assert(agent_tool_output_ok_flag(&output));
```

覆盖：

- 合法参数、缺参数、类型错误、多余参数。
- 路径穿越、绝对路径、空输入。
- 输出超过截断阈值。
- 未知工具名。

这一层不需要网络，是最便宜、最稳定的回归测试。

## 协议层

用字符串构造 SSE 响应，按任意大小切片喂给 `provider_stream_feed`：

```ae
let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n\n";
var stream = provider_stream_new(ProviderProtocol::OpenAiChat);
let events = provider_stream_feed(&mut stream, slice(sse, 0, 3));
```

覆盖：

- 事件跨块拆分。
- `[DONE]` 缺失时 `provider_stream_finish` 补 `done`。
- 错误事件、usage 缺失、工具调用分片。
- 四个协议各一份最小响应。

## 循环层

用 loopback TCP 服务器按脚本返回响应，客户端走真实的 `provider_http_open_at` 与 `provider_http_next`。Lab 03 是完整的模板：

1. `tcp_bind(0)` 取临时端口。
2. `spawn` 启动 mock，按回合返回不同的 SSE。
3. 主线程跑 Agent 循环。
4. `wait` 服务器句柄，检查请求体里是否出现工具结果。

覆盖：

- 单工具回合、多工具回合、失败工具后恢复。
- 429 后重开（Lab 07）。
- 空响应、连接中断。

## 端到端

用真实模型跑固定任务，比较**工具序列与最终状态**，不比较文本：

| 检查项 | 方式 |
|---|---|
| 工具序列 | 会话 JSONL 里 `role=tool` 的 tool 字段顺序 |
| 成功状态 | 报告文件存在且 JSON 可解析 |
| 预算 | `agent_session_tokens` 与 `cost_total_micro_usd` |
| 恢复 | 两次运行共用 session，`seq` 连续 |

模型有随机性，断言必须落在确定性产物上。

## 反例注入

在 mock 服务端按回合注入：

- `data: {"error":{"message":"rate limited"}}` → 错误事件。
- 工具调用参数缺 required 字段 → 校验失败。
- 工具调用不存在的工具名 → `unknown tool`。
- 连续三次工具失败 → 熔断路径。

每个反例对应一个断言，避免"看起来能跑"。

## 取消与超时

- 给 `provider_http_next` 传一个已经触发的 token，确认返回 `cancelled`。
- 给 `proc_run_cancel` 传 50 ms 超时，确认 `timed_out`。
- 在 mock 服务端 sleep 超过客户端预算，确认客户端先返回。

## 测试组织

```
tests/
  tools/        工具层：直接调用 registry
  streams/      协议层：SSE 字符串夹具
  loops/        循环层：loopback mock
  e2e/          端到端：真实模型，手动或定时运行
```

前三层进 CI；端到端按需运行，避免费用与不稳定性。`scripts/agent_lab_check.py` 是循环层的完整实现，可以直接复制。
