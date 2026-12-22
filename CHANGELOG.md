# Changelog

All notable, user-visible changes to the `ae` toolchain and the language it compiles are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); `1.0.2` is the current release. Internal work (test frameworks, ADRs, CI plumbing, the differential fuzzer) is listed only where a user can observe it.

## [Unreleased]

### Fixed
- The pure-MIR runtime no longer lets `to_string(s)` / `slice(s, 0, len(s))` on
  a borrowed string (a vector element, `slice_view`, a literal) return the view:
  `ae_str_concat_at` copies a non-owned operand when the appended text is empty,
  so a copy pushed into another vector survives the source vector's release
  instead of dangling (this crashed `agent_tui_transcript` and the coding-agent
  CLI on non-ASCII tool output with `string index splits a UTF-8 character`).
- `examples/agent_cli` clips tool output and transcript lines with
  `truncate_utf8`, so non-ASCII tool results no longer trap while printing.
- `examples/agent_cli`, `examples/agent_lab/04_connect_provider.ae` and
  `examples/agent_lab/05_coding_agent.ae` join `AE_BASE_URL` paths through the
  new `url_join_path`: a base with a version prefix (`https://gateway/v1`) no
  longer produces `/v1/v1/chat/completions`.
- The standard `bash` tool runs POSIX commands through a POSIX bash on Windows
  (Git Bash / MSYS / Cygwin found on PATH, or `AE_SHELL`) instead of `cmd.exe`,
  and its description names the shell; without a POSIX shell it still uses
  `cmd.exe`.
- Tool results crossing the executor boundary pass through
  `agent_redact_secrets` and the new `agent_redact_env_assignments`, so an
  environment dump cannot leak `AE_API_KEY`-style values into the model context
  or the session transcript.

### Added
- `url_join_path(base_path, target)` in `std/std/url.ae`: joins a base URL path
  with a request target and keeps a shared leading version segment (`/v1`,
  `/v1beta`, ...) only once.
- `agent_redact_env_assignments(text)` in `std/std/agent_hooks.ae`: masks the
  value of every `NAME=value` line whose name looks like a secret (`KEY`,
  `TOKEN`, `SECRET`, `PASSWORD`, `CREDENTIAL`, `AUTHORIZATION`).
- `tests/run/string_copy_from_vec.ae` pins the string-copy lifetime fix;
  `tests/run/url_join_path.ae` pins the URL join rules.
- `std/std/mcp_agent_client.ae` adds `mcp_agent_call_reconnect`, which retries
  a failed Streamable HTTP `tools/call` at most once through `McpHttpReconnect`.
  A failed attempt consumes one policy attempt (`mcp_http_reconnect_reserve_delay_ms`),
  the retry waits for the policy backoff and reuses the client session, and a
  successful call clears `client.error` and resets the attempt counter;
  `mcp_agent_call` keeps its existing behavior.
- `examples/agent_cli` accepts `AE_TUI_SCREEN=1` for an opt-in full-screen
  transcript: alternate-screen entry/exit, hidden cursor, a bounded
  `agent_tui_transcript` view of user tasks, final model text and tool
  call/result summaries, and a `term_screen` frame with a model status bar
  rendered after each task turn and before the next prompt. Resizes repaint the
  frame; pipe input falls back to the existing prompt/output paths.
- `std/std/agent_tui_transcript.ae` provides a bounded transcript buffer for
  full-screen agent TUIs: `tui_transcript_push` splits newline-delimited text,
  trims to the configured logical-line limit, and `tui_transcript_render`
  returns the newest display-width-safe rows for a `term_screen` frame.
- A `&mut` place borrow of a struct field (`bump(&mut outer.inner)`) now
  reaches a `&mut T` parameter: the address is taken through the field chain,
  the root must be a `var` binding or a `&mut` parameter and stay live for the
  call, and the callee writes through the owner's storage. `&mut` on an owned
  struct vector element (`bump(&mut items[0])`) writes through the vector's
  element storage as well; a mutable slice parameter accepts the same element
  form (`bump(&mut values[0])`), and a fixed array of Copy structs accepts it
  on a `var` array binding. `tests/run/mutable_field_borrow.ae` covers direct,
  nested, parameter, vector-element, slice-element and array-element roots;
  the interpreter reports the shape as unsupported.
- `std/std/agent_tui_prompt.ae` turns a `TuiEditor` into a raw-terminal
  prompt: `tui_prompt_apply`/`tui_prompt_event` classify Enter as submit,
  Ctrl-C/Ctrl-D/Esc as cancel and feed every other key to the grapheme-aware editor;
  `tui_prompt_render` draws the `> ` row. `examples/agent_cli` uses it for
  `AE_TUI=1` task input.
- `std/std/agent_outline_tool.ae` exposes the declaration outline extractor as
  an `AgentTool` (`outline`): it resolves the path under the workspace policy
  and returns `symbols=<n>` plus `L<n> [kind] signature` lines. The CLI
  registers it when `AE_OUTLINE=1`.
- `std/std/agent_check_tool.ae` wraps `ae check --json` as an `AgentTool`:
  it resolves the path under the workspace policy, runs the compiler with a
  timeout and returns `diagnostics=<n>` plus `path:line:col: code message`
  lines. `examples/agent_cli` registers it when `AE_BIN` is set (14 tools).
- `std/std/agent_git_tool.ae` adds a `patch` action returning the full
  `git diff` text, alongside the existing `status`, `diff --stat` and `log`
  inspections; every result is clipped to a `git_tool_new_limited` budget
  (12 KiB by default), and the toolbox passes its configured cap.
- `read_stdin_line() -> ReadResult` is a new builtin: it reads one line without the
  terminator (`\n` or `\r\n`), returns `Ok("")` for an empty line and
  `Err("end of input")` at EOF, so prompt loops can terminate cleanly. The
  interpreter's `read_stdin` now reads the whole stream like the compiled
  backends instead of only the first line. `std/std/io.ae` exposes
  `read_one_line`.
- `std/std/agent_tool_registry.ae` renders tool schemas for every provider:
  `agent_registry_anthropic_json` (`input_schema`), the flat
  `agent_registry_openai_responses_json`, and
  `agent_registry_gemini_tools_json` (one `functionDeclarations` array).
  `agent_runtime.ae`'s `agent_tool_schemas_for` selects the shape by
  `ProviderProtocol`; the CLI, template and Lab 05 use it instead of the
  OpenAI-only renderer.
- `std/std/code_search.ae` adds `code_search_regex_text` and
  `code_search_regex_repo`: `.gitignore`-aware line search with the std
  byte-oriented regex engine. The standard `grep` tool accepts
  `{"regex":true}` to select the regex path over literal matching.
- `std/std/agent_runtime.ae` adds `agent_messages_trim`: keeps the first
  message plus the most recent messages and cuts at the last plain user prompt
  (Anthropic/Gemini tool results are `user` messages and are skipped); when no
  safe boundary exists the list is left unchanged.
- `sleep_ms(ms)` is a new builtin: it blocks the current thread for `ms`
  milliseconds (non-positive values return immediately) and returns the slept
  duration as `i64`; the legacy and pure C backends and the interpreter share
  the contract. Retry/backoff loops no longer need to spin on `now_ms`; `std/std/time.ae`
  exposes the same call as `sleep_millis`.
- `examples/agent_cli` is a complete runnable coding-agent package: the
  13-tool toolbox, approval-gated dispatch with interactive `ask` prompts on
  stdin, resumable JSONL sessions with
  context-window restoration, context-window compaction, bounded protocol
  message lists via
  `agent_messages_trim`, provider-neutral request building, streaming
  text through `write_stdout`, `Retry-After`-aware reopen/backoff through
  `sleep_ms`, optional stdio and Streamable HTTP MCP tool discovery, trace/event JSONL logs,
  `AE_CHAT` commands (`/clear`, `/status`, `/history`, `/compact` for both the
  session file and the context window, `/model <name>`, `/approve`, `/exit`) and
  `AE_TUI` raw-mode input with a model status row above the prompt in one CLI.
  `AE_OAUTH_STORE` selects a refreshable
  OAuth credential loaded through `agent_auth_load`; the CLI refreshes it
  before each model request when it enters the configured skew window, sends
  it with the provider's Bearer header shape, and forces one refresh-and-reopen
  when the provider answers 401. `AE_SYSTEM` replaces the built-in system
  prompt.
- `write_stdout(text)` and `write_stderr(text)` are new builtins: they write
  the text byte for byte without a trailing newline and return the byte count.
  The legacy and pure C backends and the interpreter implement the same
  contract, giving streaming output and terminal control sequences a native
  sink that `print` cannot express. `std/std/io/writer.ae` adds the
  `RawStdout`/`RawStderr` sinks and `std/std/io.ae` adds `write_raw`/`write_err`
  wrappers over the builtins.
- `std/std/agent_runtime.ae` adds `agent_events_text`: joins the text deltas
  in one `ProviderEvent` batch in stream order so a caller can render
  incremental model output as it arrives.
- `std/std/agent_executor.ae` adds approval-gated dispatch:
  `agent_executor_run_approval` and `agent_executor_run_session_approval`
  consult an `ApprovalEngine` before schema-checked tool execution (`deny`
  blocks, `ask` runs only with `allow_ask`), and
  `agent_executor_followup_approval` appends the gated results through the
  protocol-specific message builders.
- `std/std/agent_standard_tools.ae` adds `coding_tool_config_set_checkpoint`:
  write, edit and patch capture each file's original state once before the
  first modification, and the new `undo` tool reports, restores or discards the
  checkpoint; `agent_toolbox.ae` adds `agent_toolbox_config_set_checkpoint`
  and reads `AE_CHECKPOINT`, raising the standard registry to eight tools and
  the toolbox registry to thirteen.
- `std/std/agent_standard_tools.ae` adds a `patch` tool that applies a unified
  diff to a workspace file through `patch_apply_unified` with exact context
  checking, workspace path policy, approval gating and atomic write-back; the
  standard registry now holds seven tools and the toolbox registry twelve.
- `std/std/agent_executor.ae` adds schema-checked dispatch helpers
  `agent_executor_run_checked` and `agent_executor_run_session_checked`.
- `std/std/agent_toolbox.ae` adds `agent_toolbox_config_from_env` reading
  `AE_APPROVE`, `AE_MEMORY`, `AE_PLAN`, `AE_SKILLS`, `AE_MAX_OUTPUT_BYTES` and
  `AE_BASH_TIMEOUT_MS`.
- `std/std/agent_config.ae` adds `agent_config_to_json`/`agent_config_save`,
  and `agent_config_apply_env` now also reads `AE_MAX_TURNS`/`AE_TIMEOUT_MS`.
- `std/std/agent_approval.ae` adds `approval_to_json`/`from_json` and atomic
  `approval_save`/`load`, persisting allow/deny rules across runs.
- `std/std/env_bool.ae` `parse_bool` is now trimmed and case-insensitive
  (`TrUe`, `YES`, `oFf`, `1`/`0`), with `parse_bool_or` returning the fallback
  for unrecognized text.
- `std/std/agent_toolbox.ae` builds a complete 11-tool registry in one call:
  six standard workspace tools plus memory, plan, skills, TODO and read-only
  git tools; `coding_tools_add` lets callers extend an existing registry.
- `std/std/agent_git_tool.ae` exposes read-only git inspection as an
  `AgentTool` (`status` porcelain, `diff --stat`, `log -n 5 --oneline`).
- `std/std/provider.ae` adds `provider_protocol_from_name` accepting canonical
  protocol names and `responses`/`anthropic`/`gemini` aliases.
- `std/std/agent_loop.ae` adds `agent_state_to_json`/`from_json` and atomic
  `agent_state_save`/`load`, preserving budgets, counters and turn history.
- `to_string` now accepts `bool`, returning `"true"`/`"false"` on the
  legacy, pure-MIR and interpreter backends.
- `std/std/tool_policy.ae` now blocks `format`/`del /f /s`/`rd /s /q`/`shutdown`
  and asks for confirmation on `git reset --hard`, `git clean`, `chmod -R 777`
  and curl/wget piped into a shell.
- `std/std/tool_args.ae` validates nested objects recursively, array item
  types and enum membership in addition to required names and top-level types.
- `std/std/agent_todo_tool.ae` exposes TODO/FIXME scanning as an
  `AgentTool`, scanning one workspace file or the gitignore-filtered tree.
- `std/std/agent_skill_tool.ae` exposes a skills directory as an `AgentTool`
  (`list`/`search`/`use`), loading `SKILL.md` instructions on demand.
- `std/std/agent_plan_tool.ae` exposes the persisted plan as an `AgentTool`
  (`new`/`add`/`status`/`show`/`next`/`progress`/`goal`).
- `std/std/agent_standard_tools.ae` adds a `list` tool (gitignore-aware
  workspace listing with an entry cap) alongside read/write/edit/grep/bash.
- `std/std/agent_memory_tool.ae` wraps the memory store as an `AgentTool`
  (`get`/`set`/`delete`/`search`/`render`) with a `memory_tool_new` constructor.
- `std/std/agent_cost.ae` adds input/output token and micro-USD accessors,
  `cost_calls`, `cost_reset` and `cost_merge` for aggregating subagents.
- `std/std/agent_trace.ae` adds `trace_spans_to_jsonl` and atomic
  `trace_save`.
- `std/std/agent_events.ae` adds event count, last sequence, clear and atomic
  JSONL `event_bus_save`.
- Local `var` struct bindings can now be reassigned from another owned
  struct (the source moves), a struct literal, or a call returning a struct;
  use-after-move of the source is still rejected.
- Local `var` vector bindings can now be reassigned from another owned
  vector (the source moves), a vector literal, or a call returning a vector;
  use-after-move of the source is still rejected.
- `std/std/agent_subagent_pool.ae` adds JSON persistence:
  `subagent_pool_to_json`/`from_json` and atomic `save`/`load`, preserving
  tasks, states and recorded results across restarts.
- `std/std/agent_cache.ae` adds capacity, hit/miss counters, non-counting
  `cache_peek`, `cache_remove` and `cache_keys`.
- The standard `bash` tool now applies `policy_check_shell` before execution
  and runs commands with the workspace root as the working directory
  (`cd /d "<root>"` on Windows, `cd "<root>"` elsewhere) instead of inheriting
  the host process directory.
- `std/std/agent_eval.ae` adds `eval_report_to_json` and `eval_report_save`
  for CI artifacts, including per-case pass flags, latency and notes.
- `std/std/agent_context_pack.ae` adds `context_pack_build`: workspace search
  hits expanded to bounded context snippets with file and byte limits.
- `std/std/agent_standard_tools.ae` read tool now accepts optional 1-based
  `start`/`end` line bounds in addition to whole-file reads.
- `std/std/agent_hooks.ae` expands secret redaction to GitHub `gho_`/`ghu_`/
  `ghs_`/`ghr_`/`github_pat_` tokens, Slack `xoxb-`/`xoxp-`, AWS `AKIA`,
  Google `AIza`, Stripe `sk_live_`/`sk_test_` and keeps `agent_clip_output`
  on a UTF-8 boundary.
- `examples/agent_lab/09_toolbox.ae` and the updated lab check add a ninth
  offline lab combining the standard tool registry, memory, checkpoint and
  skill discovery.
- `std/std/agent_file_tree.ae` adds `.gitignore`-aware workspace listings:
  `file_tree_scan`/`file_tree_render` return workspace-relative paths with
  depth/entry limits and a truncation footer.
- `std/std/agent_output.ae` adds `output_store`: writes the full tool output
  under a sanitized label and returns a byte count, bounded preview and the
  `.txt` path for later reads.
- `std/std/agent_config.ae` adds `agent_config_parse_json` and
  `agent_config_load` (JSON or `KEY=VALUE`), plus `provider`/`target` fields
  and `AE_PROVIDER`/`AE_TARGET` environment overrides.
- `std/std/agent_plan.ae` adds JSON persistence: `plan_to_json`,
  `plan_from_json`, `plan_save` (atomic) and `plan_load` (missing/invalid
  files return an empty plan).
- `std/std/agent_diff_apply.ae` adds `patch_apply_unified`: multi-hunk unified
  diff application with exact context/removal verification, insertion hunks,
  bounds/count checks and original content preserved on error.
- `std/std/agent_runtime.ae` adds `agent_request_from_list` and
  `agent_user_message_for`, protocol-selected wrappers over the OpenAI Chat,
  OpenAI Responses, Anthropic and Gemini request/user builders.
- `std/std/agent_standard_tools.ae` provides a ready-made `read`/`write`/
  `edit`/`grep`/`bash` registry: `coding_tool_registry` applies the hardened
  workspace path policy, approval flags, output clipping and command timeouts.
- `std/std/mcp_tool_adapter.ae` registers discovered MCP tools as
  `AgentTool` implementations for both Streamable HTTP and stdio transports;
  each call performs its own initialize handshake and maps `isError` results to
  `error:` strings. `mcp_http_tools_register` and `mcp_stdio_tools_register`
  populate an `AgentToolRegistry` in one step.
- `std/std/agent_diagnostics.ae` adds `diag_parse_json` for the `ae check --json`
  array (`file`, `line`, `column`, `message`, `code`) and `diag_has_code`.
  `DiagnosticItem` now carries the stable error code.
- `std/std/agent_skill_registry.ae` adds disk-backed `SKILL.md` discovery:
  recursive sorted loading with duplicate-name suppression, name lookup,
  query selection across name/description/body, and a budgeted `Skills:`
  prompt block.
- `std/std/agent_executor.ae` adds provider-neutral tool follow-ups:
  `agent_executor_followup_anthropic`, `agent_executor_followup_gemini`,
  `agent_executor_followup_responses` and `agent_executor_followup`
  dispatching by `ProviderProtocol`, all recording results in the session.
- `std/std/tool_policy.ae` adds `policy_resolve_write_path` and
  `policy_check_read_path`: lexical `..` segment checks, root-boundary checks
  (so `/workspace_evil` cannot pass as `/workspace`), workspace-relative
  resolution and symlink-escape rejection through canonical existing ancestors.
- `std/std/agent_checkpoint.ae` adds reversible file checkpoints for coding
  agents: first-capture of original content or absence, restore of originals
  with removal of created files, and discard.
- `std/std/agent_memory.ae` adds `memory_delete` tombstones, relevance-ranked
  `memory_search`, `memory_render`/`memory_prompt` budgeted prompt blocks,
  `memory_compact`, `memory_clear` and an `updated_ms` timestamp on
  `MemoryEntry`.
- `std/std/mcp_stdio_agent.ae` adds a stateful MCP stdio client beside a
  caller-owned `McpClient`: `initialize` negotiation, cached `tools/list`
  discovery, OpenAI/MCP tool arrays, cancellable `tools/call` parsing and
  immediate process-group shutdown. `std/std/mcp.ae` adds `mcp_terminate`
  so a long-lived stdio server can be released without waiting for EOF.
- `std/std/agent_auth.ae` adds `agent_auth_force_refresh` for explicit
  refresh-token rotation even while the access token still looks valid.
- `std/std/provider.ae` adds `provider_http_reopen_credential` to resend the
  original target and payload with a replacement credential.
- `std/std/provider.ae` adds `provider_http_flow_take_step` so callers can
  consume a retry flow step as a plain `ProviderHttpStep`.
- `std/std/tool_args.ae` validates tool-call arguments against the produced
  JSON Schema subset (`required` names and string/integer/number/boolean/
  object/array property types); `agent_registry_call_checked` applies it before
  dispatch.
- `std/std/agent_subagent_pool.ae` adds deterministic subagent scheduling
  state with bounded parallel claims, completion/cancellation transitions and
  JSON handoff result rendering.
- `std/std/agent_executor.ae` dispatches accumulated tool calls through an
  `AgentToolRegistry`, records results in an `AgentSession`, renders JSON
  result arrays and appends OpenAI assistant/tool follow-up messages.
- `std/std/agent_provider_flow.ae` routes authentication failures through
  OAuth refresh and credential reopen while preserving `ProviderRetryPolicy`
  delays and terminal decisions through `AgentProviderFlowState`.
- `std/std/agent_provider.ae` refreshes stored OAuth credentials and reopens a
  failed provider session with the new bearer token, retaining the original
  session when refresh fails.
- `std/net/http_stream.ae` sends a default `User-Agent: ae/1.0` header on
  every request, so APIs that require one (GitHub) work without per-call
  headers.
- `std/std/tool_args.ae` unwraps OpenAI `function.parameters` and MCP
  `inputSchema` wrappers before validating required names and property types.
- `std/std/provider.ae` adds `provider_http_open_at`, a streaming provider
  request against an explicit request target, for OpenAI-compatible gateways
  whose base path already carries a version segment.
- `examples/agent_template/` is a copyable agent package with a minimal
  provider loop and a tool module; `scripts/agent_lab_check.py` also verifies
  the template, and CI runs the whole agent lab on both host systems.
- `scripts/ae-local.ps1` runs the checkout's `ae` with an ASCII build
  directory and `AE_STD`, so packages outside the repository resolve
  `use "std/..."` imports on Windows.
- `docs/agent-lab/` adds an eight-stage Agent development course with runnable
  examples under `examples/agent_lab/`: tool contract, provider streams,
  multi-turn tool loop, real provider connection, a non-interactive coding
  agent with approval, session restore and cost accounting, MCP tool
  discovery plus an `AgentTool` bridge, 429/`Retry-After` reopen handling, and
  bounded subagent scheduling with a worker pool.
  `scripts/agent_lab_check.py` runs the whole set against loopback mocks.
- `std/std/term_record.ae` records terminal input chunks, resize events and
  rendered frames as JSONL, loads them back skipping malformed lines, and
  replays inputs through the shared `KeyStream` and `TuiEditor` for
  deterministic editor and viewport tests.
- `std/std/mcp_agent_client.ae` tracks MCP Streamable HTTP initialization,
  caches discovered `tools/list` descriptors, renders OpenAI/MCP tool arrays
  and parses `tools/call` text and error results with cancellation/deadlines.
- Native plugin ABI v2 adds `ae_plugin_manifest` (exposed through
  `Plugin::manifest()`, with `{"abi":1|2}` synthesized for older plugins) and
  an `ae_plugin_call_v2` dispatcher whose non-zero status is surfaced as a
  plugin call failure.

- `?` error propagation now supports custom error type conversions via
  `TargetError::from(source_err) -> TargetError` (inherent or `From` trait
  impl) across the pure, legacy, and interpreter backends, in addition to the
  built-in `string -> ErrorContext` conversion.
- `std/std/term_event.ae` adds structured terminal events: normalized
  CSI/SS3 and kitty `CSI ... u` keys (including F1–F24 and press/repeat/release
  kinds), Ctrl/Alt/Shift/Super/Hyper/Meta/CapsLock/NumLock flags, SGR/X10 mouse
  events, incremental UTF-8 and bracketed-paste parsing with inline marker
  splitting and a 1 MiB cap, POSIX/Windows resize notifications, and robust
  OSC 52 clipboard decoding. `term_key_stream_flush` resolves trailing
  incomplete input after a read timeout; kitty query/push/pop helpers and a
  polling resize callback are exposed.
- `std/std/json_rpc.ae` adds `jsonrpc_request_str_id` and `jsonrpc_id_text`
  for typed identifiers, plus a bounded `JsonRpcLineDecoder`, stateful
  `JsonRpcInbox` routing and response constructors for numeric, string and
  null ids.
- `std/std/provider.ae` adds provider-neutral streaming request builders and
  incremental SSE normalization for OpenAI Chat Completions, OpenAI Responses,
  Anthropic Messages and Gemini `generateContent`, with normalized text,
  tool-call, usage, completion and error events. `provider_http_open` and
  `provider_http_next` now carry those streams over plain HTTP or TLS with
  native protocol authentication, cancellation, deadlines and non-2xx
  reporting. Bearer OAuth credentials, failure classification,
  `Retry-After`/exponential retry delays and request-preserving
  `provider_http_reopen` are also available.
- `std/std/provider.ae` adds `ProviderRetryPolicy`, failure decisions and the
  non-blocking `provider_http_flow_next`/`provider_http_flow_resume` driver:
  cancellation, attempt limits, total deadlines, `Retry-After` and capped
  exponential backoff are resolved without sleeping inside the library.
- `std/std/mcp_http.ae` adds `McpHttpReconnect`, which reopens a dropped
  Streamable HTTP listen stream while preserving `Mcp-Session-Id` and
  `Last-Event-ID`, with bounded attempts and caller-scheduled backoff.
- `std/std/oauth.ae` adds OpenID discovery parsing, RFC 8628 device grants,
  device-token polling, refresh-token grants, expiry checks and rotated
  refresh-token merging.
- `std/std/oauth_store.ae` adds durable OAuth credential files with a
  cross-process advisory lock, atomic replacement, stable JSON field order,
  and distinct missing/invalid/loaded states.
- `std/core/error_chain.ae` adds a structured `ErrorChain` that keeps the
  root code and message separate from ordered outer context layers, with
  human-readable and JSON formatting for logs and protocol replies.
- `std/std/event_loop.ae` adds a unified non-blocking event loop multiplexing
  timers, TCP/TLS sockets, child process stdout/stderr streams and terminal
  input (`TerminalReady`) with slot reuse, removal, monotonic deadlines and a
  shared `Cancel` token.
- `std/std/mcp_server.ae` adds a stateful MCP JSON-RPC 2.0 line session
  supporting batches, `initialize`, `ping`, `tools/list`, notifications,
  server-initiated requests and response matching for numeric or string ids.
- `std/std/base64.ae` upgrades encoding to linear O(N) byte buffering and adds
  binary `base64_encode_bytes` and `base64_decode_bytes`.
- `std/std/fs_link.ae` adds `is_symlink` alongside `read_link`, `real_path`,
  and `make_symlink`.
- `std/std/fs_atomic.ae` serializes replacement by a cross-process target
  lock, reserves a unique temporary directory, syncs completed data and no
  longer deletes the destination as a failed-rename fallback. File writes and
  appends now flush and sync before success; Windows replacement uses
  write-through `MoveFileExW`.
- `std/std/jsonl.ae` adds newline-delimited JSON session persistence helpers
  (`jsonl_append`, `jsonl_read_valid`, `jsonl_tail`, and atomic
  `jsonl_compact`).
- `std/std/gitignore.ae` adds `gitignore_from_file` and `gitignore_walk_files`
  for repository scanning with file/directory distinctions, escaped markers,
  negation, parent-exclusion semantics, anchoring, `**` and Windows path
  normalization.
- `std/std/term_screen.ae` adds a double-buffered differential terminal
  renderer (`term_screen_new`, `term_screen_set_line`,
  `term_screen_write_wrapped`, `term_screen_diff_ansi`, `term_screen_resize`)
  with grapheme-safe width clamping.
- `std/std/term_editor.ae` adds a grapheme-aware multiline editor with
  insertion, hard line breaks, backspace/delete, horizontal and vertical
  cursor motion, `KeyEvent` handling, viewport scrolling and ANSI cursor
  rendering;
  `std/std/term_select.ae` adds a modal popup selector with wrapping
  navigation, confirm/cancel handling and reverse-video rendering.
- `std/std/syntax_highlight.ae` adds stateful basic highlighting for ae,
  Rust, Python, Shell, JavaScript/TypeScript, JSON and C, including strings,
  numbers, keywords and block comments retained across lines.
  `std/std/markdown_stream.ae` adds an incremental Markdown accumulator with
  stable rerendering and a live cursor frame; fenced code blocks in
  `markdown_render` now use the syntax highlighter.
- `std/std/term_screen.ae` records per-row SGR styles, includes style changes
  in dirty/diff detection, and exposes styled writes plus row text/style
  reads while preserving the original API.
- `std/core/unicode_width.ae` adds grapheme-safe `unicode_truncate_cols` and
  `unicode_wrap_cols` for terminal layout and border alignment, with
  skin-tone modifiers, expanded emoji width, emoji-limited ZWJ clusters,
  grapheme offset/slice helpers, regional-indicator flags, keycaps,
  variation selectors, Indic conjuncts, Prepend characters and Hangul
  L/V/T composition coverage.
- `std/core/unicode_width.ae` is now generated from Unicode 18.0.0 UCD data:
  full `Grapheme_Cluster_Break`, `Extended_Pictographic`,
  `Indic_Conjunct_Break`, `East_Asian_Width` and general-category tables back
  `unicode_grapheme_next`, `unicode_char_width` and the wrap/truncate helpers.
  `tests/run/unicode_uax29_cases.ae` runs the official `GraphemeBreakTest.txt`
  corpus and reports zero mismatches; `scripts/generate_unicode_tables.py`
  regenerates both the tables and the fixture.
- `std/std/agent_session.ae` adds `agent_session_restore_context` to replay
  retained messages into a `ContextWindow` after a restart.
- `std/std/agent_session.ae` adds a resumable JSONL agent session store that
  records user, assistant, tool and event messages, restores transcript,
  turn count, token totals and status after a restart, produces compact
  summaries, and rewrites the file keeping the newest records.
- `std/std/mcp_tools.ae` bridges MCP `tools/list` descriptors to OpenAI
  Function Calling and MCP schema arrays, builds `initialize`, `tools/list`
  and `tools/call` requests, and parses text content and error replies.
- `std/std/agent_auth.ae` loads durable OAuth credentials, refreshes expired
  tokens through the token endpoint, merges rotated refresh tokens, persists
  the result atomically, and renders bearer authorization headers.
- `std/std/agent_tool_registry.ae` adds a dynamic `AgentTool` trait
  registry that rejects duplicate names, renders OpenAI and MCP tool schema
  arrays, and dispatches calls with `error:`-prefixed failure classification.
- `std/std/provider.ae` adds raw message-array request builders for OpenAI
  Chat/Responses, Anthropic Messages and Gemini contents, plus
  `provider_http_open_payload` for sending caller-built streaming payloads.
- `std/std/agent_runtime.ae` adds stream accumulation of provider text, tool
  calls, token usage, stop reasons and errors, plus OpenAI message-list
  builders and `agent_openai_append_tool_round` for multi-turn tool loops.
- `std/std/agent_runtime.ae` also adds Anthropic `tool_use`/`tool_result`,
  Gemini `functionCall`/`functionResponse` and OpenAI Responses
  `function_call`/`function_call_output` message builders, round appenders and
  request helpers.
- `std/std/mcp_http.ae` adds a Model Context Protocol Streamable HTTP client
  with incremental POST and long-lived GET streams, JSON/SSE replies,
  `Mcp-Session-Id`, `Last-Event-ID`, cancellation and monotonic deadlines.
- `std/std/log_file.ae` adds locked JSONL records with validated fields,
  level filtering, size-based rotation and explicit
  `Filtered`/`InvalidFields`/`TooLarge`/`LockFailed`/`RotateFailed`/
  `WriteFailed` results.
- `std/std/time.ae` adds `monotonic_millis`, backed by a monotonic runtime
  clock, for deadlines and cancellation budgets.
- `proc_wait_read`, `Child.wait_stdout`/`wait_stderr`, and `proc_run_cancel`
  wait for child-process stdout or stderr readiness without consuming bytes and
  run commands with timeout and cancellation process-group cleanup; POSIX child
  sessions use a monotonic timeout budget, and the cancellation variants return
  a `CancelWait`.
- `std/std/fs_lock.ae` adds non-blocking `try_lock_shared` alongside
  `lock_shared` and `try_lock_exclusive`; runtime handles now carry
  generations and distinguish open failure, contention and slot exhaustion.
- `std/net/tls.ae` adds `TlsStream.is_open` and `TlsStream.wait_read_cancel`.
- `examples/pi_coding_agent.ae` adds a runnable 7-tool Pi-class Coding Agent
  example (`read`, `write`, `edit`, `grep`, `bash`, `scan`, `diff`) combining
  `Vec[dyn Tool]`, loopback HTTP/1.1 + SSE streaming, `proc_run_cancel`,
  `ContextWindow`, `AgentState`, JSONL session compaction, rotated file logging,
  and `TermScreen` differential rendering.
- `std/std/agent_context.ae`, `std/std/edit_patch.ae`, `std/std/code_search.ae`,
  `std/std/agent_loop.ae`, `std/std/tool_schema.ae`, `std/std/prompt_template.ae`,
  `std/std/agent_memory.ae`, `std/std/agent_plan.ae`, `std/std/tool_policy.ae`,
  `std/std/agent_retry.ae`, `std/std/agent_cost.ae`, `std/std/agent_trace.ae`,
  `std/std/agent_cache.ae`, `std/std/agent_events.ae`, `std/std/agent_config.ae`,
  `std/std/agent_hooks.ae`, `std/std/agent_skills.ae`, `std/std/agent_approval.ae`,
  `std/std/agent_prompt_pack.ae`, `std/std/agent_workspace.ae`,
  `std/std/agent_subagent.ae`, `std/std/agent_eval.ae`,
  `std/std/agent_diff_apply.ae`, `std/std/agent_outline.ae`,
  `std/std/agent_diagnostics.ae`, `std/std/agent_git.ae`,
  `std/std/agent_markdown.ae`, `std/std/agent_chunker.ae`,
  `std/std/agent_ratelimit.ae`, `std/std/agent_summary.ae`,
  `std/std/agent_todo.ae`, `std/std/agent_env_check.ae`,
  `std/std/agent_tool_router.ae`, `std/std/agent_slash.ae`, and
  `std/std/agent_tui_status.ae` add 35 high-level Coding Agent modules.
- `std/alloc/bytes.ae`, `std/net/http_keepalive.ae`, and `std/core/url.ae`
  replace quadratic `slice(out, 0, len(out)) + ...` string-copy loops with
  linear in-place `+=` appends.
- `std/std/io_cancel.ae` and `CancelWait` unify readiness waiting for process
  and TCP sources under `Ready`, `TimedOut`, `Cancelled` and `Closed`, with a
  cancellation token observed in 50 ms slices and monotonic deadlines;
  `io_wait_tls` and the event loop extend the same vocabulary to TLS and
  timers.
- The pure C runtime verifies TLS DNS/IP identities, restores terminal raw
  mode on normal and signal exit, reports POSIX/Windows resize events, bounds
  per-stream child output with backpressure, and implements POSIX process
  groups plus Windows Job Object pipes and ConPTY. POSIX behavior is exercised
  in the corpus; Windows process/PTY/terminal branches are cross-compiled and
  still require native Windows runtime verification.
- Channel `select` wakeups use a generation counter and condition variable,
  while shared boxes and mutex handles use process-exit cleanup registries to
  avoid leaked native objects and handle-identity double close.
- `AE_BACKTRACE=1` prints a native stack trace on direct runtime failure paths
  (`RtlCaptureStackBackTrace` on Windows; POSIX resolves frames through
  `addr2line` to function and `file:line` when debug info is present, falling
  back to module offsets); the pure C runtime also captures worker-thread
  failure frames before their join reports the failure.
- `std/std/plugin.ae` and the `plugin_open`/`plugin_call`/`plugin_close`
  builtins load native shared libraries, invoke an exported
  `const char *entry(const char *input)` function, copy the UTF-8 result into
  an ae string, and unload on `Plugin.close` or `Drop`. The host allows 32
  loaded libraries, caps each result at 16 MiB, and serializes table changes
  so a close cannot unload a library while a call is in flight. On POSIX pure
  C builds each library runs in a re-executed worker process; a crash or a
  call exceeding `AE_PLUGIN_TIMEOUT_MS` terminates only that worker and reports
  at the call site. Windows and legacy builds keep the in-process loader. The
  compiled C backends provide this surface; the interpreter has no native
  loader.
- `dyn Trait` trait objects: `value as dyn Trait`, trait-object parameters,
  returns and `Vec[dyn Trait]` elements, with dynamic dispatch for `self`,
  `&self` and `&mut self` methods on both the legacy and pure backends.
- `std/std/gzip.ae` adds `gzip_encode` and `gzip_encode_bytes`, which build
  RFC 1952 members over fixed-Huffman DEFLATE blocks with a greedy 32 KiB
  LZ77 matcher, so repeated input is compressed rather than emitted literally.
- `std/net/http_pool.ae` adds a caller-owned idle pool over HTTP/1.1
  keep-alive sessions, with host/port/TLS keying, bounded slots, one retry on
  a stale connection, and `http_pool_request` for the full request/body cycle.
- `ae help`, `ae --help` and `ae -h` print the full command list to stdout
  and exit 0; the usage text now lists `ae release` and the help spellings.
- `replace(s, from, to) -> string` and `repeat(s, count) -> string` string builtins.
- `std/core/string_utils` gains `trim_start`, `trim_end`, `split_once` and
  `rsplit_once` helpers.
- `std/core/string_utils` gains `replace_first`, ASCII-only
  `to_upper_ascii`/`to_lower_ascii` and `eq_ignore_ascii_case`/
  `starts_with_ignore_ascii_case`; non-ASCII bytes pass through unchanged.
- `std/core/json` gains `json_text_or`, `json_int_or`, `json_bool_or` and
  `json_float_or`, value-or-default reads for configuration code.
- `std/std/fs` gains `walk_files(root, max_depth)`, a sorted recursive file
  listing that uses `path_join` for portable paths.
- `std/core/utf8` gains `utf8_next_boundary(raw, at)`, the shared
  character-boundary step used by the CSV, JSON and case helpers.
- `std/core/csv` gains `parse(text)` and `format_records`; `split_records`
  now uses the parser, so quoted fields may contain `\r\n`, `\n` or `\r`
  without splitting the record, and rendering round-trips through `parse`.
- `std/core/vec_utils` gains generic `index_of`, `contains_value` and
  `count_value` helpers over borrowed `Vec[T]` values, plus `sum_i64`,
  `min_i64` and `max_i64`.
- `std/core/map_utils` gains `int_or`, `f64_or`, `str_or` and `int_key_or`
  lookups with a caller-supplied default.
- `std/core/string_utils` gains `strip_prefix`, `strip_suffix`, `rfind` and
  `find_from` for prefix/suffix stripping and reverse/offset substring search.
- `std/core/vec_utils` gains `first_or`, `last_or`, `equal`, `reverse`,
  `is_sorted`, `sum_f64`, `average_i64`, `average_f64`, `min_f64`, `max_f64`,
  `arg_min` and `arg_max`; the min/max family now shares one generic ordered
  scan instead of per-type loops.
- `std/core/map_utils` gains `f64_key_or`, `str_key_or`, `has_i64`, `has_f64`,
  `has_str` and `sum_values_i64` (presence queries and a value sum over a
  borrowed map).
- `std/core/string_utils` gains `is_whitespace_only`, `split_whitespace`,
  `collapse_whitespace`, `indent_lines` and `center`; `pad_left`/`pad_right`
  now keep the requested width when `fill` is more than one byte.
- `std/core/vec_utils` gains `last_index_of`, `count_if` (predicate counting,
  takes a closure or function directly), `skip_first` and `subvec` (window
  copies).
- `std/core/string_utils` gains `truncate_chars`, a character-boundary
  truncation with a tail marker counted inside the budget.
- `std/core/vec_utils` gains `position_if`, `any_if` and `all_if` predicate
  queries plus `dedupe` (adjacent-duplicate collapsing) and `chunk[T]`, which
  splits a borrowed vector into owned fixed-size batches.
- `std/core/map_utils` gains `min_value_i64` and `max_value_i64`; the i64
  value sum, min and max now share one map scan.
- `std/core/map_utils` gains `sum_values_f64` and `has_int_key`.
- `abs`, `min`, `max` also accept `i64` arguments and return `i64`.
- `vec[f64]` supports `sort` and `reverse` with a documented total order
  (numbers ascending, NaN last, -0.0 before +0.0).
- `use "std/..."` resolves the standard library through `AE_STD` or the
  compiler's bundled/repository layout, so a standalone package needs no copy
  of the std files.
- `ae new` and `ae init` scaffold `src/test.ae` with a passing test.

### Changed

- `?` now converts `Err(string)` from `Result[T, string]` into
  `Result[T, ErrorContext]` when the enclosing function returns the latter.
  The converted context carries code 0, the original error text as `message`,
  and the current function name as `context` (`Type::method` for an inherent
  impl, `Trait::method` for a trait impl); all other error-type differences
  remain compile errors.
- `lines` treats `\r\n` as one line break and leaves the trailing `\r` out of
  the line, so text files read on Windows split into the same lines as on
  Linux. `split(s, "\n")` still returns the raw bytes when exact endings are
  needed.
- In a package, `ae test <name>` treats a single non-path argument as a test
  filter; a missing `src/test.ae` prints `no test files` and exits 0.
- `ae vet` compile-checks the package test suite (with dev-dependencies)
  instead of ignoring it.
- One-byte `split` and `lines` copy the source text once into their arena
  instead of copying each token/line.

### Fixed
- `policy_check_shell` now collapses whitespace before matching and blocks
  `rm -rf` variants against `/`, `~`, `$HOME`, `%USERPROFILE%` and
  `--no-preserve-root`, closing simple spacing and flag-order bypasses.
- Bounds traps for indexed places now report the source position on the pure
  C backend: `&mut v[i]`, `&mut s[i]` and `&mut record.cells[i]` use the
  expression's line and column instead of `ae:0:0`; `swap`, `insert`,
  `remove_at`, field-vector stores and empty field-vector `pop` keep their
  call-site positions too.
- `tui_transcript_push` treats CRLF as one line ending, and
  `tui_transcript_render` preserves leading blank rows. The full-screen agent
  CLI also records tiny frame sizes so it repaints after shrinking below the
  minimum and growing back to the previous size.
- Agent workspace tools fail closed around symlinks and junctions:
  `gitignore_walk_files` skips entries whose canonical target leaves the root,
  `policy_resolve_write_path` denies paths whose existing prefix cannot be
  canonicalized, and `grep`/`list` no longer expose files outside
  `AE_WORKSPACE` through a symlinked directory. In-workspace symlinks remain
  usable.
- The standard `patch` tool now keeps the target file's trailing newline when
  the source had one and the diff does not declare `\ No newline at end of
  file`, so an ordinary patch no longer strips the final line terminator.
- `patch_apply_unified` no longer aborts on a hunk body line whose first byte
  starts a multi-byte UTF-8 character: tags are read as bytes and a malformed
  line becomes a hunk line count mismatch. A hunk that deletes every source
  line now succeeds with empty content, a patch with no `@@` hunk is rejected
  as empty, and a hunk that moves backwards is rejected instead of silently
  duplicating output.
- Reassigning an owned string whose declaration initializer is a call or
  builtin (`var prompt = env_or(..); ...; prompt = next_prompt;`) stays on
  the resolved body route: the assignment gate admits a bare owned-string
  source for a target the literal-string marks do not name, and the
  lowering's assignment type check remains authoritative.
  `tests/run/string_reassign_from_call.ae` covers function- and
  builtin-initialized targets.
- The standard `write` tool writes through `write_atomic` instead of a plain
  truncating write, so a crash mid-write no longer leaves a truncated
  workspace file.
- `ae build -o <out> --release` now resolves the current package without an
  explicit source path, and the argument dispatch no longer indexes past the
  argument list when `--release` is the only flag; the CLI feature gate covers
  both the built artifact and the usage error.
- Standard modules that defined the same private byte helpers can now be
  imported together: `fmt`/`rational`, `ini`/`toml`, `json`/`toml`,
  `regex`/`string_utils`, `regex`/`syntax_highlight` and `parse`/`regex`
  helpers are module-prefixed.
- `tool_spec_to_schema_json`/`to_mcp_json`/`to_openai_json` now use
  `json_quote` for names and descriptions, so tabs, control bytes and Unicode
  round-trip as valid JSON.
- `trace_span_to_json` now uses `json_quote`, so tabs, carriage returns,
  control bytes and Unicode in span names/details round-trip as valid JSON.
- `summary_clip_line` now truncates on a UTF-8 boundary and returns an empty
  string when a budget cannot hold the `...` marker.
- `agent_clip_output` no longer cuts inside a multi-byte UTF-8 sequence; a
  boundary-safe prefix is returned before the truncation marker.
- `memory_set` now JSON-escapes keys and values through `json_quote`, so
  tabs, carriage returns, control bytes and Unicode round-trip instead of
  producing invalid JSON records.
- `ae doc` headings now show the documented declaration instead of the
  `#[stable]`/`#[unstable]` attribute line that precedes it.
- The Windows SChannel TLS client in the pure C runtime now completes real
  HTTPS sessions: the handshake is fed one TLS record at a time and the final
  record is consumed, `DecryptMessage` reads the `SECBUFFER_DATA` buffer
  instead of the stream header, and `ISC_REQ_CONNECTION` is gone because it
  makes `EncryptMessage` reject the established context; the server chain and
  host name are checked through `CertVerifyCertificateChainPolicy`. The
  `https_client` surface works against public hosts on Windows, including gzip
  and chunked responses.
- Legacy POSIX plugin calls now run in the same isolated worker process as
  the pure C backend, so a crashing or hung plugin terminates only its worker
  with `plugin_call: the isolated worker terminated or timed out`.

- Assigning an owned struct field to another binding or field
  (`dest = source.field`, `dest.field = source.field`) now lowers as a
  partial move: the leaf is copied once, the old destination is released,
  and the source leaf is forfeited so its scope release cannot double-free
  the same bytes. The pure, legacy and interpreter backends share the
  `AssignFromField`/`FieldStore` move state.
- Standard-library discovery now searches `AE_STD`, the importing package's
  own checkout when a manifest anchors it, the install layout discovered
  from the executable, then the working directory as a final fallback. A
  nested build directory can no longer mix an older `_cache` copy into a
  module graph that started from the checkout's `std` tree.
- OAuth token polling now parses the response body before mapping a non-2xx
  status to a transport error, so RFC 8628 `authorization_pending` and
  `slow_down` responses from HTTP 400 endpoints remain visible to callers.
- Pure-C child process reads at EOF or with a zero byte limit no longer pass
  a null data pointer to `memcpy`; Windows Clang builds could previously turn
  that zero-length call into an invalid instruction.
- The Win32 runtime audit now tracks `RtlCaptureStackBackTrace` and the
  terminal-size helpers, keeping self-declared Windows entry points checked
  without requiring the full Windows header.
- JSON-RPC responses with numeric `id` or `error.code` members now read the
  original number lexeme instead of returning the `-1`/`0` fallback.
- `std/core/csv` `split_line`/`format_field` no longer trap on non-ASCII
  text: bytes are copied one UTF-8 character at a time instead of one byte.
- `std/core/json` `escape`/`quote` no longer trap on non-ASCII text; UTF-8
  sequences are copied whole, so JSON containing Unicode composes correctly.
- A closure declared in a function with more than sixteen surrounding
  bindings is no longer rejected with `closure parameter limit exceeded
  (16)`; the cap now counts only the closure's own parameters.
- Statement vector builtins report arity diagnostics (`sort expects 1
  argument(s)`) instead of failing the whole body off the resolved route.
- Reading or storing through a moved vector reports "cannot use 'v' because
  it was moved" instead of an internal CFG-disagreement error.
- `write_file`, `split`, `utf8_prefix` and `pop` trap positions carry the call
  site consistently across both C backends and the interpreter.
- The interpreter's string-slice out-of-bounds message matches the C backends.

## [1.0.2] - 2026-12-02

> Polished patch release. The stable 1.0 surface is unchanged; this release
> finishes the second behavior-preserving architecture pass. No migration is
> needed. See [docs/releases/1.0.2.md](docs/releases/1.0.2.md).

### Changed (internal)

- `lower_value_arguments_with` (460 → 264 lines) delegates the
  vector/array/struct/map borrow checks to `lower_borrowed_argument`.
- `codegen::emit_expr` delegates the large expression arms (binary, string
  concatenation, integer methods, spawn, vector literals/indexing, file reads,
  map increments) to named helpers.

## [1.0.1] - 2026-12-02

> Polished patch release. The stable 1.0 surface is unchanged from `1.0.0`;
> this release carries the internal architecture polish and removes dead
> internal/unstable modules. No migration is needed. See
> [docs/releases/1.0.1.md](docs/releases/1.0.1.md).

### Changed (internal)

- The frontend context, prelude and typed tree are their own modules;
  `frontend/mod.rs` is wiring and entry points.
- The scalar expression lowerer is a small dispatcher with named helpers for
  calls, method calls, index, specialization, field, struct, bracketed and
  atom expressions.
- Remaining behavior-preserving module/helper extraction across the frontend,
  MIR and codegen paths.

### Removed (unstable/internal, outside the 1.0 stable promise)

- `std/core/{option,optional,result,result_combinators}.ae` (dead prelude
  copies), `std/core/random.ae` (duplicate LCG),
  `std/alloc/{vec,string}.ae` (`VecRecord`/`StringRecord` stubs) and
  `std/std/{env_utils,env_var}.ae` (duplicate env-key validators), plus the
  `tests/run/alloc_records.ae` fixture that only exercised the stubs.

## [1.0.0] - 2026-12-02

> Final release. 1.0 freezes the user-visible surface: language syntax and
> semantics, the std public API, `ae.toml`/`ae.lock`, and the CLI contract. The
> maintainer chose to cut 1.0.0 from the tested rc.2 line without extending the
> six-week observation period; the release gates are recorded in
> [docs/releases/1.0.0.md](docs/releases/1.0.0.md).

### Added

- The frozen 1.0 language, standard-library, package-format and CLI surface
  described in the release notes, including editions, nominal `Bytes`, the
  advancing `Iterator` protocol, scalar concurrency families, the MVS
  resolver/offline registry and the hosted clocks/readers.

### Fixed

- `Allocator::allocate` and `allocator_alloc` honor the requested alignment;
  `allocator_free` uses the matching aligned release. `tests/run/allocator_trait.ae`
  exercises align 64.
- `path.is_absolute` requires a drive letter followed by a separator, so
  drive-relative `C:foo` is no longer accepted as absolute.
- `Instant::elapsed_millis` and `instant_elapsed_millis` clamp a backwards
  wall-clock move to zero.
- `std/core/atomic.ae` now wraps the runtime atomic cell handle, so
  `AtomicI64` is actually atomic (the module remains a stability-reviewed
  duplicate of the builtin surface).

### Changed (internal)

- Behavior-preserving architecture pass: the pure C runtime moved to
  `runtime/*.c`, and the package, LSP, emit/intrinsic, CLI-helper and
  interpreter monoliths were split into directory modules. No accepted program,
  stable signature, diagnostic or exit code changes.

## [1.0.0-rc.2] - 2026-12-02

> Release candidate. The six-week 1.0 observation window continues from
> `v1.0.0-rc.1`; this is a non-breaking bug-fix candidate.

### Fixed

- **2026-edition packages can import the standard library on a cold build.**
  Package edition resolution now uses the canonical import path, so an import
  written as `src/../../../../std/core/utf8.ae` no longer inherits the 2026
  package edition and rejects the std module's lowercase internal spellings.
  Regression test `edition_for_ignores_lexical_dotdot_paths`; the downstream
  corpus exercises the cold-build path (`tests/legacy/bytes_roundtrip`,
  `iter_pipeline`).
- **A downstream corpus gate** (`scripts/downstream_corpus.py`) runs the 20
  pinned packages in `tests/legacy` (19 runnable, one library-only) through the
  public CLI and compares stdout with the recorded baseline; it is part of
  `release_check.py` and nightly CI.

## [1.0.0-rc.1] - 2026-12-02

> Release candidate. The `v1.0.0-rc.1` tag exists; the six-week 1.0 observation
> window starts here and has not run.

### Summary — 1.0 language, std, package and CLI surface

- **Language:** core syntax and semantics, generics with trait bounds, traits
  and static dispatch, move semantics and borrow checking, local partial moves
  with per-field drop flags, `unsafe`/`extern "C"`/`#[repr(C)]` FFI, and the
  `0.1`/`0.2`/`2026` editions with `ae fix --migrate`.
- **Standard library:** layered `std/core`, `std/alloc` and hosted `std/std`;
  `Vec[T]`/`Map[K, V]`/`Box[T]`/`Rc[T]`/`Chan[T]`/`Mutex[T]`, the `Bytes`
  surface with validated `String`/`Bytes` conversion, text and formatting
  helpers, files/paths/process/time/stdio, blocking TCP/UDP and HTTP/1.1, and
  the concurrency surface.
- **Package format:** `ae.toml` (edition, path/registry/dev/target
  dependencies), content-addressed `ae.lock`, deterministic MVS resolution,
  offline vendor trees, local-registry `ae publish`, and `ae release
  manifest`/`verify` with SHA-256 fail-closed checks.
- **CLI:** `check`, `build`, `run`, `test`, `fmt`, `vet`, `bench`, `clean`,
  `publish`, `vendor`, `doc`, `lsp`, package commands, `fix --migrate`,
  `cache`, `release` and `version` (including the stable `version --json`
  object); exit codes and `check --json` diagnostics are part of the contract.
- **Compatibility:** ADR-0248 defines what 1.0 freezes and what is explicitly
  not breaking; the six-week observation window remains an open gate.

### Added — language

- **`[dev-dependencies]` is read** (`ae.toml`, S3): test-only dependencies join the package graph for `ae test` and nowhere else. `src/test.ae` may `use "@alias"` a dev-dependency; `src/main.ae` may not, and `ae build`/`ae run` neither link nor resolve it. Only the root package's dev-dependencies are read — a library's own dev-deps never leak into a consumer. Entries follow the same rules as `[dependencies]`, and a conflicting duplicate alias is an error. `spec/manifest.md` documents the rule; test `dev_dependencies_resolve_for_test_only`.
- **A real advancing `Iterator` trait.** `std/core/iter.ae` now declares `pub trait Iterator { fn next(&mut self) -> Option[i64]; }`; `impl Iterator for Range` advances `self.current`, the inherent `next_value`/`remaining`/`collect_remaining` and `range_next`/`range_collect` surface delegates to the same cursor, and `for x in iterator` over a concrete `impl Iterator` (a `Range` or a user-defined struct) lowers to repeated `Iterator::next(&mut iterator)` calls, including over a `&mut T` parameter in a bounded generic body. Fixtures `for_range_trait.ae` and `for_user_iterator.ae` are byte-identical on legacy, `--pure` and `--interp`, and `iterator_trait.ae` pins the bounded-generic dispatch. `dyn Iterator` objects and adapter chaining remain additive 1.x work.
- **Trait methods borrow their receiver.** `trait Stepper { fn next(&mut self) -> Option[i64]; fn peek(&self) -> i64; }` now parses and runs, in an `impl Stepper for Ticker` that reads `self.at`, in a bounded generic body (`fn drain[T: Stepper](source: &mut T)` calling `source.next()`) and on a concrete value (`t.peek()`). `&mut self` writes through to the caller's value, `&self` is a shared read, and both go through the same borrow, alias and move checks as inherent methods. The previous spellings reported `expected identifier` (declaration and impl) and `type '<T>' has no methods` (call site); the positional form `fn area(shape: T)` still works. Fixture `tests/run/trait_receiver.ae`, byte-identical on legacy, release, pure and interp (ADR-0252).
- **`parse_f64(text) -> f64`** — a correctly-rounded decimal float parse, the f64 companion to `parse_int`. Backed by `strtod` in both compiled runtimes and `str::parse` in the interpreter, it agrees with the compiler's own literal parsing on every decimal form (including 16–17 significant digits and large exponents, where the accumulating `std/core/parse.ae::parse_float` drifts). A malformed whole string is a positioned trap (`invalid float literal`), never a silent partial read. Fixtures `tests/run/parse_f64.ae` and `tests/run/parse_f64_trap.ae` pin it on legacy, pure and interp.
- **A self-hosted lexer** (`selfhost/lexer.ae`, M7.2.01): the token scanner written in AE itself, producing the same deterministic dump as `ae emit-tokens`. `scripts/lexer_parity.py` compares the two over the whole baseline corpus (tests/run + examples + std) — 590 files, 0 diverged on legacy, pure and interp.
- **A self-hosted parser** (`selfhost/parser.ae`, M7.2.02): the recursive-descent parser written in AE itself, producing the same normalized syntax tree as `ae emit-ast` — declarations (functions, structs, enums, traits, impls, generics with bounds, attributes, `pub`/`unsafe`/`extern "C"`), every statement form, and the full expression ladder with byte spans. It also reproduces the reference's single `error @ start..end: message` line for rejected sources. `scripts/parser_parity.py` compares the two over the same 590-file corpus — 590 agreed, 0 diverged, 4 rejected identically, on legacy, pure and interp.

- **`match` takes an enum-typed value, not only a variable.** `match parse_int(text) { IntResult::Ok(v) => …, IntResult::Err(e) => … }` works directly: a non-variable subject is materialized into a hidden local that the enclosing block releases, and a `return` inside an arm releases it through the exit path, exactly like a `let` binding. A non-enum subject reports `match needs an enum value as its subject, found i64` instead of a route diagnostic.
- **A deterministic PRNG** (`std/core/rand.ae`): `rng_new` / `rng_next` / `rng_value` / `rng_bounded` / `rng_skip` over a caller-owned 31-bit LCG state (no OS entropy, no allocation, no global state; reproducible from the seed, not cryptographic). The multiplier keeps every intermediate inside `i64`, so checked arithmetic never traps. Fixture `tests/run/rand_helpers.ae` pins the sequence, seed reproducibility, skip-vs-step agreement and the invalid-limit error value across legacy, release, pure and interp.
- **A byte-oriented regex helper** (`std/core/regex.ae`): `is_match` and `find_match` over literals, `.`, `^`/`$` anchors, `*`/`+`/`?`, `\d`/`\w`/`\s` shorthands, escapes and `[...]` classes with negation and ranges. Matching is over UTF-8 bytes (no capture groups, alternation or backreferences); the recursive backtracker needs no compilation step or per-match heap allocations beyond the `*`/`+` run vector. Fixture `tests/run/regex_helpers.ae` is byte-identical on legacy, release, pure and interp.
- **Path helpers** (`std/std/path.ae`): `normalize(path)` collapses `.`/`..` and repeated separators, treats a drive prefix as a root, and emits `/` on every platform; `stem(path)` is the final component without its extension (a leading dot belongs to the name). The path builtins themselves still never normalize.
- **Bare generic calls infer more shapes**: `&vec[T]` (`fn head[T](v: &vec[T])` called as `head(&words)`) and `&map[K, V]` (`fn mlen[K, V](m: &map[K, V])` called as `mlen(&counts)`) join `T`, `&T`, `&mut T`, `&[T]`, `&mut [T]`, `vec[T]` and single-parameter composites. A return-only `T` is now inferred from a typed binding of the same shape (`let x: Option[i64] = none_of();` instantiates `none_of[i64]`, `let v: vec[i64] = empty_vec();`); a mismatched annotation or two type parameters keeps the explicit-type-argument diagnostic.
- **Heap containers through raw slots** (ADR-0245). A `#[repr(C)]`-layout constant for owned values (`c_size_of[string]()` = 24, `c_size_of[vec[i64]]()` / `c_size_of[map[string, i64]]()` = 40) lets an `ae_std_alloc` slot hold any of them; `ptr_write` transfers ownership into the slot, `ptr_drop_in_place` releases it, and the block frees — the raw-pointer form of `Box[T]` / `Vec[T]` / `Map[T]` allocation. Reading through a slot pointer is a **view** (`StrView` for strings, `VectorRef` for vectors): print, comparison, indexing, `len`, and `for` iteration consume the view without copying the owning header, on all three execution routes byte-identically.
- **`Rc[T]` shared ownership** (`std/alloc/rc.ae`). `rc_new`/`rc_clone`/`rc_get`/`rc_count` over an atomic count cell; the generic destructor releases the slot exactly once when the last handle drops. An `Rc` value copies like a handle; the count tracks the live handles.
- **`Box[T]` reads through the raw slot** (`std/alloc/box.ae`): `box_new` allocates and moves any `T` in, `box_free` drops the pointee in place then frees, and `box_slot` hands the raw pointer to an `unsafe` reader.
- **Bare generic calls infer composite parameters** (`box_get(&b)` on a `Box[Point]` infers `box_get[Point]`; enum payloads infer the same way) — explicit type arguments remain valid, and a mismatched composite keeps the write-its-type-arguments diagnostic.
- **An index may follow a call result** (`raw.deref()[0]`, `len(raw.deref())`) — heap views read unbound, byte-identically across the three execution routes.
- **The interpreter answers frame-slot pointer operations**: scalar `ptr_drop_in_place` (reads nothing, returns 0) and `ptr_write` through `&v as *mut T` slots.

- **String helpers** (`std/core/string_utils.ae`): `replace_all`, `repeat`, `pad_left`, `pad_right`, `count_occurrences` over borrowed string views; every result is a fresh owned string.
- **Native UDP** (M4.4). `udp_bind`/`udp_port`/`udp_send_to`/`udp_recv_from`/`udp_recv_timeout` move one datagram at a time over loopback-bound IPv4 sockets (payload ≤ 65507; empty datagrams are legal), with `std/net/udp.ae`'s `UdpSocket` wrapper. The interpreter refuses datagram calls like the TCP ones.
- **Native TCP** (M4.4 first rung). `tcp_listen`/`tcp_port`/`tcp_accept`/`tcp_connect`/`tcp_send`/`tcp_recv`/`tcp_recv_exact`/`tcp_recv_timeout`/`tcp_close` are blocking IPv4 sockets (`tcp_set_nonblocking`/`tcp_wait_read`/`tcp_try_recv` add a readiness loop, `tcp_accept_timeout` bounds a server accept, `tcp_shutdown_write` half-closes the write direction): loopback listeners (port 0 = ephemeral), dotted-quad or resolvable host names (IPv4), owned-string receives (`tcp_recv_exact` reassembles a whole frame across partial reads; `tcp_recv_timeout` publishes Ok(data) or Err("timed out") for one call), and trap-on-error with the call site. Windows loads `ws2_32.dll` by name, so no import library or platform link flag is needed; the interpreter refuses network calls. `std/net/tcp.ae` adds `TcpListener`/`TcpStream` handle wrappers with `Drop`.
- **`map[string, string]`** — the container ladder's string rung. `strmap_new()` builds the map; `m[key] = value` copies both strings into the table's own storage; `map_get` returns the existing `ReadResult` family whose Ok payload is a fresh owned copy (a read stays valid while the map is later mutated); `map_has`/`map_remove`/`keys`/`map_values`/`len` work unchanged; `map_inc` is rejected with a defined message; `&map[string, string]` parameters read and count through the borrow surface. `map_values(m)` lists the stored values in key byte order (a fresh vector; string values are owned copies), so index `i` pairs with `keys(m)[i]`.
- **Vector editing primitives** — `swap(v, i, j)` exchanges two elements in place (any element kind; both indices bounds-checked before the exchange), `insert(v, i, x)` opens a slot at 0..=len and moves the value in under push's ownership rules, and `remove_at(v, i)` releases the removed element exactly once and closes the hole (it returns no value, so a caller cannot alias released storage). `Counter::top(n)` in `std/alloc/map.ae` ranks the n most frequent words with a selection sort over these primitives.

### Added — language

- **`unsafe` blocks and `unsafe fn`** (M2.12, ADR-0207). Dereferencing a raw pointer and calling an `unsafe fn` require an enclosing `unsafe` block; an `unsafe fn` declaration requires a doc comment naming its preconditions. `unsafe fn` bodies do not behave like implicit `unsafe` blocks.
- **Raw pointers** `*const T` / `*mut T`. Cast from a borrow with `&v as *const T` / `&mut v as *mut T`; read with `p.deref()` and write with `ptr_write(p, value)` or `*p = value` inside `unsafe` (the `p.read()`/`p.write()` method spellings are reserved, not implemented). A pointer to an owned stack value is rejected at the cast — its borrow is untracked; heap slots may hold owned values (ADR-0245), whose reads are views.
- **`extern "C"` declarations** — call C symbols at link time (`extern "C" fn abs(v: i64) -> i64;`). Calling a declaration requires `unsafe`. The compiler emits a real C prototype for every declaration, so a foreign symbol works regardless of definition order.
- **`#[no_mangle]` exposures** — C calls ae: `#[no_mangle] extern "C" fn ae_add(a: i64, b: i64) -> i64 { ... }` is emitted as an external symbol; its body is safe ae code.
- **`#[repr(C)]` structs** — fixes field order and C padding rules; required for any struct crossing the FFI boundary by value. Rejected on generic structs and structs with owned fields (owned values live in heap slots instead, ADR-0245). Layout is pinned by the compile-time queries `c_size_of[T]()` and `c_offset_of[T]("field")` — scalar, `#[repr(C)]` struct, enum, `string` (24/8), `vec[E]` and `map[K, V]` (40/8) spellings — evaluated to constants.
- **Channel cancellation** (M4.3.05). `chan_select` ranks a closed arm above an arm that merely holds a value, so closing a dedicated channel cancels a waiting receiver without consuming anything: the pending value stays in the channel for the next receiver, whether it was buffered or parked in a rendezvous send (`spec/concurrency.md` §11).
- **Thread failure propagation** (M4.1.06, ADR-0217). A failure inside a spawned body stops only that thread and is reported by the `wait` that joins it: same `ae:<line>:<column>: <message>` line and exit status 1 as an immediate abort, after the join completed, so siblings joined first finish their work. A failure no one waits for still ends the process at exit.

### Added — tooling

- **`ae emit-ast <file.ae>`** prints the normalized syntax tree the self-hosting ladder diffs against (M7.2.02): one line per node, two spaces of indentation per level, byte spans (`@ start..end`), Rust-variant spellings for expressions, and declaration/statement labels (`decl fn area pub @ 112..252`, `param s @ 127..132`, `binding mutable=0 name=p ty=- @ 270..299`). A rejected source prints the single `error @ start..end: message` line and exits 1, so a self-hosted parser reproduces both the success and the failure shape.

- **`ae fmt [--check] <file.ae|directory>`** formats or checks a file, or recurses every `.ae` file under a directory (hidden directories and `target`/`worktrees`/`_cache` build output are skipped). `--check` reports each file that would change (`would reformat <path>`) and exits 1 if any would, without touching the tree. The check and write forms share the same read/lex/format path, so they cannot disagree.
- **LSP document formatting** (`textDocument/formatting`). The editor action returns one whole-document edit from the same formatter, an empty edit list when the buffer is already formatted, and null when the buffer cannot be lexed.

### Added — diagnostics

- `E0700` — dereferencing a raw pointer outside `unsafe`.
- `E0701` — calling an `unsafe fn` or an `extern "C"` declaration from safe code.
- `E0703` — passing a non-`#[repr(C)]` struct across an `extern "C"` boundary.
- `E0704` — an `unsafe fn` without a doc comment.
- `W0702` — `unnecessary unsafe`: an `unsafe` block containing no unchecked operation (advisory; compilation succeeds).

### Changed — borrow checking (M2.5, ADR-0205)

- **NLL lifetimes**: a persistent view's lifetime now ends at its **last read** instead of the end of scope — whole-variable writes, moves, and `&mut` calls that happen after the view's last use compile; programs rejected under the old block-scoped rule may now be accepted.
- **Field-granular places**: a field write only conflicts with a view of that very field (`p.note = "y";` while `p.name` is viewed is allowed).
- **Views bind once**: a view binding is declare-only — mutable view bindings and view reassignment are rejected at parse time.
- **`&mut` lending calls are release sites**: a call lending a struct mutably releases the viewed bytes of that struct at the call point, decided by the ordered release walk.

### Changed — toolchain

- **`split`/`lines` in the pure C backend use one shared arena.** Token vectors now cost two allocations instead of one malloc+free per token (ADR-49), bringing the `text` workload from 65 ms to 48.9 ms — level with the legacy backend's 49.8 ms, and the no-materialisation `textlazy` control stays tied at ~40.5 ms. Borrowed views point into an arena that is released with the vector; every other string vector keeps its owned elements. Report: `bench/reports/2026-11-29-windows-pure-split-arena.md`.
- **Generated code runs faster.** Checked `i64` arithmetic lowers to `__builtin_add/sub/mul_overflow` (gcc emits `add` + `jo` instead of the portable pre-check), a two-way `bool` branch is an `if` rather than a two-case `switch` (gcc turns the switch into an indirect jump), and program functions carry `__attribute__((used))` so gcc keeps the standalone definition and splits recursion (ADR-0246). On `fib(40)` the release build is ~40% faster than Rust with `-C overflow-checks=on`; other workloads are flat.
- **`ae build` no longer walks the cache on every publish.** A running byte total (`<cache>/total`) replaces the per-publish scan of both cache trees: on a cache with 100k entries a cold build drops from 9.0 s to 0.30 s (the first build after the change pays one bootstrap walk).
- **The interpreter accepts more programs**: `join` over a `&vec[string]` parameter, and `args()` now reports the program's own command line (the source path at index 0, then the arguments after `--`) instead of the compiler's.
- **`ae emit-resolve`** (ADR-0227/0228, R3b + R3c step 1). A resolver pass over the shared grammar AST prints a deterministic name-resolution dump: one def id per item and local, occurrences with the role and target they resolve to, and the resolver's diagnostics. `tests/resolve` snapshots pin the format. The dump includes a classified `types:` section for every declarative type spelling, and `use` headers are followed transitively so imported `pub` items resolve. The resolver also enforces the compiler's writability model at name level (`cannot assign to immutable variable` for rebinds of non-`var` bindings and writes through them, with `&mut` / `*mut` parameters and `&mut self` receivers accepted). Two shared-grammar fixes came out of the wider corpus: `name[expr] {` no longer misreads an indexed value as a generic literal, and an `&&`/`||` condition keeps its no-struct position across infix right operands (`if b > 0 && a > 100 - b {`). The shared declaration grammar now accepts the receiver spellings `self` / `&self` / `&mut self` (with an empty type range), which impl methods need.
- **Frontend reuse cache** (ADR-0177): `build`/`run` store generated C per source-unit set keyed by SHA-256; rebuilding unchanged sources skips lexing, parsing, checking, and code generation entirely.
- **Windows argv encoding**: program arguments are re-derived from the UTF-16 command line, so `args()` yields UTF-8 on every ANSI code page; Chinese and other non-ASCII paths passed on the command line work directly.
- **Runtime traps are uniform**: a trap raised by the MIR interpreter prints the exact runtime format (prefix, position, message), and all four execution modes (interpreter / `-O0` / release tree / release MIR) must trap identically for the same program.

### Fixed

- **Checklist honesty: M5.3.03 is closed on evidence, not bookkeeping.** A four-agent adversarial audit of the open M-items found zero defensible flips and refuted M5.3.03's `[x]`: slice 134's flip was documentation-only, and the cited `ae-query` test is an early-cutoff test whose field assertion compares against an already-mutated baseline — it never shows the original interface fingerprint changing after a public-field edit. Slice 183 reverted the item to `[ ]`; slice 184 adds the dedicated acceptance test `m5_3_03_public_field_change_alters_interface_fingerprint`, which changes `Point`'s public field from the unmodified baseline with the function signature held byte-identical and asserts `assert_ne!(before, after)` — a test that exercises exactly what the item asks, so it is closed again on real evidence. The fingerprint remains an `ae-query` sidecar (ADR-0177's production reuse cache keys on source-unit digests); wiring it into production incremental builds is P6.4, and the ledger records that boundary rather than hiding it.
- **`std/core/bitwise.ae` no longer ships a placeholder.** `BitAnd for i64` used `a * b` as a stand-in "until bitwise lowering", even though the language operators `&`, `|`, `^`, `<<`, `>>` are lowered by both C backends. The i64 impls now call the real operators, and a `BitXor` trait joins `BitAnd`/`BitOr`. `tests/run/bitwise_ops.ae` pins the trait calls, the operators and shifts on all four execution routes; the existing `bitwise_traits.ae` generic-dispatch fixture still passes.
- **`c_size_of[vec[…]]()` follows the runtime layout.** Adding the ADR-49
  `arena` field made `ae_vec` 48 bytes, but the layout query still answered 40,
  so heap-slot fixtures (`heap_vec_offset.ae` and friends) wrote past the
  allocation on Linux (`free(): invalid size`). The query now returns 48/8,
  matching `sizeof(ae_vec)` — the stride `ptr.offset` uses — while `string`
  stays 24/8 and `map` stays 40/8. Verified on Windows and WSL Ubuntu.
- **Drive-letter parents are the same on every host.** `path_parent("C:/a")` answered `C:/` on Windows but `C:` on Linux (the legacy runtime kept the rule under `#ifdef _WIN32`) while the pure runtime and the interpreter had no platform branch. All now return `C:/`, so path text stays byte-identical across platforms and backends. This was the last blocker for the GitHub Test workflow's Linux leg.
- **The interpreter answers what the compiled program answers.** `map_inc` wrote its sum to a scratch copy (every map it built read back 0); a `&mut` map or vector parameter's mutation died with the callee; `remove_at` skipped the removed element's `Drop`; float text used Rust's spelling (`1e308`, `1.23e-4`) instead of the canonical `1e+308` / `0.000123`; file errors carried a prefix and the host's localized text, so `io_error_kind_of` called a missing file Other; `min`/`max` disagreed on the `-0.0`/`0.0` tie; `path_name`/`path_parent` answered `""` for a trailing separator (`a/`) and a bare root. `scripts/interp_parity.py` walks `tests/run` and `examples` (296 programs) and reports no remaining divergence among the programs the interpreter can run.
- **`ae fmt` lexes the full language surface**: attributes (`#[repr(C)]`), pointer types (`*mut T` — no longer split to `* mut`), `extern`/`unsafe`/`as`, and the compound assignments (`+=` — no longer split to `+ =`, which formatted sources into programs that did not compile). Formatting is byte-idempotent on the whole fixture corpus.
- **The pure-MIR C backend compiles under GCC 14**: the `fopen` mode literals travel through per-platform macros (GCC 14 rejects the wide-char form as an incompatible pointer) and `<limits.h>` is included for `LONG_MAX`.
- **`pub #[repr(C)] struct` parses again** — the attribute-order relaxation had regressed the `pub`-first spelling.
- `try_create_dir` in the MIR interpreter creates every missing path level.
- Error-path releases survive a clean walk: the `?` propagate binding revives even when the move walk looks clean (ASan-verified leak fix).
- `extern` prototype parameter names are numbered per index, so multi-parameter prototypes no longer collide.
- `W0702` no longer fires on `unsafe` blocks whose unchecked operation is a call to an `unsafe fn` or an `extern "C"` declaration — the same operations E0701 legalizes. Previously the block was reported as decoration on any cold-cache build; warm frontend-cache hits masked it.
- Ten pre-existing compiler warnings eliminated (`PtrStore` unused parameters, dead fields, unnecessary `pub(super)`).
