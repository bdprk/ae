# Building Coding Agents in `ae`

从零开始的八阶段课程与可运行示例见 [Agent Lab](agent-lab/README.md)。

`ae` provides a self-contained language and standard-library foundation for building Pi-class Coding Agents (`pi-ai` + `pi-tui` + `pi-coding-agent`). The pure C backend contains the POSIX and Windows system surfaces. Linux CI exercises the full non-interactive corpus; Windows CI exercises the same corpus, while interactive ConPTY and raw-console recovery still require a console runner.

The current completion boundary, remaining gaps and reproducible verification commands are recorded in the [Pi parity handoff](handoff/2026-12-17-pi-parity.md).

## Quick Start

Run the self-contained 7-tool Coding Agent example:

```sh
ae run --pure examples/pi_coding_agent.ae
```

For a usable package instead of a demo, `examples/agent_cli` is a complete CLI
agent: the 13-tool toolbox, approval engine, resumable sessions, context
compaction, streaming text through `write_stdout`, and token/cost accounting.
Set `AE_API_KEY`, `AE_BASE_URL`, `AE_MODEL`, `AE_WORKSPACE` and `AE_APPROVE`,
then run it inside the package. For a refreshable credential, set
`AE_OAUTH_STORE` to an `oauth_store_save` token file and configure
`AE_OAUTH_TOKEN_ENDPOINT`, `AE_OAUTH_CLIENT_ID` and `AE_OAUTH_SCOPE`; the CLI
refreshes it before each model request when it enters the skew window and
forces one refresh-and-reopen when the provider answers 401. `AE_SYSTEM`
replaces the built-in coding-agent system prompt.

```sh
cd examples/agent_cli
ae run -- "read note.txt and summarize it"
```

`AE_DRY_RUN=1 ae run` prints the resolved toolbox and exits without a provider.
`AE_CHAT=1` keeps one session across tasks read from stdin (`/clear`, `/status`,
`/history`, `/compact`, `/model <name>`, `/approve <tool>`, `/exit`); `AE_TUI=1`
reads each task through raw-mode line editing with a model status row above the
prompt, and `AE_TUI_SCREEN=1` adds an opt-in full-screen transcript view in a
real terminal (alternate screen, hidden cursor, `agent_tui_transcript` +
`term_screen` frame with a model status bar). MCP tools come from
`AE_MCP_COMMAND` (stdio) or `AE_MCP_URL` (Streamable HTTP).

`examples/pi_coding_agent.ae` demonstrates:
- Dynamic tool dispatch via `Vec[dyn Tool]` (`read`, `write`, `edit`, `grep`, `bash`, `scan`, `diff`)
- Real loopback HTTP/1.1 + SSE streaming (`std/net/tcp.ae`, `std/net/http_pool.ae`, `std/std/http_sse.ae`)
- Bounded multi-turn orchestration (`std/std/agent_loop.ae`) and token-budgeted context compaction (`std/std/agent_context.ae`)
- JSONL session persistence (`std/std/jsonl.ae`), rotated file logging (`std/std/log_file.ae`), and differential terminal rendering (`std/std/term_screen.ae`)

## Runtime and Protocol Foundation

- `std/net/tls.ae`, `std/net/http_stream.ae` and `std/std/http_sse.ae` — TLS identity verification, streamed HTTP bodies and incremental SSE events.
- `std/std/json_rpc.ae`, `std/std/mcp_server.ae`, `std/std/mcp_http.ae`, `std/std/mcp_tools.ae` and `std/std/mcp_agent_client.ae` — bounded JSON-RPC lines, bidirectional inbox routing, stateful MCP sessions, incremental POST/GET event streams, `Mcp-Session-Id`, `Last-Event-ID`, MCP tool discovery/call schema bridging, cancellable Streamable HTTP tool calls, and `mcp_agent_call_reconnect`, which retries a failed `tools/call` once under `McpHttpReconnect` (policy-reserved attempt, backoff delay, preserved session, cleared client error and reset counter after success).
- `std/std/mcp_stdio_agent.ae` — stateful MCP stdio client state over `mcp.ae`'s `McpClient`: `initialize` negotiation, cached `tools/list` discovery, OpenAI/MCP tool arrays, cancellable `tools/call` parsing and immediate process-group shutdown (`mcp_terminate`).
- `std/std/mcp_tool_adapter.ae` — registers discovered MCP tools as `AgentTool` implementations for Streamable HTTP or stdio; each call performs its own handshake and maps `isError` results to `error:`.
- `std/std/provider.ae` — provider-neutral request bodies and incremental SSE normalization for OpenAI Chat/Responses, Anthropic Messages and Gemini `generateContent`, with HTTP/TLS streaming, API-key or bearer authentication, failure classes, retry delays and request reopening; raw message-array builders and `provider_http_open_payload` carry multi-turn tool conversations, while `provider_http_open_at` takes an explicit request target for gateways with a versioned base path. `provider_protocol_from_name` resolves canonical names and short aliases.
- `std/std/agent_runtime.ae` — Streaming `ProviderEvent` accumulator for text/tool calls/usage/stop/error plus OpenAI Chat, OpenAI Responses, Anthropic and Gemini message builders, tool-round appenders and request helpers for multi-turn agent loops, including protocol-selected `agent_request_from_list` and `agent_user_message_for`; `agent_events_text` returns the text deltas in one event batch for incremental rendering through the `write_stdout` builtin, and `agent_messages_trim` bounds a long protocol message list without splitting a tool round.
- `std/std/oauth.ae` — discovery parsing, RFC 8628 device authorization/token polling, refresh-token grants and token-expiry helpers.
- `std/std/oauth_store.ae` — durable token files with a cross-process lock, atomic replacement, stable JSON encoding and missing/parse-error states.
- `std/std/agent_auth.ae` — loads stored OAuth credentials, refreshes expired tokens through the token endpoint, persists rotated refresh tokens, renders bearer headers and supports forced refresh rotation.
- `std/std/agent_provider.ae` — refreshes OAuth credentials and reopens a failed provider session with the replacement bearer credential while preserving the original payload.
- `std/std/agent_provider_flow.ae` — combines OAuth refresh/reopen recovery with `ProviderRetryPolicy` non-blocking retry driving.
- `std/std/io_cancel.ae`, `std/std/sync/cancel.ae` and `std/std/event_loop.ae` — cooperative cancellation, monotonic deadlines and one loop over TCP, TLS, child-process, terminal and timer readiness.
- `std/std/proc.ae` and `std/std/pty.ae` — independent three-stream children, bounded output queues, cancellation, process-group cleanup, POSIX PTYs and the pure-runtime Windows Job Object/ConPTY path.
- `std/std/term_event.ae`, `std/std/term_input.ae` and `std/core/unicode_width.ae` — streamed xterm/kitty key, mouse and paste parsing, raw-mode recovery, resize watches and callbacks, OSC 52 response decoding and grapheme-safe layout.
- `std/std/fs_lock.ae`, `std/std/fs_atomic.ae`, `std/std/gitignore.ae` and `std/std/log_file.ae` — generation-checked locks, durable replacement, repository matching and locked/rotated JSONL logging.
- `std/std/plugin.ae` — native plugin extensions for compiled C backends; POSIX pure C and legacy C backends run calls in an isolated worker process with crash and timeout boundaries, while Windows builds load in-process. ABI v2 adds `ae_plugin_manifest` capability JSON via `Plugin::manifest()` and an `ae_plugin_call_v2` dispatcher whose non-zero status is reported as a call failure. None provides a capability sandbox.

## Multi-turn Tool Loop

A provider-neutral loop can be assembled from the modules in this document:

1. Create an `AgentSession` (`agent_session_open`) and an `AgentMessageList`
   (`agent_messages_new`); append the initial user message.
2. Build the request with `agent_openai_request_from_list`,
   `agent_anthropic_request_from_list`, `agent_gemini_request_from_list` or
   `agent_responses_request_from_list`, then send it through
   `provider_http_open_payload` (or `agent_provider_flow_next` for OAuth-aware
   retries).
3. Fold `ProviderEvent` batches into an `AgentAccumulator`
   (`agent_accumulator_absorb`). A terminal batch exposes
   `agent_accumulator_calls`.
4. Dispatch calls with `agent_executor_followup` (or the protocol-specific
   `agent_executor_followup_openai`/`_anthropic`/`_gemini`/`_responses`); it runs each call
   through the `AgentToolRegistry`, records tool results in the session and
   appends the assistant tool-call plus tool-result messages.
5. Repeat until `agent_accumulator_ok` and no calls remain; the session file is
   resumable with `agent_session_resume` and `agent_session_restore_context`.

## Agent Standard Library Modules (`std/std/`)

### Orchestration, Context & Memory
- `agent_loop.ae` — Bounded multi-turn loop controller (`max_turns`, consecutive-error circuit breaker, `Cancel` token) with JSON state persistence.
- `agent_context.ae` — Token-budgeted context window manager with pinned system prompt preservation.
- `agent_summary.ae` — Turn-history compaction summarizer with UTF-8-boundary line clipping for dropped context windows.
- `agent_memory.ae` — Persistent JSONL-backed cross-session key-value memory store with recall, tombstones, relevance-ranked search, prompt rendering, compaction and timestamps.
- `agent_memory_tool.ae` — `AgentTool` wrapper over the memory store (`get`/`set`/`delete`/`search`/`render`).
- `agent_session.ae` — Resumable JSONL session transcript with turn/token accounting, compaction, status tracking, summary rendering and context-window restore.
- `agent_plan.ae` — Structured task/checklist planner with progress percentage, Markdown rendering and atomic JSON save/load persistence.
- `agent_plan_tool.ae` — `AgentTool` wrapper over the persisted plan (`new`/`add`/`status`/`show`/`next`/`progress`/`goal`).
- `agent_subagent.ae` — Subagent task delegation envelope and JSON handoff protocol.
- `agent_subagent_pool.ae` — Bounded-parallel subagent scheduler state with claim, complete, cancel, aggregated JSON results, and atomic JSON persistence.
- `agent_config.ae` — Layered runtime configuration loader (`defaults < KV file < env`), now also accepting a JSON config object, saving JSON, and carrying `provider`/`target` alongside model, endpoint, key, turn and timeout settings.

### Prompting, Schemas & Skills
- `prompt_template.ae` — Linear O(N) `{{var}}` prompt renderer and unresolved-placeholder checker.
- `agent_prompt_pack.ae` — Sectioned system-prompt assembler with token estimation.
- `agent_skills.ae` — `SKILL.md` frontmatter (`name`, `description`) and Markdown body parser.
- `agent_skill_registry.ae` — Disk-backed skill discovery: recursive `SKILL.md` loading, duplicate suppression, name lookup, query selection and a budgeted prompt block.
- `agent_skill_tool.ae` — `AgentTool` wrapper over a skills directory (`list`/`search`/`use`).
- `tool_schema.ae` — Declarative JSON Schema builder for OpenAI Function Calling and MCP `tools/list`; `tool_spec_to_schema_json` returns the bare parameter object used by `AgentTool::agent_tool_schema`, with `json_quote` escaping for names/descriptions.
- `tool_args.ae` — Tool-call argument validation for required names, top-level and nested property types, array item types and enum membership; also unwraps OpenAI `function.parameters`/MCP `inputSchema` envelopes.
- `agent_tool_registry.ae` — Dynamic `AgentTool` trait registry with duplicate-name checks, protocol-shaped schema rendering (OpenAI Chat nested functions, OpenAI Responses flat functions, Anthropic `input_schema`, one Gemini `functionDeclarations` array, and MCP `tools/list`), name-based dispatch and schema-checked calls through `tool_args.ae`; `agent_runtime.ae`'s `agent_tool_schemas_for` dispatches the right shape by `ProviderProtocol`.
- `agent_executor.ae` — Dispatches accumulated model tool calls through the registry, records results in the agent session and appends follow-up messages for OpenAI Chat, OpenAI Responses, Anthropic and Gemini (`agent_executor_followup` dispatches by `ProviderProtocol`); schema-checked `agent_executor_run_checked` variants are available, and `agent_executor_run_approval`/`agent_executor_followup_approval` gate each call through an `ApprovalEngine` (`deny` blocks, `ask` needs `allow_ask`).
- `agent_markdown.ae` — Fenced Markdown code-block extractor for LLM replies.

### Code Reading, Editing & Navigation
- `edit_patch.ae` — Exact-once unique search-and-replace editor (`edit_replace_unique`, `edit_file_unique` via `write_atomic`).
- `agent_checkpoint.ae` — First-capture file checkpoint: records original content or absence per path, restores originals and removes created files, and discards the record.
- `agent_standard_tools.ae` — Ready-made `read`/`write`/`edit`/`patch`/`grep`/`bash`/`list`/`undo` tool registry with workspace path policy, approval flags, shell policy checks, output clipping, workspace-root command execution and command timeouts (`coding_tool_registry`); the read tool accepts optional 1-based `start`/`end` line bounds, `patch` applies a unified diff through `patch_apply_unified`, and `coding_tool_config_set_checkpoint` makes write/edit/patch capture each file's original state once so `undo` can restore or discard the workspace changes; `coding_tools_add` extends an existing registry.
- `agent_toolbox.ae` — One-call complete 13-tool registry combining the standard tools with memory, plan, skills, TODO and read-only git inspection; `agent_toolbox_config_from_env` reads the path/approval/limit/checkpoint environment.
- `agent_diff_apply.ae` — Deterministic 1-based line-range replacement and insertion, plus multi-hunk unified-diff application (`patch_apply_unified`) with exact context verification.
- `code_search.ae` — `.gitignore`-aware repository code grep with `max_hits` cap, in literal and byte-oriented regex flavours (`code_search_repo`/`code_search_regex_repo`); the standard `grep` tool selects one with its optional `regex` argument.
- `agent_outline.ae` — Source symbol outline extractor (`fn`, `struct`, `enum`, `trait`, `impl`); `agent_outline_tool.ae` exposes it as the `outline` AgentTool with workspace path policy and an output budget.
- `agent_chunker.ae` — Line-aware overlapping code chunker for large-file indexing and RAG.
- `agent_context_pack.ae` — Workspace search hits expanded to bounded context snippets with file/byte limits for prompt assembly (`context_pack_build`).
- `agent_workspace.ae` — File content fingerprinting for optimistic concurrency checks between `read` and `edit`.
- `agent_file_tree.ae` — `.gitignore`-aware workspace file listing with depth/entry limits and workspace-relative paths (`file_tree_scan`/`file_tree_render`).
- `agent_diagnostics.ae` — Compiler diagnostic parser for both the `ae: <path>:<line>:<col>: <message>` text form and the structured `ae check --json` array, with stable error codes.
- `agent_git.ae` — `git status --porcelain` parser and dirty-state detector.
- `agent_git_tool.ae` — `AgentTool` wrapper for read-only git status, diff stat, full `git diff` and recent log inspection, all clipped to a configurable output budget (`git_tool_new_limited`).
- `agent_check_tool.ae` — `ae check --json` as an `AgentTool` with workspace path policy, a timeout and stable `path:line:col: code message` output (`check_tool_new`); the CLI registers it when `AE_BIN` is set.

### Safety, Reliability & Observability
- `tool_policy.ae` — Shell command and workspace-boundary safety guardrails, including normalized workspace-relative path resolution and symlink-escape rejection (`policy_resolve_write_path`, `policy_check_read_path`), plus Windows destructive-command and reset/clean/pipe-to-shell screening.
- `agent_approval.ae` — Session-scoped rule-based tool approval engine (`deny` > `allow` > `ask`) with JSON persistence.
- `agent_hooks.ae` — Secret redaction (`sk-`, `ghp_`, GitHub/Slack/AWS/Google/Stripe prefixes, `Bearer `) and UTF-8-boundary output clipping hooks.
- `agent_output.ae` — Large tool-output offload: writes the full text to a timestamped `.txt` under a sanitized label and returns a bounded preview plus byte count.
- `agent_retry.ae` — HTTP/LLM rate-limit status detection, capped exponential backoff, and `Retry-After` parsing.
- `agent_ratelimit.ae` — Monotonic token-bucket rate limiter.
- `agent_cost.ae` — Exact integer micro-USD LLM token and cost ledger with per-side accessors, call count, reset and merge.
- `agent_trace.ae` — Monotonic-clock span tracer with JSONL export and atomic save.
- `agent_cache.ae` — Bounded in-memory tool-result cache with eviction, hit/miss counters, peek/remove/key inspection.
- `agent_events.ae` — Structured lifecycle event bus with JSONL export, event/last-sequence accessors, clear and atomic save.
- `agent_eval.ae` — Lightweight benchmark and regression evaluation harness with JSON report export and atomic save.
- `agent_todo.ae` — Source-code `TODO:` / `FIXME:` marker scanner.
- `agent_todo_tool.ae` — `AgentTool` wrapper over TODO/FIXME scanning for one file or the gitignore-filtered workspace tree.
- `agent_env_check.ae` — Preflight required environment-variable readiness checker.
- `agent_tool_router.ae` — Canonical tool-name and alias router.
- `agent_slash.ae` — Interactive slash-command parser (`/compact`, `/model ...`).
- `agent_tui_status.ae` — `status_bar_render` draws a display-width-safe single-line TUI status bar with left and right labels.
- `agent_tui_transcript.ae` — Bounded `TuiTranscript` buffer: `tui_transcript_push` splits newline-delimited text, retention limits trim logical lines, and `tui_transcript_render` returns the newest display-width-safe rows.
- `agent_tui_prompt.ae` — Raw-terminal prompt logic over `TuiEditor`: `tui_prompt_apply`/`tui_prompt_event` classify Enter as submit, Ctrl-C/Ctrl-D/Esc as cancel and feed every other key to the editor; `tui_prompt_render` draws the `> ` row. The caller owns raw mode and rendering.
- `term_record.ae` — JSONL terminal input/frame recording with deterministic `KeyStream` + `TuiEditor` replay.
