# Architecture Decision Records

The active decision set for the 1.0 language surface:

| ADR | Decision |
|---|---|
| [0243](0243-pure-borrowck-authority.md) | Pure-MIR borrow checking authority |
| [0244](0244-string-bytes-and-utf8-boundaries.md) | String/bytes and UTF-8 boundaries |
| [0245](0245-owned-pointees-through-heap-pointers.md) | Owned pointees through heap pointers |
| [0246](0246-generated-functions-are-used.md) | Generated functions are used |
| [0247](0247-linux-epoll-readiness.md) | Linux epoll readiness |
| [0248](0248-1.0-scope-and-compatibility.md) | 1.0 scope and compatibility promise |
| [0249](0249-closure-storage-fn-traits.md) | Closure storage and `Fn` traits |
| [0250](0250-partial-moves-per-field-drop-flags.md) | Partial moves and per-field drop flags |
| [0251](0251-nominal-bytes-newtype.md) | `Bytes` is a nominal struct over `Vec[u8]` |
| [0252](0252-trait-methods-borrow-their-receiver.md) | Trait methods borrow their receiver |
| [0263](0263-trait-objects.md) | Trait objects (`dyn Trait`) |
| [0264](0264-error-propagation-conversion.md) | `?` converts compatible error types |
| [0265](0265-mcp-streamable-http.md) | Incremental MCP Streamable HTTP transport |
| [0266](0266-terminal-events.md) | Structured terminal events |
| [0267](0267-io-cancellation.md) | Unified cancellable I/O waits |
| [0268](0268-native-plugin-host.md) | Native plugin host |
| [0269](0269-runtime-portability-and-recovery.md) | Runtime portability, ownership and recovery |
| [0270](0270-bidirectional-json-rpc-and-event-loop.md) | Bidirectional JSON-RPC, MCP sessions and cooperative event loop |
| [0271](0271-durable-files-and-jsonl-logging.md) | Durable replacement, repository matching and JSONL logging |
| [0272](0272-provider-protocol-normalization.md) | Provider request builders and normalized streaming events |
| [0273](0273-provider-oauth-and-retry.md) | Provider OAuth, failure classification and retry context |

Older decision records are historical and archived outside the repository
(`process-archive/history/adr-20261201/`). New decisions should be a small
number of current ADRs, not a chronological pile: when an ADR is superseded,
move it to the archive and update this index.
