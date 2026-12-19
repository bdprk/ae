//! Builtin intrinsic dispatch: one module per builtin family.
//!
//! The dispatch match below routes a name to its family module; each family
//! module owns the emission of its own intrinsics.

mod dyn_obj;
mod io;
mod map;
mod math;
mod os;
mod plugin;
mod ptr;
mod string;
mod sync;
mod vec;

use std::collections::BTreeMap;

use ae_mir::{Body, Operand, Place};
use ae_ty::DefId;

use crate::CodegenError;
use crate::types::ModuleTypes;

/// Emit a builtin intrinsic call (`print`, `exit`) that the pure C backend
/// provides itself. Unknown intrinsics fail closed with a named error, so an
/// unsupported builtin never turns into a link error.
pub(super) struct IntrinsicCall<'a> {
    pub(super) body: &'a Body,
    pub(super) name: &'a str,
    pub(super) args: &'a [Operand],
    pub(super) arg_exprs: &'a [String],
    pub(super) destination: &'a Place,
    pub(super) target: Option<ae_mir::BasicBlockId>,
    pub(super) def_map: &'a BTreeMap<DefId, String>,
    pub(super) span: Option<ae_span::Span>,
}

pub(super) fn emit_intrinsic(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let name = call.name;
    match name {
        "to_f64_checked" | "to_i64" | "parse_f64" | "parse_int" | "wrapping_add"
        | "wrapping_sub" | "wrapping_mul" | "wrapping_neg" | "saturating_add"
        | "saturating_sub" | "saturating_mul" | "checked_add" | "checked_sub" | "checked_mul"
        | "checked_div" | "checked_rem" | "checked_neg" | "sqrt" | "floor" | "ceil" | "round"
        | "exp" | "log" | "sin" | "cos" | "abs" | "pow" | "atan2" | "min" | "max"
        | "array_index" | "int_abs" | "int_min" | "int_max" => math::emit(call, types, out),
        "str_concat" | "str_eq" | "str_ne" | "string_view" | "slice" | "slice_view"
        | "to_string" | "float_to_string" | "join" | "starts_with" | "ends_with" | "contains"
        | "find" | "count_lines_with" | "tokens" | "reset_tokens" | "advance_tokens"
        | "tokens_current" | "split" | "lines" | "utf8_len" | "utf8_prefix" | "trim"
        | "replace" | "repeat" => string::emit(call, types, out),
        "vec_new" | "strvec_new" | "f64vec_new" | "vec_push" | "vec_pop" | "vec_insert"
        | "vec_remove_at" | "vec_check" | "vec_store" | "vec_take_elem" | "vec_index"
        | "vec_index_of" | "slice_of" | "slice_index" | "slice_range" | "slice_store" | "bytes"
        | "sort" | "reverse" | "sort_field" | "reverse_field" | "sort_strings"
        | "reverse_strings" | "swap" | "swap_strings" => vec::emit(call, types, out),
        "map_new" | "f64map_new" | "strmap_new" | "map_put" | "map_get" | "map_has"
        | "map_remove" | "map_inc" | "keys" | "map_keys" | "map_values" => {
            map::emit(call, types, out)
        }
        "print" | "exit" | "args" | "read_file" | "read_file_bytes" | "read_stdin" | "read_stdin_line"
        | "write_file" | "write_stdout" | "write_stderr" | "sleep_ms" | "path_join" | "path_name" | "path_parent" | "path_exists"
        | "path_is_dir" | "list_dir" | "file_info" | "run_command" | "json_get" | "json_int"
        | "json_len" | "json_bool" | "json_has" | "append_file" | "copy_file" | "rename_path"
        | "remove_file" | "remove_dir" | "create_dir" | "set_cwd" | "read_link" | "real_path"
        | "symlink" => io::emit(call, types, out),
        "tcp_listen"
        | "tcp_accept"
        | "tcp_connect"
        | "tcp_send"
        | "tcp_recv"
        | "tcp_recv_exact"
        | "tcp_recv_timeout"
        | "tcp_accept_timeout"
        | "tcp_set_nonblocking"
        | "tcp_wait_read"
        | "tcp_try_recv"
        | "tcp_shutdown_write"
        | "tcp_close"
        | "tcp_port"
        | "tcp_recv_queued"
        | "tls_connect"
        | "tls_send"
        | "tls_recv"
        | "tls_close"
        | "term_raw_on"
        | "term_raw_off"
        | "term_read_key"
        | "term_cols"
        | "term_rows"
        | "proc_spawn"
        | "proc_spawn_pty"
        | "proc_pty_resize"
        | "proc_read"
        | "proc_write"
        | "proc_wait"
        | "proc_kill"
        | "proc_close"
        | "lock_file"
        | "unlock_file"
        | "udp_bind"
        | "udp_port"
        | "udp_send_to"
        | "udp_recv_from"
        | "udp_recv_timeout"
        | "now_s"
        | "now_ms"
        | "env"
        | "cwd" => os::emit(call, types, out),
        "atomic_new" | "atomic_load" | "atomic_add" | "atomic_cas" | "atomic_store"
        | "chan_new" | "chan_send" | "chan_try_send" | "chan_recv" | "chan_close"
        | "chan_select" | "shared_new" | "shared_get" | "shared_set" | "mutex_new"
        | "mutex_lock" | "exec_new" | "exec_run" | "task_yield" | "task_spawn" | "scope_spawn"
        | "pool_spawn" | "scope_new" | "pool_new" | "pool_join" | "thread_spawn"
        | "thread_wait" => sync::emit(call, types, out),
        "ptr_offset" | "byte_offset" | "ptr_cast" | "ptr_cast_mut" | "ptr_null" | "ptr_is_null"
        | "ptr_drop_in_place" | "ptr_write" => ptr::emit(call, types, out),
        "plugin_open" | "plugin_call" | "plugin_close" => plugin::emit(call, types, out),
        "dyn_cast" | "dyn_call" => dyn_obj::emit(call, types, out),
        other => Err(CodegenError::UnsupportedFeature {
            body_name: call.body.name.clone(),
            detail: format!("intrinsic '{other}' is not supported by the pure C backend yet"),
        }),
    }
}
