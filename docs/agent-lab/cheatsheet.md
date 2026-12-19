# Agent API 速查

按使用顺序排列。签名取自 `std/` 源码，参数名保留原样。

## 工具

```ae
pub trait AgentTool {
    fn agent_tool_name(&self) -> string;
    fn agent_tool_description(&self) -> string;
    fn agent_tool_schema(&self) -> string;          // 参数对象 JSON
    fn agent_tool_call(&self, arg: string) -> string; // 失败以 "error:" 开头
}

agent_registry_new() -> AgentToolRegistry
agent_registry_add(registry: &mut AgentToolRegistry, tool: dyn AgentTool) -> bool
agent_registry_count(registry: &AgentToolRegistry) -> i64
agent_registry_find(registry: &AgentToolRegistry, name: &string) -> i64
agent_registry_names(registry: &AgentToolRegistry) -> Vec[string]
agent_registry_openai_json(registry: &AgentToolRegistry) -> string
agent_registry_openai_responses_json(registry: &AgentToolRegistry) -> string
agent_registry_anthropic_json(registry: &AgentToolRegistry) -> string
agent_registry_gemini_tools_json(registry: &AgentToolRegistry) -> string
agent_registry_mcp_json(registry: &AgentToolRegistry) -> string
agent_tool_schemas_for(protocol: ProviderProtocol, registry: &AgentToolRegistry) -> string
agent_registry_call(registry: &AgentToolRegistry, name: &string, arg: &string) -> AgentToolOutput
agent_registry_call_checked(registry: &AgentToolRegistry, name: &string, arg: &string) -> AgentToolOutput
agent_registry_inventory(registry: &AgentToolRegistry) -> string
agent_tool_output_ok_flag(output: &AgentToolOutput) -> bool
agent_tool_output_text(output: &AgentToolOutput) -> string
```

## 标准工具

```ae
coding_tool_config_new(root: &string, approved: bool) -> CodingToolConfig
coding_tool_config_set_limits(config: &mut CodingToolConfig, max_output_bytes: i64, bash_timeout_ms: i64)
coding_tool_config_set_checkpoint(config: &mut CodingToolConfig, path: &string)
coding_tool_registry(config: &CodingToolConfig) -> AgentToolRegistry
coding_tools_add(registry: &mut AgentToolRegistry, config: &CodingToolConfig) -> i64
agent_toolbox_config_new(workspace: &string, memory_path, plan_path, skills_root) -> AgentToolboxConfig
agent_toolbox_config_from_env(workspace: &string, -> AgentToolboxConfig
agent_toolbox_config_set(config: &mut AgentToolboxConfig, approved: bool, max_output_bytes: i64, bash_timeout_ms: i64)
agent_toolbox_config_set_checkpoint(config: &mut AgentToolboxConfig, path: &string)
agent_toolbox_registry(config: &AgentToolboxConfig) -> AgentToolRegistry
check_tool_new(root: &string, binary: &string, timeout_ms: i64) -> CheckTool
outline_tool_new(root: &string, max_output_bytes: i64) -> OutlineTool
```

## 配置

```ae
agent_config_default() -> AgentConfig
agent_config_parse_kv(cfg: &mut AgentConfig, text: &string)
agent_config_parse_json(cfg: &mut AgentConfig, text: &string)
agent_config_apply_env(cfg: &mut AgentConfig)
agent_config_load(cfg: &mut AgentConfig, path: &string) -> bool
agent_config_to_json(cfg: &AgentConfig) -> string
agent_config_save(path: &string, cfg: &AgentConfig) -> bool
```

## 输出

```ae
output_store(dir: &string, label: &string, text: &string, preview_bytes: i64) -> OutputRef
```

## 策略

```ae
policy_check_shell(command: &string) -> PolicyDecision
policy_check_write_path(path: &string, workspace_root: &string) -> PolicyDecision
policy_check_read_path(path: &string, workspace_root: &string) -> PolicyDecision
policy_resolve_write_path(path: &string, workspace_root: &string) -> PolicyPath
```

## Schema

```ae
tool_spec_new(name: &string, description: &string) -> ToolSpec
tool_spec_add_param(spec: &mut ToolSpec, name: &string, kind: &string, description: &string, required: bool)
tool_spec_to_schema_json(spec: &ToolSpec) -> string   // 给 AgentTool 用
tool_spec_to_openai_json(spec: &ToolSpec) -> string
tool_spec_to_mcp_json(spec: &ToolSpec) -> string

tool_args_validate(schema_json: &string, arguments_json: &string) -> ToolArgsCheck
tool_args_ok_flag(check: &ToolArgsCheck) -> bool
tool_args_error(check: &ToolArgsCheck) -> string
```

## 技能

```ae
skill_parse_markdown(text: &string) -> SkillDoc
skill_registry_new() -> SkillRegistry
skill_registry_load(root: &string) -> SkillRegistry
skill_registry_count(registry: &SkillRegistry) -> i64
skill_registry_names(registry: &SkillRegistry) -> Vec[string]
skill_registry_find(registry: &SkillRegistry, name: &string) -> i64
skill_registry_get(registry: &SkillRegistry, name: &string) -> SkillDoc
skill_registry_select(registry: &SkillRegistry, query: &string) -> Vec[SkillDoc]
skill_registry_prompt(registry: &SkillRegistry, max_chars: i64) -> string
skill_tool_new(root: &string, max_chars: i64) -> SkillTool
todo_tool_new(root: &string, max_items: i64) -> TodoTool
```

## Provider 事件

```ae
provider_stream_new(protocol: ProviderProtocol) -> ProviderStream
provider_stream_feed(stream: &mut ProviderStream, chunk: &string) -> Vec[ProviderEvent]
provider_stream_finish(stream: &mut ProviderStream) -> Vec[ProviderEvent]
provider_stream_done(stream: &ProviderStream) -> bool
provider_stream_error(stream: &ProviderStream) -> string
provider_stream_input_tokens(stream: &ProviderStream) -> i64
provider_stream_output_tokens(stream: &ProviderStream) -> i64

provider_event_kind_name(event: &ProviderEvent) -> string  // text_delta | tool_end | usage | done | error
provider_event_text(event: &ProviderEvent) -> string
provider_event_tool_id(event: &ProviderEvent) -> string
provider_event_tool_name(event: &ProviderEvent) -> string
provider_event_arguments(event: &ProviderEvent) -> string
provider_event_input_tokens(event: &ProviderEvent) -> i64
provider_event_output_tokens(event: &ProviderEvent) -> i64
provider_event_stop_reason(event: &ProviderEvent) -> string
provider_event_error(event: &ProviderEvent) -> string
```

## Provider 请求

```ae
provider_openai_chat_request(model, system, prompt, max_tokens, tools_json) -> string
provider_openai_responses_request(model, system, prompt, max_tokens, tools_json) -> string
provider_anthropic_request(model, system, prompt, max_tokens, tools_json) -> string
provider_gemini_request(model, system, prompt, max_tokens, tools_json) -> string
provider_request_target(protocol, model) -> string

provider_http_open_at(protocol, tls, host, port, target, credential, payload, auth_mode) -> ProviderHttpSession
provider_http_open_payload(protocol, tls, host, port, model, credential, payload, auth_mode) -> ProviderHttpSession
provider_http_next(session: ProviderHttpSession, token: atomic, timeout_ms: i64) -> ProviderHttpStep
provider_http_status(session: &ProviderHttpSession) -> i64
provider_http_error(session: &ProviderHttpSession) -> string
provider_http_done(session: &ProviderHttpSession) -> bool
provider_http_input_tokens(session: &ProviderHttpSession) -> i64
provider_http_output_tokens(session: &ProviderHttpSession) -> i64
```

`ProviderHttpStep` 的两个字段：`step.session`（下一轮传回）与 `step.events`。

## 累加器与消息

```ae
agent_accumulator_new() -> AgentAccumulator
agent_events_text(events: &Vec[ProviderEvent]) -> string
agent_accumulator_absorb(acc: &mut AgentAccumulator, events: &Vec[ProviderEvent]) -> i64
agent_accumulator_text(acc: &AgentAccumulator) -> string
agent_accumulator_call_count(acc: &AgentAccumulator) -> i64
agent_accumulator_calls(acc: &AgentAccumulator) -> Vec[AgentToolCall]
agent_accumulator_has_calls(acc: &AgentAccumulator) -> bool
agent_accumulator_ok(acc: &AgentAccumulator) -> bool
agent_accumulator_error(acc: &AgentAccumulator) -> string

agent_tool_call_id(call: &AgentToolCall) -> string
agent_tool_call_name(call: &AgentToolCall) -> string
agent_tool_call_arguments(call: &AgentToolCall) -> string

agent_messages_new() -> AgentMessageList
agent_messages_add_user(list: &mut AgentMessageList, content: &string)
agent_messages_add_assistant_tool_calls(list: &mut AgentMessageList, content: &string, calls: &Vec[AgentToolCall])
agent_messages_add_tool_result(list: &mut AgentMessageList, call: &AgentToolCall, result: &string)
agent_messages_len(list: &AgentMessageList) -> i64
agent_messages_trim(list: &mut AgentMessageList, keep_last: i64) -> i64
agent_messages_json(list: &AgentMessageList) -> string

agent_openai_request_from_list(model, system, list, max_tokens, tools_json) -> string
agent_anthropic_request_from_list(model, system, list, max_tokens, tools_json) -> string
agent_gemini_request_from_list(system, list, max_tokens, tools_json) -> string
agent_responses_request_from_list(model, system, list, max_tokens, tools_json) -> string
agent_request_from_list(protocol: ProviderProtocol, model, system, list, max_tokens, tools_json) -> string
agent_user_message_for(protocol: ProviderProtocol, content: &string) -> string
```

## 执行器

```ae
agent_executor_run(registry: &AgentToolRegistry, calls: &Vec[AgentToolCall]) -> Vec[string]
agent_executor_run_session(registry: &AgentToolRegistry, calls: &Vec[AgentToolCall], session: &mut AgentSession) -> Vec[string]
agent_executor_run_checked(registry: &AgentToolRegistry, calls: &Vec[AgentToolCall]) -> Vec[string]
agent_executor_run_session_checked(registry: &AgentToolRegistry, calls: &Vec[AgentToolCall], session: &mut AgentSession) -> Vec[string]
agent_executor_run_approval(registry: &AgentToolRegistry, approval: &ApprovalEngine, allow_ask: bool, calls: &Vec[AgentToolCall]) -> Vec[string]
agent_executor_run_session_approval(registry: &AgentToolRegistry, approval: &ApprovalEngine, allow_ask: bool, calls: &Vec[AgentToolCall], session: &mut AgentSession) -> Vec[string]
agent_executor_followup_approval(protocol: ProviderProtocol, messages: &mut AgentMessageList, acc: &AgentAccumulator, registry: &AgentToolRegistry, session: &mut AgentSession, approval: &ApprovalEngine, allow_ask: bool) -> i64
agent_executor_followup_openai(messages: &mut AgentMessageList, acc: &AgentAccumulator, registry: &AgentToolRegistry, session: &mut AgentSession) -> i64
agent_executor_followup_anthropic(messages, acc, registry, session) -> i64
agent_executor_followup_gemini(messages, acc, registry, session) -> i64
agent_executor_followup_responses(messages, acc, registry, session) -> i64
agent_executor_followup(protocol: ProviderProtocol, messages, acc, registry, session) -> i64
agent_executor_results_json(results: &Vec[string]) -> string
```

## 会话与上下文

```ae
agent_session_open(path, id, model, max_tokens) -> AgentSession
agent_session_resume(path) -> AgentSession
agent_session_append_user(session, content) -> i64
agent_session_append_assistant(session, content, input_tokens, output_tokens) -> i64
agent_session_append_tool(session, tool, ok, output) -> i64
agent_session_set_status(session, status)
agent_session_status(session) -> string
agent_session_count(session) -> i64
agent_session_turns(session) -> i64
agent_session_tokens(session) -> i64
agent_session_summary(session, max_items, max_line_bytes) -> string
agent_session_restore_context(session, win: &mut ContextWindow) -> i64
agent_session_compact(session, keep_last) -> i64

context_window_new(max_tokens: i64) -> ContextWindow
context_window_push(win: &mut ContextWindow, role, content, pinned: bool) -> i64
context_window_total_tokens(win: &ContextWindow) -> i64
context_window_compact(win: &mut ContextWindow) -> i64
context_window_len(win: &ContextWindow) -> i64
```

## 记忆

```ae
memory_set(path: &string, key: &string, value: &string) -> bool
memory_get(path: &string, key: &string) -> string
memory_load(path: &string) -> Vec[MemoryEntry]
memory_delete(path: &string, key: &string) -> bool
memory_recall(path: &string, query: &string) -> Vec[MemoryEntry]
memory_search(path: &string, query: &string, limit: i64) -> Vec[MemoryEntry]
memory_render(entries: &Vec[MemoryEntry], max_chars: i64) -> string
memory_prompt(path: &string, query: &string, limit: i64, max_chars: i64) -> string
memory_compact(path: &string) -> bool
memory_clear(path: &string) -> bool
memory_tool_new(path: &string, max_chars: i64) -> MemoryTool
```

## 诊断

```ae
diag_parse_ae_line(line: &string) -> DiagnosticItem
diag_extract_all(stderr_text: &string) -> Vec[DiagnosticItem]
diag_parse_json(text: &string) -> Vec[DiagnosticItem]
diag_has_code(items: &Vec[DiagnosticItem], code: &string) -> bool
```

## 补丁

```ae
patch_replace_lines(source: &string, start_line: i64, end_line: i64, replacement: &string) -> PatchResult
patch_insert_after_line(source: &string, after_line: i64, addition: &string) -> PatchResult
patch_apply_unified(source: &string, patch: &string) -> PatchResult
```

## 上下文包

```ae
context_pack_build(root: &string, query: &string, max_files: i64, max_chars: i64) -> ContextPack
```

## 文件树

```ae
file_tree_scan(root: &string, max_depth: i64, max_entries: i64) -> FileTree
file_tree_render(root: &string, max_depth: i64, max_entries: i64) -> string
```

## 检查点

```ae
checkpoint_entries(path: &string) -> Vec[CheckpointEntry]
checkpoint_captured(path: &string, file: &string) -> bool
checkpoint_count(path: &string) -> i64
checkpoint_capture(path: &string, file: &string) -> bool
checkpoint_restore(path: &string) -> CheckpointResult
checkpoint_discard(path: &string) -> bool
```

## 循环与审批

```ae
agent_state_new(max_turns: i64, max_consecutive_errors: i64) -> AgentState
agent_should_stop(state: &mut AgentState, token: atomic) -> bool
agent_record_turn(state: &mut AgentState, tool_name, ok, summary)
agent_mark_done(state: &mut AgentState, reason)
agent_state_to_json(state: &AgentState) -> string
agent_state_from_json(text: &string) -> AgentState
agent_state_save(path: &string, state: &AgentState) -> bool
agent_state_load(path: &string) -> AgentState

plan_new(goal: &string) -> AgentPlan
plan_add_step(plan: &mut AgentPlan, title: &string) -> i64
plan_set_status(plan: &mut AgentPlan, index: i64, status: &string) -> bool
plan_next_pending(plan: &AgentPlan) -> i64
plan_progress_pct(plan: &AgentPlan) -> i64
plan_render_markdown(plan: &AgentPlan) -> string
plan_to_json(plan: &AgentPlan) -> string
plan_from_json(text: &string) -> AgentPlan
plan_save(path: &string, plan: &AgentPlan) -> bool
plan_load(path: &string) -> AgentPlan
plan_tool_new(path: &string, -> PlanTool

approval_new() -> ApprovalEngine
approval_add_rule(eng: &mut ApprovalEngine, tool, prefix, action)   // action: "allow" | "deny"
approval_evaluate(eng: &ApprovalEngine, tool, arg) -> string       // "allow" | "deny" | "ask"
approval_to_json(eng: &ApprovalEngine) -> string
approval_from_json(text: &string) -> ApprovalEngine
approval_save(path: &string, eng: &ApprovalEngine) -> bool
approval_load(path: &string) -> ApprovalEngine
```

## 子代理

```ae
subagent_task_new(task_id: &string, role: &string, goal: &string, max_turns: i64) -> SubagentTask
subagent_result_ok(task_id: &string, turns_used: i64, summary: &string) -> SubagentResult
subagent_result_err(task_id: &string, turns_used: i64, error: &string) -> SubagentResult
subagent_pool_new(max_parallel: i64) -> SubagentPool
subagent_pool_add(pool: &mut SubagentPool, task: SubagentTask) -> i64
subagent_pool_claim_index(pool: &mut SubagentPool) -> i64
subagent_pool_complete(pool: &mut SubagentPool, task_id, result: SubagentResult) -> bool
subagent_pool_cancel(pool: &mut SubagentPool, task_id: &string) -> bool
subagent_pool_results_json(pool: &SubagentPool) -> string
subagent_pool_to_json(pool: &SubagentPool) -> string
subagent_pool_from_json(text: &string) -> SubagentPool
subagent_pool_save(path: &string, pool: &SubagentPool) -> bool
subagent_pool_load(path: &string) -> SubagentPool
```

## 缓存

```ae
cache_new(capacity: i64) -> ResultCache
cache_put(cache: &mut ResultCache, key: &string, value: &string)
cache_get(cache: &mut ResultCache, key: &string) -> string
cache_peek(cache: &ResultCache, key: &string) -> string
cache_remove(cache: &mut ResultCache, key: &string) -> bool
cache_len(cache: &ResultCache) -> i64
cache_capacity(cache: &ResultCache) -> i64
cache_hits(cache: &ResultCache) -> i64
cache_misses(cache: &ResultCache) -> i64
cache_keys(cache: &ResultCache) -> Vec[string]
cache_clear(cache: &mut ResultCache)
```

## 评估

```ae
eval_report_new(suite_name: &string) -> EvalReport
eval_record(report: &mut EvalReport, case_id: &string, passed: bool, latency_ms: i64, note: &string)
eval_pass_rate_pct(report: &EvalReport) -> i64
eval_report_summary(report: &EvalReport) -> string
eval_report_to_json(report: &EvalReport) -> string
eval_report_save(path: &string, report: &EvalReport) -> bool
```

## 成本

```ae
cost_ledger_new(input_per_1k_micro: i64, output_per_1k_micro: i64) -> CostLedger
cost_record_usage(ledger: &mut CostLedger, input_toks: i64, output_toks: i64)
cost_input_tokens(ledger: &CostLedger) -> i64
cost_output_tokens(ledger: &CostLedger) -> i64
cost_calls(ledger: &CostLedger) -> i64
cost_input_micro_usd(ledger: &CostLedger) -> i64
cost_output_micro_usd(ledger: &CostLedger) -> i64
cost_total_tokens(ledger: &CostLedger) -> i64
cost_total_micro_usd(ledger: &CostLedger) -> i64
cost_merge(dst: &mut CostLedger, src: &CostLedger)
cost_reset(ledger: &mut CostLedger)
cost_format_usd(micro_usd: i64) -> string
```

## MCP

```ae
mcp_http_new(host, port, tls, target, authorization) -> McpHttpClient
mcp_start(command: &string) -> McpClient
mcp_terminate(client: &mut McpClient) -> i64
mcp_agent_client_new() -> McpAgentClient
mcp_agent_initialize(http: &mut McpHttpClient, client: &mut McpAgentClient, client_name, client_version, token, timeout_ms) -> bool
mcp_agent_refresh_tools(http, client, token, timeout_ms) -> i64
mcp_agent_call(http, client, name, arguments_json, token, timeout_ms) -> McpToolCallResult
mcp_agent_openai_tools(client: &McpAgentClient) -> string
mcp_agent_tool_count(client: &McpAgentClient) -> i64
mcp_agent_find_tool(client: &McpAgentClient, name: &string) -> i64
mcp_tool_call_ok(result: &McpToolCallResult) -> bool
mcp_tool_call_text(result: &McpToolCallResult) -> string
mcp_tool_call_error(result: &McpToolCallResult) -> string

mcp_stdio_agent_new() -> McpStdioAgent
mcp_stdio_agent_initialize(client: &mut McpClient, agent: &mut McpStdioAgent, client_name, client_version, token, timeout_ms) -> bool
mcp_stdio_agent_refresh_tools(client, agent, token, timeout_ms) -> i64
mcp_stdio_agent_call(client, agent, name, arguments_json, token, timeout_ms) -> McpToolCallResult
mcp_stdio_agent_openai_tools(agent: &McpStdioAgent) -> string
mcp_stdio_agent_tool_count(agent: &McpStdioAgent) -> i64
mcp_stdio_agent_close(client, agent) -> i64

mcp_stdio_tool_new(command: &string, tool: &McpTool, timeout_ms: i64) -> McpStdioTool
mcp_stdio_tools_register(registry: &mut AgentToolRegistry, command, tools: &Vec[McpTool], timeout_ms) -> i64
mcp_http_tool_new(host, port, tls, target, authorization, tool: &McpTool, timeout_ms) -> McpHttpTool
mcp_http_tools_register(registry: &mut AgentToolRegistry, host, port, tls, target, authorization, tools: &Vec[McpTool], timeout_ms) -> i64
```
