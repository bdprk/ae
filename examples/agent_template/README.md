# ae Agent 模板

一个可运行的最小 Agent 包，用来起步自己的 Agent 项目。`src/main.ae` 负责配置、Provider 请求、多轮工具循环与会话；`src/tools.ae` 负责工具实现与注册。

## 运行

```powershell
$env:AE_STD = "D:/用户/trevv/桌面/ae/ae/std"
$env:AE_API_KEY = "sk-..."
$env:AE_BASE_URL = "https://api.deepseek.com"
$env:AE_MODEL = "deepseek-chat"
$env:AE_WORKSPACE = "."
$env:AE_APPROVE = "1"
ae run -- "read note.txt and summarize it"
```

离线验证：

```powershell
$env:AE_API_KEY = "test"
$env:AE_BASE_URL = "http://127.0.0.1:18553"
$env:AE_MODEL = "mock"
ae run -- "read note.txt"
```

## 文件

| 文件 | 作用 |
|---|---|
| `ae.toml` | 包名、版本、edition |
| `src/main.ae` | 端点解析、请求构造、流读取、工具回填、会话落盘 |
| `src/tools.ae` | `AgentTool` 实现、schema、`build_registry` |

## 增加一个工具

1. 在 `src/tools.ae` 新建结构体，实现 `AgentTool` 的四个方法。
2. `agent_tool_schema` 返回参数对象 JSON（`{"type":"object","properties":{...},"required":[...]}`）。
3. 在 `build_registry` 里用 `agent_registry_add` 注册。
4. 在工具实现里用 `json_parse` 读参数；失败返回以 `error:` 开头的字符串。
5. 运行一次，确认 `TOOL <name> -> ...` 出现。

## 上线前需要补的部分

- 会话恢复：`agent_session_resume` + `agent_session_summary`。
- 上下文压缩：`context_window_*`。
- 审批策略：`agent_approval.ae` 的规则引擎。
- 重试与限流：`agent_retry.ae`、`agent_ratelimit.ae`。
- 观测：`agent_trace.ae`、`agent_events.ae`、`agent_cost.ae`。

完整示例与练习见 `docs/agent-lab/`。需要完整工具箱、审批、会话恢复、MCP 与流式输出时，直接以 `examples/agent_cli/` 为起点。
