//! The prelude: reserved builtin names, the math table and the
//! `Option`/`Result`/preset-result families registered before user source.

use std::collections::HashMap;

use super::{
    EnumDef, FloatTy, GenericEnum, Generics, IntTy, PRELUDE_I64_VEC_ELEM_ID,
    PRELUDE_STR_VEC_ELEM_ID, Payload, StructDef, Type,
};

pub(super) const PRELUDE: &str = "<prelude>";
// The prelude payload structs (FileInfo, CommandOutput) occupy the first
// struct ids and do not count against the generic-instantiation budget.
pub(super) const PRELUDE_STRUCT_COUNT: usize = 2;
// Cap on enum layouts per program, prelude and instantiations included. Each
// layout is a tag enum plus one struct per payload variant, so an unbounded
// instantiation count is a real code-size hazard (ADR-21).
pub(super) const MAX_ENUM_TYPES: usize = 256;
pub(super) const MAX_STRUCT_TYPES: usize = 256;

// Built-in names are reserved so their semantics stay unambiguous.
// `pub` is reserved too: it is only meaningful before a top-level item.
pub(super) const RESERVED: &[&str] = &[
    "len",
    "push",
    "pop",
    "vec",
    "read_file",
    "read_file_bytes",
    "try_read_file_bytes",
    "write_file",
    "write_stdout",
    "write_stderr",
    "sleep_ms",
    "bytes",
    "contains",
    "slice",
    "split",
    "args",
    "join",
    "slice_view",
    "lines",
    "count_lines_with",
    "try_read_file",
    "try_write_file",
    "parse_int",
    "parse_f64",
    "to_string",
    "try_list_dir",
    "path_exists",
    "path_is_dir",
    "path_join",
    "path_name",
    "path_parent",
    "tcp_listen",
    "tcp_accept",
    "tcp_connect",
    "tcp_send",
    "tcp_recv",
    "tcp_recv_exact",
    "tcp_recv_timeout",
    "tcp_set_nonblocking",
    "tcp_wait_read",
    "tcp_try_recv",
    "tcp_accept_timeout",
    "tcp_shutdown_write",
    "udp_bind",
    "udp_port",
    "udp_send_to",
    "udp_recv_from",
    "udp_recv_timeout",
    "tcp_close",
    "tcp_port",
    "tcp_recv_queued",
    "tls_connect",
    "tls_send",
    "tls_recv",
    "tls_close",
    "term_raw_on",
    "term_raw_off",
    "term_read_key",
    "term_cols",
    "term_rows",
    "proc_spawn",
    "proc_spawn_pty",
    "proc_pty_resize",
    "proc_read",
    "proc_write",
    "proc_wait",
    "proc_kill",
    "proc_close",
    "plugin_open",
    "plugin_call",
    "plugin_close",
    "lock_file",
    "unlock_file",
    "try_file_info",
    "try_copy_file",
    "try_rename_path",
    "try_remove_file",
    "try_create_dir",
    "try_remove_dir",
    "try_read_link",
    "try_real_path",
    "try_symlink",
    "map_new",
    "f64map_new",
    "strmap_new",
    "imap_new",
    "istrmap_new",
    "imapf_new",
    "map_put",
    "map_get",
    "map_has",
    "map_remove",
    "map_inc",
    "keys",
    "map_values",
    "utf8_len",
    "utf8_prefix",
    "pub",
    "replace",
    "repeat",
    "trim",
    "starts_with",
    "ends_with",
    "find",
    "sort",
    "reverse",
    "swap",
    "insert",
    "remove_at",
    "now_ms",
    "now_s",
    "env",
    "try_append_file",
    "exit",
    "read_stdin",
    "read_stdin_line",
    "cwd",
    "json_get",
    "json_int",
    "json_bool",
    "json_len",
    "json_has",
    "strvec_new",
    "f64vec_new",
    "run_command",
    "set_cwd",
    "to_f64",
    "to_i64",
    "c_size_of",
    "c_align_of",
    "c_offset_of",
    "tokenize",
    "sqrt",
    "abs",
    "floor",
    "ceil",
    "round",
    "exp",
    "log",
    "sin",
    "cos",
    "pow",
    "atan2",
    "min",
    "max",
    "spawn",
    "wait",
    "cell_new",
    "cell_load",
    "cell_store",
    "cell_add",
    "cell_cas",
    "shared_new",
    "shared_get",
    "shared_set",
    "mutex_new",
    "mutex_lock",
    "chan_new",
    "chan_send",
    "chan_try_send",
    "chan_recv",
    "chan_select",
    "chan_close",
    "exec_new",
    "task_spawn",
    "task_yield",
    "exec_run",
    "scope_new",
    "scope_spawn",
    "pool_new",
    "pool_spawn",
    "pool_join",
    "async",
    "await",
    "yield",
    "macro",
    "where",
    "dyn",
    "type",
];
// The math builtins (ADR-60): ae name, C symbol, arity. Every argument and
// the result is f64, and each call maps 1:1 onto C libm, so domain errors are
// IEEE NaN/-inf instead of language-level failures — unlike the checked `/`
// operator, whose contract is part of the language itself. `abs` maps to
// `fabs`: C's plain `abs` is the integer function in <stdlib.h>.
pub(super) const MATH_FNS: &[(&str, &str, usize)] = &[
    ("sqrt", "sqrt", 1),
    ("abs", "fabs", 1),
    ("floor", "floor", 1),
    ("ceil", "ceil", 1),
    ("round", "round", 1),
    ("exp", "exp", 1),
    ("log", "log", 1),
    ("sin", "sin", 1),
    ("cos", "cos", 1),
    ("pow", "pow", 2),
    ("atan2", "atan2", 2),
    // min/max map to runtime symbols, not libm: the NaN-ignoring semantics
    // and the ±0.0 tie rule must be bit-identical on both platforms (ADR-64).
    ("min", "ae_f64_min", 2),
    ("max", "ae_f64_max", 2),
];
// Provisional prelude: fallible operations report failure as values instead of
// terminating the process (§4.5). These enums are registered before any user
// type, so a program can name them without importing anything. They are
// expected to move into a stdlib module once generics and a module search path
// exist (ADR-11).
// The one generic result declaration every preset family specializes. The
// prelude enums and the generic registry share this shape (P2.4).
pub(super) fn result_generic_enum() -> GenericEnum {
    GenericEnum {
        name: "Result".to_owned(),
        params: vec!["T".to_owned(), "E".to_owned()],
        variants: vec![
            ("Ok".to_owned(), vec![Payload::Param(0)]),
            ("Err".to_owned(), vec![Payload::Param(1)]),
        ],
        file: PRELUDE.to_owned(),
        public: true,
        is_copy: false,
    }
}

// The preset result families: alias name plus the `[T, E]` arguments of their
// `Result` instantiation. The order fixes the prelude enum ids and the C
// runtime's macro ids; the runtime alias block is generated from the same
// list. `FileInfo` (struct id 0) and `CommandOutput` (struct id 1) are the
// prelude payload structs registered before any source.
pub(super) fn prelude_result_families() -> [(&'static str, [Type; 2]); 9] {
    [
        ("ReadResult", [Type::String, Type::String]),
        ("IntResult", [Type::Int(IntTy::I64), Type::String]),
        (
            "DirResult",
            [Type::Vector(PRELUDE_STR_VEC_ELEM_ID), Type::String],
        ),
        ("FileResult", [Type::Struct(0), Type::String]),
        ("StatusResult", [Type::Unit, Type::String]),
        ("BoolResult", [Type::Bool, Type::String]),
        ("CommandResult", [Type::Struct(1), Type::String]),
        ("FloatResult", [Type::Float(FloatTy::F64), Type::String]),
        // Binary reads: the Ok payload is a byte vector (an i64 `vec`).
        (
            "BytesResult",
            [Type::Vector(PRELUDE_I64_VEC_ELEM_ID), Type::String],
        ),
    ]
}

// Substitute one family's arguments into the generic Result's variants.
pub(super) fn specialize_result_variants(
    def: &GenericEnum,
    args: &[Type; 2],
) -> Vec<(String, Vec<Type>)> {
    def.variants
        .iter()
        .map(|(name, fields)| {
            let fields = fields
                .iter()
                .map(|payload| match payload {
                    Payload::Param(index) => args[*index],
                    Payload::Concrete(ty) => *ty,
                    Payload::Nested(_)
                    | Payload::Vector(_)
                    | Payload::Map(_, _)
                    | Payload::PointerParam { .. } => {
                        unreachable!("the prelude Result has no nested payloads")
                    }
                })
                .collect();
            (name.clone(), fields)
        })
        .collect()
}

pub(super) fn prelude_enums() -> (Vec<EnumDef>, HashMap<String, usize>) {
    // Every preset family is an instantiation of the one generic Result; the
    // definitions derive its Ok/Err variants with the family's arguments, so
    // no payload-specific variant list exists (Hard Rule 1).
    let result = result_generic_enum();
    let mut enums = Vec::new();
    let mut names = HashMap::new();
    for (name, args) in prelude_result_families() {
        names.insert(name.to_owned(), enums.len());
        let variants = specialize_result_variants(&result, &args);
        enums.push(EnumDef {
            name,
            variants,
            file: PRELUDE.to_owned(),
            public: true,
            pattern: name.to_owned(),
            aliases: vec!["Result"],
            is_copy: false,
        });
    }
    // The write family's Ok/Err payloads are identical to the integer family's;
    // one instantiation serves both names (P2.4 slice 3).
    let int_eid = names["IntResult"];
    enums[int_eid].aliases.push("WriteResult");
    names.insert("WriteResult".to_owned(), int_eid);
    (enums, names)
}

// ADR-0234: the payload structs of the two multi-value result families are
// prelude types, registered before any user struct so their ids (0 and 1) are
// fixed for every compilation and the route scan can read the variants'
// shapes while it parses. User struct ids therefore start at 2.
pub(super) fn prelude_payload_structs() -> Vec<StructDef> {
    vec![
        StructDef {
            name: "FileInfo".to_owned(),
            fields: vec![
                ("size".to_owned(), Type::Int(IntTy::I64)),
                ("mtime".to_owned(), Type::Int(IntTy::I64)),
                ("is_dir".to_owned(), Type::Bool),
            ],
            file: PRELUDE.to_owned(),
            public: false,
            repr_c: false,
            is_copy: true,
            drop_fn: None,
            drop_returns_unit: false,
        },
        StructDef {
            name: "CommandOutput".to_owned(),
            fields: vec![
                ("status".to_owned(), Type::Int(IntTy::I64)),
                ("output".to_owned(), Type::String),
            ],
            file: PRELUDE.to_owned(),
            public: false,
            repr_c: false,
            is_copy: false,
            drop_fn: None,
            drop_returns_unit: false,
        },
    ]
}

// `Option[T]` and `Result[T, E]` ship with the prelude: "a value that may be
// absent" and "fallibility as a value" are the two generic shapes every
// program needs, and building them in keeps programs from each declaring a
// slightly different `Maybe` or `Outcome` (Hard Rule 1; P2.4 slice 1).
pub(super) fn prelude_generics() -> Generics {
    let mut generics = Generics::default();
    generics.names.insert("Option".to_owned(), 0);
    generics.defs.push(GenericEnum {
        name: "Option".to_owned(),
        params: vec!["T".to_owned()],
        variants: vec![
            ("Some".to_owned(), vec![Payload::Param(0)]),
            ("None".to_owned(), Vec::new()),
        ],
        file: PRELUDE.to_owned(),
        public: true,
        is_copy: false,
    });
    generics.names.insert("Result".to_owned(), 1);
    generics.defs.push(result_generic_enum());
    generics
}

// String literals keep their source text with escapes uninterpreted: the bytes
// between the quotes are already valid C string body, so emission can reuse them.
