# Standard-library API review (S4.3)

> Status audit as of 2026-12-02. The stable surface is deliberately small:
> **26 of 167 std files**. `stable 1.0` means the module is inside the
> ADR-0248 compatibility promise; `unstable` means usable but able to change
> before 1.0; `internal` means not a user-facing surface; `delete/deprecate`
> means the module should leave the tree before 1.0 or shortly after.

## 1. Scope and method

- Inventory: every `pub fn`/`struct`/`enum`/`trait` across `std/**/*.ae`
  (167 files: `alloc` 11, `core` 124, `net` 3, `std` 29; 8,300+ lines;
  650+ public functions including inherent methods, 85 structs, 20 enums,
  19 traits). `std/alloc/bridge.ae` has no ordinary public item; its two
  `pub extern "C"` allocator declarations are plumbing.
- Layering: `python scripts/std_layering.py` reports `std layering holds`.
- Coverage: import graph plus fixture roots in `tests/run/*.ae` and
  `examples/*.ae`, followed transitively through std imports. Counts are
  module-level imports, not per-function assertions.
- Context: `spec/stdlib.md`, `docs/stabilization/breaking-changes.md`,
  ADR-0248 (1.0 scope), ADR-0244 (String/Bytes), ADR-0245 (owned pointees),
  `docs/stabilization/intrinsic-decisions.md`, and the S4 section of
  `ae-1.0-roadmap.md`.

## 2. Inventory summary

- **Status split:** 26 `stable 1.0`, 26 `unstable`, 114 `internal`, 1
  `delete/deprecate`.
- **No fixture coverage:** the dead `Option`/`Result` copies were removed in
  the 1.0.1 cleanup; the batch-only core imports are tracked by SA-12.
- **Coverage is shallow:** 104 of the 120 `core` modules are imported only by
  `batch_core_*` smoke fixtures (a handful of asserts per four-module batch),
  and 143 modules in total have exactly one importing fixture. Only the
  stable modules have focused fixtures (`fs_module_surface.ae`,
  `reader_cursor.ae`, `time_module_surface.ae`, `bytes_string_split.ae`,
  `allocator_trait.ae`, `path_module_surface.ae`, `process_module_surface.ae`,
  `env_module_surface.ae`, `chan_bool.ae`/`chan_f64.ae`, `mutex_generic.ae`,
  `arc_generic.ae`, ...).
- **Duplicate/dead families:** the 1.0.1 cleanup removed the prelude
  `Option`/`Result` copies, the `VecRecord`/`StringRecord` stubs, the duplicate
  LCG (`random.ae`) and the duplicate env validators
  (`env_utils.ae`/`env_var.ae`). The remaining formatting/fake-I/O/path
  families are listed below.
- **Annotation status:** `selfhost/parser.ae` (`p_attribute`) now parses
  `#[stable]`, `#[unstable]`, and `#[deprecated]`, and the 21 owned stable 1.0
  modules are annotated with `#[stable]` (SA-1).

## 3. Module status

Status values: `stable 1.0`, `unstable`, `internal`, `delete/deprecate`.

### 3.1 `std/alloc` (11 files)

| Module | Public surface | Status | Notes |
|---|---|---|---|
| `std/alloc/allocator.ae` | `Allocator`, `SystemAllocator`, `system_allocator`, `allocator_alloc`, `allocator_free`, `allocator_allocate`, `allocator_deallocate` | stable 1.0 | B9. `align` is honored by the aligned bridge (SA-5); raw `allocator_alloc/free` still duplicate the generic trait entry points (1.x consolidation). |
| `std/alloc/bytes.ae` | `bytes_new`, `bytes_from_text`, `bytes_from_i64_vec`, `bytes_length`, `bytes_is_empty`, `bytes_byte_at`, `bytes_slice`, `bytes_is_utf8`, `bytes_as_text`, `bytes_to_string` | stable 1.0 | B5. `Bytes` is a nominal `pub struct Bytes { data: Vec[u8] }`, distinct from both `String` and `Vec[u8]`; the `data` field is an implementation detail. |
| `std/alloc/box.ae` | `Box[T]`, `box_new`, `box_get`, `box_slot`, `box_take`, `box_free` | unstable | **Implicit `Drop` landed (2026-12-04):** the box releases the pointee and slot at scope exit; `box_take`/`box_free` are explicit early-release primitives and leave the box empty. **Ordinary and recursive structs allocate (2026-12-04):** `c_size_of`/`c_align_of` answer the compilation's natural layout for a non-`repr(C)` struct, through owned fields, enum payloads, and a drop struct's liveness flag, so `Box[Point]`/`Box[Node]`/`Box[D]` work. **`box_get` is Copy-only (soundness):** a shallow copy of an owned payload would double-release; owned payloads read through an unsafe `box_slot(&b).deref()` view or move out with `box_take`. Owned read-back (`box_get` returning `&T`) remains the deref-view/P3.4 work. |
| `std/alloc/rc.ae` | `Rc[T]`, `rc_new`, `rc_clone`, `rc_get`, `rc_count`, `rc_slot` | unstable | Last drop drops the pointee in place before freeing the slot; raw `rc_slot` is not a stable shape. |
| `std/alloc/set.ae` | `Set[T]`, `SetElement`, `set_new`, `set_insert`, `set_contains`, `set_remove`, `set_len`, `set_is_empty`, `set_values` | stable 1.0 | S4.2. Maps only key on `string`; `SetElement` covers `string` and `i64`; mutation is value-threaded. |
| `std/alloc/deque.ae` | `deque_new`, `deque_push_back`, `deque_push_front`, `deque_pop_back`, `deque_pop_front`, `deque_len`, `deque_is_empty` | stable 1.0 | S4.2. The deque value is a `Vec[T]`; mutation is value-threaded and pop discards the removed element. |
| `std/alloc/map.ae` | `Counter` with `new/bump/add/count/total/top/words` | unstable | A word-frequency convenience, not a `Map[K,V]` API. Rename or move under a text/statistics module. |
| `std/alloc/default.ae` | `Reset` trait | unstable | Trait belongs in `core`; incomplete (i64/bool/string only). |
| `std/alloc/fmt.ae` | `Display` trait | unstable | Trait belongs in `std::fmt`; i64/bool only. |
| `std/alloc/heap.ae` | `AllocHeader`, `alloc_header_create`, `alloc_is_aligned`, `alloc_payload_size` | internal | Header arithmetic model; not a user allocation API. |
| `std/alloc/bridge.ae` | `ae_std_alloc`, `ae_std_free` externs | internal | Runtime bridge shared by `box.ae`/`rc.ae`. |

### 3.2 `std/core` (124 files)

| Module | Public surface | Status | Notes |
|---|---|---|---|
| `std/core/iter.ae` | `Iterator`, `Range`, `next_value`, `remaining`, `collect_remaining`, `range_next`, `range_collect`, `vec_map`, `vec_filter`, `vec_take`, `iter_map`, `iter_filter`, `iter_take`, `iter_map_str`, `iter_filter_str`, `Indexed`, `IndexedStr`, `iter_enumerate`, `iter_enumerate_str`, `iter_fold`, `iter_fold_str`, `iter_collect`, `iter_zip`, `iter_zip_str`, `iter_chain` | stable 1.0 | B6. `Iterator::next(&mut self) -> Option[i64]` is the advancing protocol; `for` over a concrete impl desugars to it, with the inherent `next_value` fallback kept. Adapter traits/objects stay 1.x. |
| `std/core/time.ae` | `Duration`, `duration_from_secs`, `duration_from_millis`, `duration_as_secs`, `duration_subsec_nanos`, `duration_as_millis`, `duration_is_zero`, `duration_add`, `duration_sub` | stable 1.0 | B10. Checked integer arithmetic traps on overflow (see §4). |
| `std/core/utf8.ae` | `is_utf8_continuation_byte`, `utf8_sequence_length`, `is_utf8`, `utf8_error_offset` | stable 1.0 | ADR-0244 validation contract; reused by `bytes_is_utf8`. |
| `std/core/parse.ae` | `parse_float`, `parse_float_or` | stable 1.0 | README text helper; whole-string parse, error result. |
| `std/core/ini.ae` | `parse`, `lookup`, `int_or`, `bool_or`, `text_or` | stable 1.0 | README text helper; flat `section.key` map contract. |
| `std/core/fmt.ae` | `align_right`, `align_left`, `zero_pad`, `two_digits`, `format_radix`, `format_hex`, `format_octal`, `format_binary`, `format_fixed`, `format_thousands`, `format_percent` | unstable | Conflicts with `std/std/fmt.ae` (negative radix: sign+magnitude here, two's complement there). Merge first (SA-7). |
| `std/core/string_utils.ae` | `replace_all`, `repeat`, `pad_left`, `pad_right`, `count_occurrences` | unstable | `pad_left`/`pad_right` duplicate `std/std/fmt.ae` and measure `width` in repeats, not bytes. Merge. |
| `std/core/csv.ae` | `split_line`, `format_field`, `join_line`, `split_records` | unstable | CSV is an official-extension candidate per roadmap S4.2, not 1.0 std. |
| `std/core/json.ae` | `validate`, `escape`, `quote`, `field`, `object`, `array`, `number` | unstable | JSON writing/validation is an extension candidate; path queries remain the builtin `json_get` family. |
| `std/core/regex.ae` | `is_match`, `find_match` | unstable | Regex is an official-extension candidate per roadmap S4.2. |
| `std/core/rand.ae` | `rng_new`, `rng_next`, `rng_value`, `rng_bounded`, `rng_skip` | unstable | Utility PRNG, not cryptographic; keep this implementation (the duplicate `random.ae` was deleted in 1.0.1). |
| `std/core/error.ae` | `Error` trait, `CustomError` | unstable | Stub: only `code()`, no `context()`/source chain; do not freeze (SA-15). |
| `std/core/timefmt.ae` | `format_date`, `format_clock`, `format_datetime`, `format_iso`, `format_duration` | unstable | Calendar formatting helper built over `std/core/fmt.ae`; no 1.0 promise. |
| `std/core/url.ae` | `Url`, `UrlResult`, `parse_url`, `url_is_valid`, `percent_encode`, `percent_decode`, `url_query_get` | unstable | Roadmap §5.2 pure RFC 3986 URL parser, percent-codec, and query lookup; no alloc/OS dependency. |
| `std/core/semver.ae` | `SemVer`, `semver_parse`, `semver_is_valid`, `semver_compare`, `semver_satisfies_caret`, `semver_format` | unstable | Pure Semantic Versioning 2.0.0 parser, comparator, and caret matcher; no alloc/OS dependency. |
| `std/core/stats.ae` | `stats_sum`, `stats_mean`, `stats_min`, `stats_max`, `stats_variance`, `stats_stddev`, `stats_median` | unstable | Pure descriptive statistics over `&Vec[f64]`; no alloc/OS dependency. |
| `std/core/glob.ae` | `glob_match`, `glob_filter` | unstable | Pure linear-bounded glob pattern matcher (`*`, `?`, `[...]`, `[!...]`) and list filter; no alloc/OS dependency. |
| `std/core/uuid.ae` | `Uuid`, `uuid_nil`, `uuid_from_parts`, `uuid_from_raw`, `uuid_is_nil`, `uuid_parse`, `uuid_is_valid`, `uuid_format`, `uuid_version`, `uuid_eq` | unstable | Pure 128-bit UUID representation, canonical `8-4-4-4-12` parser, formatter, and version inspector; no alloc/OS dependency. |
| `std/core/atomic.ae` | `AtomicI64`, `atomic_new`, `atomic_load_relaxed`, `atomic_store_relaxed`, `atomic_add_relaxed` | delete/deprecate | **Actually atomic** after the 2026-12-02 fix: the value wraps the `atomic`/`cell_*` handle, so it is thread-safe. It remains a duplicate of the builtin surface (SA-4). |
| `std/core/arena.ae`, `std/core/arena_budget.ae`, `std/core/arena_freelist.ae`, `std/core/arena_guard.ae`, `std/core/arena_layout.ae`, `std/core/arena_mark.ae`, `std/core/arena_recycle.ae`, `std/core/arena_slab.ae`, `std/core/alignment_mask.ae`, `std/core/bit_reader.ae`, `std/core/bloom.ae`, `std/core/buffer.ae`, `std/core/builder_cap.ae`, `std/core/bump_alloc.ae`, `std/core/byte_tag.ae`, `std/core/cow_state.ae`, `std/core/fixed_point.ae`, `std/core/io_adapter.ae`, `std/core/pool_alloc.ae`, `std/core/queue.ae`, `std/core/rc_header.ae`, `std/core/ref.ae`, `std/core/ring.ae`, `std/core/slot_map.ae`, `std/core/stack.ae`, `std/core/uninit_guard.ae` | Arena/allocator/layout state models; `std/core/io_adapter.ae` is a fake I/O completion model | internal | Prototype implementation helpers; none is a user-facing 1.0 API. Consolidate `std/core/io_adapter.ae` with `std/std/test/fake_io.ae` (SA-16). |
| `std/core/base64.ae`, `std/core/checksum.ae`, `std/core/chunk_wire.ae`, `std/core/crc.ae`, `std/core/crc16.ae`, `std/core/crc8.ae`, `std/core/fnv1a.ae`, `std/core/hash_chain.ae`, `std/core/hash_combine.ae`, `std/core/hash_mask.ae`, `std/core/hash_tombstone.ae`, `std/core/hex.ae`, `std/core/hex_printer.ae`, `std/core/int_formatter.ae`, `std/core/leb128_decode.ae`, `std/core/load_factor.ae`, `std/core/murmur3.ae`, `std/core/probe.ae`, `std/core/radix.ae`, `std/core/varint.ae`, `std/core/varint_zigzag.ae` | Hash/checksum/encoding primitives | internal | Implementation details for hash tables, wire framing and printers; not part of the std promise. |
| `std/core/ascii.ae`, `std/core/ascii_case.ae`, `std/core/ascii_table.ae`, `std/core/char_escape.ae`, `std/core/char_predicate.ae`, `std/core/cursor.ae`, `std/core/escape.ae`, `std/core/interval.ae`, `std/core/list.ae`, `std/core/search.ae`, `std/core/slice.ae`, `std/core/sliding_window.ae`, `std/core/sort.ae`, `std/core/strview.ae`, `std/core/tuple.ae` | Text/collection primitives (`std/core/search.ae`/`std/core/sort.ae` are fixed 8-element helpers) | internal | Prototype helpers; consolidate the three ASCII tables and the two sort/search helpers. |
| `std/core/bitwise.ae`, `std/core/cell.ae`, `std/core/clone.ae`, `std/core/cmp.ae`, `std/core/convert.ae`, `std/core/hash.ae`, `std/core/num.ae`, `std/core/ops.ae`, `std/core/order.ae`, `std/core/sync.ae` | Language-trait prototypes (`BitAnd`, `Cell`, `Clone`, `PartialEq`, `IntoI64`, `Hash`, `SignedMagnitude`, `Plus`, `Ordering`, `Send`/`Sync`) | internal | The compiler's own trait set is authoritative; these files are a partial mirror, not a stable std surface. |
| `std/core/backoff.ae`, `std/core/clock_ticks.ae`, `std/core/clz_ctz.ae`, `std/core/color.ae`, `std/core/counter.ae`, `std/core/endian.ae`, `std/core/endian_safe.ae`, `std/core/exponential_decay.ae`, `std/core/flags.ae`, `std/core/header.ae`, `std/core/ip.ae`, `std/core/log.ae`, `std/core/math.ae`, `std/core/maybe.ae`, `std/core/metric.ae`, `std/core/mime.ae`, `std/core/path_parser.ae`, `std/core/path_utils.ae`, `std/core/percentile.ae`, `std/core/priority.ae`, `std/core/saturating.ae`, `std/core/state.ae`, `std/core/status.ae`, `std/core/stream.ae`, `std/core/stream_chunk.ae`, `std/core/throttle.ae`, `std/core/uri.ae`, `std/core/version.ae`, `std/core/wrapping_math.ae` | System/web/telemetry/arithmetic helpers | internal | Prototype helpers; `std/core/clock_ticks.ae` duplicates `Duration`, `endian*.ae`/`path_parser.ae`/`path_utils.ae` duplicate other modules' rules, `std/core/math.ae` duplicates builtins. |
| `std/core/simd_compare.ae`, `std/core/simd_dot.ae`, `std/core/simd_lane.ae`, `std/core/simd_shuffle.ae` | Four-lane scalar SIMD state models | internal | Conceptual scalar models, not hardware SIMD; no stable contract. |

### 3.3 `std/net` (3 files)

| Module | Public surface | Status | Notes |
|---|---|---|---|
| `std/net/tcp.ae` | `TcpListener`, `TcpStream`, `tcp_bind`, `tcp_dial`, `tcp_accept_one`, `tcp_stream_of`; methods `port`, `wait_read`, `recv_queued`, `set_nonblocking`, `close`, `send`, `recv`, `recv_timeout`, `recv_exact`, `try_recv` | stable 1.0 | M4.4 native blocking TCP; every OS failure traps except the `*_timeout`/`try_recv` result forms. Constructors are free functions while operations are methods (naming note). |
| `std/net/udp.ae` | `UdpSocket`, `udp_socket`; methods `port`, `send_to`, `recv`, `recv_timeout`, `close` | stable 1.0 | M4.4; same trap/result split as TCP. `close` reuses `tcp_close` by design. |
| `std/net/http.ae` | `HttpResponse`, `HttpRequest`, `header`, `request_header`, `read_response`, `decode_chunked`, `request`, `get`, `post`, `read_request`, `respond`, `accept_request` | unstable | Roadmap S4.2 puts HTTP in official extension packages, not 1.0 std; README advertises it. Decide before freeze (SA-13). |

### 3.4 `std/std` (29 files)

| Module | Public surface | Status | Notes |
|---|---|---|---|
| `std/std/fs.ae` | `ByteReadResult`, `read_text`, `write_text`, `append_text`, `copy`, `rename`, `remove`, `mkdir`, `rmdir`, `list`, `info`, `exists`, `is_dir`, `child`, `name`, `parent`, `write_text_in`, `read_bytes`, `read_bytes_value`, `read_to_string`, `read` | stable 1.0 | B5/B10. Three byte-read spellings and two result families; pick one (SA-8). `io_error_kind_of` is imported but never called. |
| `std/std/path.ae` | `is_absolute`, `last_separator`, `extension_offset`, `extension`, `without_extension`, `with_extension`, `components`, `stem`, `normalize` | stable 1.0 | P4.3; path algebra over byte strings. `is_absolute` requires a drive letter followed by a separator, so drive-relative `C:foo` is rejected (SA-17). |
| `std/std/process.ae` | `argv`, `exit_with`, `launch`, `launch_plain` | stable 1.0 | P4.3; `exit_with` terminates without running destructors (documented). |
| `std/std/env.ae` | `env_get`, `env_or`, `program_args`, `current_dir`, `change_dir` | stable 1.0 | S4.2/SA-11; thin pass-throughs over `env`/`args`/`cwd`/`set_cwd`. The builtin spellings are reserved, hence the hosted names. No `env_set` (the runtime has no setter); `program_args` and `process.argv` are two spellings of the same `args` builtin (1.x consolidation). The interpreter spells a missing-variable error differently; the wrapper passes the backend's text through. |
| `std/std/io.ae` | `read_all`, `write_line`, `write_number`, `write_bool`, `lines_of`, `split_of`, `token_count` | stable 1.0 | P4.3 text I/O; `token_count` materializes the split despite its comment (SA-14). |
| `std/std/io/reader.ae` | `ByteReader`, `reader_new`, `min_i64`, `reader_read`, `reader_read_line`, `reader_eof`, methods `read`, `read_line`, `eof`, `reader_read_all`, `buf_reader_new`, `buf_reader_read_all` | stable 1.0 | B10. Three surfaces (free functions, methods, `buf_reader_*` aliases) for one state machine; `min_i64` is an exported helper (SA-10). |
| `std/std/io/file_reader.ae` | `FileByteReader`, `file_reader_new`, `file_reader_read`, `file_reader_try_read` | stable 1.0 | B10 file cursor; `file_reader_read` traps on I/O failure, `file_reader_try_read` is the recoverable form. |
| `std/std/io/writer.ae` | `Write`, `Stdout`, `RawStdout`, `RawStderr`, `FileWriter`, `write_string`, `buf_writer_new`, `buf_writer_write`, `buf_writer_len`, `buf_writer_is_empty`, `buf_writer_flush` | stable 1.0 | S4.2 `Write` trait and file-backed `BufWriter`; `RawStdout`/`RawStderr` write exact bytes without a newline through `write_stdout`/`write_stderr`. |
| `std/std/time.ae` | `Instant`, `SystemTime`, `now_seconds`, `now_millis`, `millis_per_second`, `epoch_millis`, `instant_now`, `elapsed_millis`, `elapsed_seconds`, `instant_elapsed_millis`, `system_time_now`, `system_time_unix_millis`, `system_time_unix_seconds`, `system_time_elapsed_millis` | stable 1.0 | B10. `Instant` uses the wall clock and clamps a backwards move to zero (SA-9); `epoch_millis`/`instant_elapsed_millis` duplicates remain 1.x consolidation. |
| `std/std/sync/arc.ae` | `arc_new`, `arc_new_bool`, `arc_new_f64`, `arc_get_i64`, `arc_get_bool`, `arc_get_f64` | stable 1.0 | B7; scalar payloads only, process-lifetime shared boxes. |
| `std/std/sync/chan.ae` | `chan_bool_new`, `chan_bool_send`, `chan_bool_recv`, `chan_f64_new`, `chan_f64_send`, `chan_f64_recv` | stable 1.0 | B7; f64 crosses as exact bits. |
| `std/std/sync/mutex.ae` | `Mutex[T]`, `mutex_i64_new`, `mutex_bool_new`, `mutex_f64_new`, `mutex_i64_get`, `mutex_i64_set`, `mutex_bool_get`, `mutex_bool_set`, `mutex_f64_get`, `mutex_f64_set` | stable 1.0 | B7; scalar payloads only. |
| `std/std/sync/once.ae` | `Once`, `once_new`, `once_call`, `once_is_done` | stable 1.0 | S4.2; one process-lifetime shared state word plus the OS mutex. |
| `std/std/task/executor.ae` | `executor_new`, `executor_run` | stable 1.0 | Wraps the frozen `exec_*` scheduler primitive (`intrinsic-decisions.md`). |
| `std/std/task/pool.ae` | `worker_pool_new`, `worker_pool_join` | stable 1.0 | Wraps the frozen `pool_*` scheduler primitive. |
| `std/std/fmt.ae` | `hex_i64`, `hex_i64_upper`, `bin_i64`, `oct_i64`, `pad_left`, `pad_right`, `grouped_i64` | unstable | Duplicates `core/fmt.ae` with different negative-number semantics; `pad_left/_right` multi-byte fill width fixed (2026-12-02). Merge (SA-7). |
| `std/std/io_error_kind.ae` | `IoErrorKind`, `io_error_kind_code`, `io_error_is_recoverable`, `io_error_kind_of` | unstable | Good classifier, but no stable API consumes it; wire into `fs` results first (SA-8). |
| `std/std/sync/cancel.ae` | `cancel_new`, `cancel_trigger`, `cancel_complete`, `cancel_is_set` | unstable | Migration-era replacement for the removed `cancel_*` builtins; roadmap S4.4 targets `cancel_*` for deprecation. |
| `std/std/task/timer.ae` | `Timer`, `timer_new`, `timer_ready`, `timer_cancel` | unstable | Migration-era replacement for the removed `timer_*` builtins; timers over caller-supplied clock values. |
| `std/std/exit_code.ae` | `ExitStatus`, `exit_status_code`, `exit_status_is_success` | unstable | Standalone enum not tied to `process.launch`'s `CommandResult`; fold into process or drop. |
| `std/std/log.ae` | `LogLevel`, `log_level_name`, `log_enabled`, `log_format`, `log_debug`, `log_info`, `log_warn`, `log_error` | unstable | Roadmap §5.2 structured leveled logger with explicit `min_level` filtering. |
| `std/std/cli_args.ae` | `ParsedArgs`, `parse_args`, `has_flag`, `get_option`, `get_option_or`, `positional_count`, `positional_at` | unstable | Roadmap §5.2 CLI argument parser for flags, `--key=value` options, and positionals. |
| `std/std/io_mode.ae`, `std/std/io_seek.ae`, `std/std/pipe_state.ae`, `std/std/socket.ae` | `OpenOptions`, `SeekFrom`, `PipeChannelState`, `SocketAddrV4` helpers | internal | Prototype option/seek/pipe/socket value types with no hosted implementation behind them. |
| `std/std/sync/bits.ae` | `f64_to_bits`, `bits_to_f64`, extern bit moves | internal | Transport used by `chan.ae`/`mutex.ae`; not a user-facing API. |
| `std/std/test/fake_clock.ae`, `std/std/test/fake_io.ae` | `fake_clock_*`, `IoReq`, `BytePipe`, `CompletionSource`, `RetentionOracle` and helpers | internal | Test scaffolding. `std/std/test/fake_io.ae` duplicates `std/core/io_adapter.ae` (SA-16). |

## 4. Naming, borrow, error and panic notes for the stable modules

### Naming

- Stable functions are snake_case and public types PascalCase; no violations
  were found in the stable set. Module files are lower_snake_case.
- One concept, several spellings exists in the stable set and should be
  resolved before the API is signed: `std::time.epoch_millis` vs `now_millis`,
  `std::time.instant_elapsed_millis` vs `Instant::elapsed_millis`,
  `std::fs.read` vs `read_bytes` vs `read_bytes_value`,
  `std::io.reader_*` vs `ByteReader::*` vs `buf_reader_*`, and
  `std::process.argv` vs `std::env.program_args` (both wrap the `args`
  builtin).
- Constructors are free functions (`tcp_bind`, `tcp_dial`, `udp_socket`,
  `reader_new`, `file_reader_new`, `instant_now`) while operations are
  methods. Keeping that split is acceptable, but it must be uniform: either
  `TcpListener.bind` exists or free functions are documented as the canonical
  form.
- `std::io.reader.min_i64` is a public helper that belongs in a private
  module; `std::fs.child` is a wrapper name for `path_join` and must stay
  distinct from the string-vector `join`.

### Borrowing and ownership

- Stable read APIs borrow their inputs (`&string`, `&Bytes`); stable write and
  conversion APIs return owned values (`ReadResult`, `WriteResult`, `Bytes`,
  `string`). `bytes_from_text(text: string)` and `bytes_to_string(value: Bytes)`
  consume their argument; `bytes_as_text(&Bytes)` and `bytes_slice(&Bytes, ...)`
  borrow and copy.
- `ByteReader::read(&mut self)`, `read_line(&mut self)` and `eof(&self)` keep
  the advancing state behind an exclusive borrow; `FileByteReader` is the same
  shape. `Instant` and `Duration` are Copy values; passing them by value is
  intentional and costs no allocation.
- `TcpListener`/`TcpStream`/`UdpSocket` own their OS handle and close it in
  `Drop`; `close(&mut self)` zeroes the handle first, so an explicit close
  followed by drop is a no-op. Copying a handle value would double-close, so
  these types must stay non-Copy.
- `std::process.launch` consumes the argument vector; `argv` returns an owned
  vector. `std::fs` returns owned data and borrowed paths only.

### Errors

- Stable modules return the preset result families (`ReadResult`,
  `WriteResult`, `StatusResult`, `DirResult`, `FileResult`, `BytesResult`,
  `CommandResult`, `FloatResult`, `IntResult`), not `Result[T, E]`. The 1.0
  promise must freeze those family names as the public aliases (F1);
  unifying their internal representation is 1.x work and must not rename a
  pattern.
- `std::fs` has two byte-error families: the builtin `BytesResult` from
  `read_bytes` and the std `ByteReadResult` from `read`/`read_bytes_value`.
  One canonical family is needed (SA-8).
- OS messages are user-visible: `std::fs` returns the runtime's text
  unchanged (ADR-0244). `io_error_kind_of` is the intended classifier but is
  not wired into any result (SA-8).
- `std::env.env_get` returns the `env` builtin's `ReadResult` unchanged:
  missing and empty-name errors keep the runtime's text, and an existing but
  empty variable is `Ok("")`. The interpreter currently spells the
  missing-variable error differently; this is an existing interpreter
  divergence, not a wrapper rewrite.
- `std::process.launch` reports a non-zero child exit as `Ok(status)`; the
  caller must inspect the status. `exit_with` is not an error path; it
  terminates the process.

### Panics and traps

- `bytes_byte_at(value, index)` and `bytes_slice(value, start, end)` trap on
  an out-of-bounds index (normal vector bounds checking). Document the valid
  range; a `try_` form is not part of 1.0.
- `allocator_alloc` aborts on allocation failure and currently ignores
  `align`; `allocator_free` accepts null. See SA-5.
- `Duration` arithmetic uses checked integer operations: `duration_add`,
  `duration_sub` and `duration_as_millis` trap on i64 overflow. `Instant`
  uses the wall clock, so `elapsed_millis` can be negative if the clock
  moves backwards despite the comment (SA-9).
- `std::net.tcp`/`udp` trap on OS failure; `recv_timeout`, `try_recv` and
  `tcp_recv_timeout` are the recoverable forms. `tcp_accept_one` and
  `tcp_dial` have no result form.
- `FileByteReader.file_reader_read` traps on I/O failure and invalid counts;
  `file_reader_try_read` is the recoverable form.
- `std::fmt.pad_left/_right` and `core/string_utils.pad_left/_right` count
  `width` in repetitions of `fill`; `std::fmt.pad_left/_right` now divide
  `(width - len(text))` by `len(fill)` so multi-byte fills do not overshoot
  `width` (SA-7), while `core/string_utils.pad_left/_right` and merging the
  formatting modules remain open. Only `core/fmt.align_*` pads with a single
  byte. Both formatting modules remain unstable until unified (SA-7).
- `std::path` helpers assume UTF-8 strings and scan bytes; no trap on valid
  UTF-8, but `is_absolute("C:foo")` misclassifies drive-relative paths
  (SA-17).

## 5. Follow-ups

| Id | Priority | Owner | Action |
|---|---|---|---|
| SA-1 | P1 | S4.4 | **Fixed (2026-12-02).** `selfhost/parser.ae` (`p_attribute`) parses `#[stable]`/`#[unstable]`/`#[deprecated]`, `#[stable]` is applied to the 21 owned stable 1.0 modules (178 top-level public items), and `scripts/parser_parity.py` stays green. |
| SA-2 | P1 | S4.1 | **Fixed (2026-12-02).** The four dead `Option`/`Result` copies were deleted; `Option`/`Result` remain compiler prelude types. |
| SA-3 | P1 | S4.1 | **Fixed (2026-12-02).** `VecRecord`/`StringRecord` and `tests/run/alloc_records.ae` were deleted; the builtin `Vec[T]`/`string` surface is the replacement. |
| SA-4 | P1 | S4.1 | **Partially fixed (2026-12-02).** `std/core/atomic.ae` now wraps the `atomic`/`cell_*` handle, so `AtomicI64` is actually atomic; `std/core/random.ae` and the duplicate env validators were deleted. `atomic.ae` remains a delete/deprecate duplicate. |
| SA-5 | P1 | S4.5 | **Fixed (2026-12-02).** `allocator_alloc` and `SystemAllocator::allocate` route through `ae_std_alloc_aligned`, which rounds the request up to a power of two and stores the base pointer in a header; `allocator_free`/`deallocate` use the matching `ae_std_free_aligned`. `tests/run/allocator_trait.ae` exercises align 64. The raw free functions still duplicate the generic entry points (1.x consolidation). |
| SA-6 | P1 | S4.5 | **Partially fixed (2026-12-04).** `Rc`'s last drop releases the pointee; `Box` has an implicit `Drop` (generic inherent drop glue, `empty` flag for `box_take`/`box_free`), so a box releases at scope exit without a manual call (`tests/run/box_auto_drop.ae`). `c_size_of`/`c_align_of` answer the natural layout through owned fields and enum payloads, so `Box[Node]` with a recursive `Option[Box[Node]]` field constructs and releases (`tests/run/box_recursive_node.ae`); `box_get` is Copy-only (a shallow owned copy would double-release). Owned read-back remains the deref-view/P3.4 work; `Box`/`Rc` stay unstable until it lands. |
| SA-7 | P1 | S4.3 | **Partially fixed (2026-12-02).** `std/std/fmt.ae` `pad_left`/`pad_right` now compute `(width - len(text)) / len(fill)` repeats so multi-byte ASCII and UTF-8 fills do not overshoot `width` (`tests/run/fmt_width_fix.ae`). Merging `core/fmt.ae`, `std/std/fmt.ae`, and `core/string_utils.ae` and unifying the negative-radix rule remain open. |
| SA-8 | P1 | S4.3 | One `std::fs` byte-read spelling and one result family; wire `io_error_kind_of`; document `read_to_string` as the UTF-8-checked form. |
| SA-9 | P1 | S4.3 | **Partially fixed (2026-12-02).** `Instant::elapsed_millis` and `instant_elapsed_millis` clamp a backwards wall-clock move to zero, matching the non-negative fixture contract. A monotonic source and deleting the duplicate `epoch_millis`/`instant_elapsed_millis` spellings remain 1.x consolidation. |
| SA-10 | P1 | S4.4 | `std::io::reader`: make methods canonical, deprecate the `reader_*`/`buf_reader_*` free functions, and make `BufReader` a real type alias or drop the name. |
| SA-11 | P1 | S4.2 | **Fixed (2026-12-02).** `env_utils.ae`/`env_var.ae` were deleted; `std/std/env.ae` owns the hosted environment surface. The `process.argv`/`env.program_args` spelling consolidation remains 1.x. |
| SA-12 | P1 | S4.5 | Replace the 104 `batch_core_*`-only smoke imports with per-module fixtures or delete the modules; the S4 gate requires every public module under `ae test`. |
| SA-13 | P2 | S4.4 | Decide HTTP's home: official extension per roadmap S4.2 or std; update README (`std/std/net` is not implemented) and mark `http.ae` accordingly. |
| SA-14 | P2 | S4.3 | `std::io.token_count`: implement a counting scan or correct the comment; it currently calls `split`. |
| SA-15 | P2 | 1.x | Complete `std::error::Error` with `context()`/source or delete the stub; move `Reset`/`Display` to their proper layers. |
| SA-16 | P2 | S4.1 | Keep one fake-I/O model: `std/core/io_adapter.ae` vs `std/std/test/fake_io.ae`. |
| SA-17 | P2 | S4.5 | **Fixed (2026-12-02).** `path.is_absolute` now requires a drive letter followed by a separator, so `C:foo` is not absolute; `tests/run/path_module_surface.ae` pins `C:\work`, `C:foo` and `1:foo`. |
| SA-18 | P2 | S4.4 | **Blocked by snapshot stderr assertions (2026-12-02).** Adding `#[unstable]` to the 6 extension-candidate modules (`std/net/http.ae`, `std/core/url.ae`, `std/std/log.ae`, `std/std/cli_args.ae`, `std/core/csv.ae`, `std/core/json.ae`) emits `ae: warning: '...' is unstable` on stderr, failing `run_snapshots` for `cli_args_module.ae`, `csv_helpers.ae`, `http_client.ae`, `http_server.ae`, `json_helpers.ae`, `log_module.ae`, and `url_module.ae` (none can carry `#[unstable]` on public functions without updating those `.stderr` expectations). |

Status 2026-12-02: SA-1/SA-2/SA-3/SA-5/SA-11/SA-17 are fixed and SA-4/SA-6/SA-9
are partially fixed. The 1.0.1 cleanup deleted the dead `Option`/`Result`
copies, `VecRecord`/`StringRecord`, the duplicate LCG and the duplicate env
validators. The remaining SA entries are API-shape/cleanup or unstable-module
work; none removes or breaks a stable 1.0 item. SA-8/SA-10 are
canonical-spelling decisions, SA-6/SA-7 cover the unstable
`Box`/`Rc`/formatting surface, and SA-4/SA-12 are internal or test
cleanup.

## 6. Outside the 1.0 promise

- `selfhost/compiler/**` (the self-hosting compiler records) and the
  self-hosted parser are engineering validation, not user-visible std; the
  roadmap's S4.1 move already took them out of `std/`.
- `emit-*` inspection dumps are unstable debugging aids; their text is not a
  compatibility surface (roadmap S3 4.3).
- All `internal` modules above are implementation details. They may be
  imported today, but no stability promise attaches to their names,
  signatures or behavior; they may move, merge or disappear.
- `unstable` modules are usable but may change before 1.0; in particular
  `std/net/http.ae`, `std/core/{csv,json,regex}.ae`, `std/std/{fmt,io_error_kind}.ae`,
  `std/std/sync/cancel.ae`, `std/std/task/timer.ae`, `std/std/exit_code.ae`
  and the `Box`/`Rc` wrappers. Moving them to official extension packages
  or completing their missing work is a 1.x path unless SA-5/SA-6/SA-7
  promote them before the freeze.
- `Bytes` is the nominal byte-buffer struct in 1.0 (ADR-0251). `String` is
  frozen as the text spelling of `string`; a separately named validated-string
  type, if ever added, is additive 1.x work and cannot change `String`.
- Test scaffolding (`std/std/test/fake_*`, `std/core/io_adapter.ae`) is not a
  public testing framework in 1.0.
