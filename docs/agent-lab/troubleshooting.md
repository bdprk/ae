# Agent 故障排查

按现象查表。每条包含可观测点与处理方式。

## Provider 请求

**`LAB04_HTTP=401`**

凭据缺失、过期或格式不对。OpenAI 兼容端点用 `Authorization: Bearer <key>`；Anthropic 用 `x-api-key`；Gemini 用 `x-goog-api-key`，这些由 `provider_http_auth` 按 `ProviderProtocol` 生成。检查实际发出的 header，而不是只看环境变量。

**`LAB04_HTTP=403`**

密钥有效但无权访问该模型或地区。换模型、换端点，或确认账号已开通该模型。Anthropic 的 403 也可能是缺少 `anthropic-version` header；`provider_http_auth` 已经附带。

**`LAB04_HTTP=404` / `405`**

路径不对。`provider_request_target` 只给协议默认路径；网关带版本前缀时用 `AE_TARGET` 覆盖，并以 `provider_http_open_at` 发送。用 `curl -X POST <完整 URL>` 对比状态码。

**`LAB04_HTTP=429`**

限流。`provider_http_retryable` 与 `provider_http_retry_delay_ms` 会读取 `Retry-After` 并给出等待毫秒数。不要立即重试；按返回的延迟等待。

**`provider error: ...`**

流内错误事件。打印 `agent_accumulator_error` 与 `provider_event_error`。常见来源是模型名不存在、请求体过大、SSE 被中间层改写。

**请求成功但没有文本**

模型只返回了工具调用。检查 `agent_accumulator_call_count`；若有调用，执行工具并继续下一轮。

**文本是乱码或事件缺失**

`AE_PROVIDER` 与端点协议不一致。OpenAI 兼容端点必须用 `openai-chat`；Anthropic 的 SSE 事件名与 OpenAI 不同，混用会导致事件被丢弃。

## Agent 循环

**循环不终止**

三种原因：模型持续产生工具调用、工具持续失败、预算判断没有生效。依次检查 `agent_accumulator_has_calls`、`agent_state_new` 的 `max_turns` 与 `max_consecutive_errors`、以及循环外的硬上限。

**工具结果模型看不到**

只写了 `AgentSession`，没有写 `AgentMessageList`。工具回合后必须同时调用 `agent_messages_add_assistant_tool_calls` 与 `agent_messages_add_tool_result`（或直接用 `agent_executor_followup_openai`）。

**`error: missing required argument: name`**

工具 schema 的 `required` 与模型参数不一致。`agent_tool_schema` 必须返回参数对象本身；返回 OpenAI 包装对象会让 `tool_args_validate` 看不到 `properties`。

**工具返回成功但结果被判定失败**

`agent_registry_call` 把以 `error:` 开头的文本视为失败。成功文本不要以这个前缀开头。

**上下文溢出或压缩后丢失系统提示词**

`context_window_push` 的系统消息必须 `pinned=true`；`context_window_compact` 保留 pinned 消息。单条工具结果先 `clip` 再入窗。

## 会话与恢复

**`agent_session_resume` 返回 `status=missing`**

路径不存在。会话文件相对路径以进程工作目录为基准，切换目录后会找不到；使用绝对路径或统一工作区。

**会话 JSONL 有坏行**

`agent_session_open` 会跳过无法解析的行，但坏行会永久留在文件中。恢复前备份，修复后重写。写入一律走 `agent_session_append_*`，不要手写字符串拼接。

**恢复后模型不知道之前做了什么**

`agent_session_resume` 只恢复审计记录。把 `agent_session_summary` 的结果写进新任务的 prompt，模型才看得到历史。

## 网络与 TLS

**`tls_connect: handshake failed`**

Windows 上检查系统证书与 TLS 版本；`SCHANNEL_CRED` 已启用 TLS 1.2/1.3 与强加密。Linux 上检查 `libssl.so.3` 是否可加载。企业代理环境下 `tls_dial` 只建立直连，需要代理时先确认网络路径。

**`tls_connect: certificate verification failed (0x800B0109)`**

服务器证书链不受信任。检查系统根证书、证书是否过期、主机名是否与证书 SAN 匹配（0x800B010F 表示名称不匹配）。企业自签 CA 需要先安装到系统信任存储。

**`tls_send: encryption failed (0x80090308)`**

旧版运行时的 SChannel 上下文标志问题，已在 1.0.2 的运行时修复。重新构建 `ae`，确认使用的是新二进制。

**`tcp_connect failed (status 0)`**

域名解析或连接失败。`tls_dial` 只解析 IPv4；确认主机名解析结果包含 IPv4 地址。GitHub 等站点在部分网络下会间歇性重置，重试或换网络。

**读取大响应时卡住**

`http_stream_next` 按块读取，SSE 场景用 `provider_http_next` 的超时参数；不要依赖单次 `recv` 拿到完整响应。大文件用 `Bytes` 接口而不是字符串。

## 工具与子进程

**`proc_run_cancel` 一直不返回**

命令没有退出或输出超过缓冲。设置 `timeout_ms`，并在工具层 `clip` 输出。需要长期运行的进程用 `proc_start` 与 `proc_read_timeout`。

**`bash` 工具在 Windows 上找不到命令**

`run_command` 使用 `cmd.exe` 语义；`grep`/`ls` 等 POSIX 命令不可用。跨平台工具应检测平台或调用可执行文件。

**写入被拒绝**

`tool_policy.policy_check_write_path` 拒绝 `..` 与工作区外路径。检查 `AE_WORKSPACE` 与实际路径前缀是否一致（大小写、斜杠方向）。

## 构建与运行

**Windows 链接失败：`cannot find ... .o`**

仓库路径含非 ASCII 字符时 MinGW 链接器找不到目标文件。把 `CARGO_TARGET_DIR` 指向纯 ASCII 路径，或使用 `scripts/ae-local.ps1`。

**`cannot open .../std/std/...`**

在仓库外运行包时没有设置 `AE_STD`。把它指向仓库的 `std/` 目录。

**`ae run` 报 `C compiler failed`**

`AE_CC` 指向的编译器不可用或不是 C11。`gcc --version` 应显示 11 以上。
