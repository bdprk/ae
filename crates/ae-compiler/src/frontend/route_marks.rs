//! Route marks: shape, field and ownership predicates the resolved-route gates ask.
use super::*;

pub(super) fn scalar_type(ty: Type) -> bool {
    matches!(
        ty,
        Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char | Type::Unit
    )
}

/// A builtin call that builds a fresh `string`: assigning its result to an
/// owned string releases the old value and takes the new one, exactly like a
/// text literal or another owned string on the right-hand side.
pub(super) fn string_result_builtin(name: &str) -> bool {
    matches!(
        name,
        "slice"
            | "trim"
            | "replace"
            | "repeat"
            | "to_string"
            | "join"
            | "read_file"
            | "path_join"
            | "path_name"
            | "path_parent"
            | "utf8_prefix"
    )
}

/// The pure value builtins the resolved body route lowers itself: each reads
/// its arguments (never moves except a string `+`, which the Binary arm
/// handles), so the body needs no borrow-argument machinery for them. Every
/// other reserved name keeps its typed body until its surface is reviewed.
pub(super) const RESOLVED_BUILTINS: &[&str] = &[
    "len",
    "to_string",
    "to_f64",
    "to_i64",
    "trim",
    "replace",
    "repeat",
    "slice",
    "slice_view",
    "split",
    "contains",
    "starts_with",
    "ends_with",
    "join",
    "parse_int",
    "parse_f64",
    "find",
    "map_new",
    "f64map_new",
    "strmap_new",
    "imap_new",
    "istrmap_new",
    "imapf_new",
    "map_get",
    "map_has",
    "map_remove",
    "map_inc",
    "keys",
    "map_values",
    "cell_new",
    "cell_load",
    "cell_add",
    "cell_cas",
    // Copy-semantics handle constructors and accessors: each reads or builds a
    // handle value, so the body route owns nothing a release routine walks.
    // The spawn builtins stay typed until closure literals are tracked.
    "shared_new",
    "shared_get",
    "mutex_new",
    "mutex_lock",
    "chan_new",
    "chan_send",
    "chan_try_send",
    "chan_recv",
    "chan_select",
    "exec_new",
    "exec_run",
    "scope_new",
    "pool_new",
    "pool_join",
    "json_get",
    "json_int",
    "json_bool",
    "json_len",
    "json_has",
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
    // Effectful value builtins: each reads its arguments and returns a value
    // (plain, or a prelude result enum the caller must handle).
    "read_file",
    "read_file_bytes",
    "try_read_file_bytes",
    "write_file",
    "write_stdout",
    "write_stderr",
    "sleep_ms",
    "now_ms",
    "now_s",
    "args",
    "read_stdin",
    "read_stdin_line",
    "cwd",
    "env",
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
    "try_read_file",
    "try_write_file",
    "try_append_file",
    "try_list_dir",
    "try_file_info",
    "try_copy_file",
    "try_rename_path",
    "try_remove_file",
    "try_remove_dir",
    "try_create_dir",
    "try_read_link",
    "try_real_path",
    "try_symlink",
    "set_cwd",
    "path_join",
    "path_name",
    "path_parent",
    "path_exists",
    "path_is_dir",
    "count_lines_with",
    "run_command",
    "utf8_len",
    "utf8_prefix",
    "lines",
    "strvec_new",
    "f64vec_new",
    // The thread pair: `spawn` moves captures into the thread and returns its
    // handle; `wait` consumes the handle. The spawn statement forms
    // (task_spawn/scope_spawn/pool_spawn) stay typed for now.
    "spawn",
    "wait",
    // Compile-time C layout queries (`c_size_of[Struct]()`, ...), spelled
    // with a type argument like the generic calls.
    "c_size_of",
    "c_align_of",
    "c_offset_of",
];

/// Builtins whose result is a prelude enum value: a binding initialized by
/// one is enum-typed even when the resolver leaves its spelling open.
pub(super) const ENUM_RESULT_BUILTINS: &[(&str, &str)] = &[
    ("parse_int", "IntResult"),
    ("to_i64", "IntResult"),
    ("find", "IntResult"),
    ("json_get", "ReadResult"),
    ("json_int", "IntResult"),
    ("map_get", "IntResult"),
    ("json_bool", "BoolResult"),
    ("json_len", "IntResult"),
    ("try_read_file", "ReadResult"),
    ("try_list_dir", "DirResult"),
    ("try_read_file_bytes", "BytesResult"),
    ("try_file_info", "FileResult"),
    ("env", "ReadResult"),
    ("cwd", "ReadResult"),
    ("read_stdin", "ReadResult"),
    ("read_stdin_line", "ReadResult"),
    ("try_write_file", "WriteResult"),
    ("try_append_file", "WriteResult"),
    ("try_copy_file", "StatusResult"),
    ("try_rename_path", "StatusResult"),
    ("try_read_link", "ReadResult"),
    ("try_real_path", "ReadResult"),
    ("try_symlink", "StatusResult"),
    ("try_remove_file", "StatusResult"),
    ("try_remove_dir", "StatusResult"),
    ("try_create_dir", "StatusResult"),
    ("set_cwd", "StatusResult"),
    ("run_command", "CommandResult"),
];

pub(super) fn resolved_builtin(name: &str) -> bool {
    RESOLVED_BUILTINS.contains(&name) || MATH_FNS.iter().any(|(math, _, _)| *math == name)
}

/// Intrinsics the typed expression parser dispatches by name and the resolved
/// body route delegates whole to that layer: the pointer pair and `bytes`.
/// The scan admits their calls, and the lowering parses them with the typed
/// postfix code (whose operational checks and shapes are authoritative).
pub(super) fn typed_intrinsic(name: &str) -> bool {
    matches!(
        name,
        "ptr_write" | "ptr_drop_in_place" | "bytes" | "tokenize"
    )
}

/// A struct the body route can own outright: no `Drop` impl and only scalar
/// fields. Constructing one allocates nothing a release routine would walk,
/// so a construction, a by-value argument, and a by-value return all move the
/// value without an ownership hook — the same shape the drop-free
/// construction collection marks. Structs with owned fields (`string`,
/// vectors) stay on the typed route until construction moves are tracked.
pub(super) fn owned_plain_struct(ty: Type, structs: &[StructDef]) -> bool {
    let Type::Struct(sid) = ty else { return false };
    structs.get(sid).is_some_and(|defn| {
        defn.drop_fn.is_none()
            && defn.fields.iter().all(|(_, ty)| {
                scalar_type(*ty)
            // A raw pointer is an address, not an owned value: it carries no
            // release surface, so a plain struct may hold one.
            || matches!(ty, Type::Ptr(_) | Type::PtrMut(_) | Type::Fn(_))
            || owned_plain_struct(*ty, structs)
            })
    })
}

/// A struct whose fields are scalar or `string`: it carries one owned value
/// per string field, and the generated `ae_tN_release` frees them. The body
/// route may build one (each string value moves in) and own it.
/// A struct that declares `fn drop(&mut self)` and whose fields are plain:
/// the body route owns it by value exactly like a drop-free struct — the
/// generated release calls the user's drop and clears the handle, so a
/// parameter or local of this type releases correctly.
pub(super) fn plain_drop_struct(ty: Type, structs: &[StructDef]) -> bool {
    let Type::Struct(sid) = ty else { return false };
    structs.get(sid).is_some_and(|defn| {
        defn.drop_fn.is_some()
            && defn.fields.iter().all(|(_, ty)| {
                scalar_type(*ty)
            // A raw pointer carries no release surface (it is an address, not
            // an owned value): a guard that points at a slot releases cleanly.
            || matches!(ty, Type::Ptr(_) | Type::PtrMut(_) | Type::Fn(_)
                | Type::String | Type::Atomic | Type::Shared(_) | Type::Mutex
                | Type::Vector(_) | Type::MapOf(_))
            // An enum field releases its active payload through the generated
            // release, before or after the user's drop (c_output layouts).
            || matches!(ty, Type::Enum(..))
            || owned_plain_struct(*ty, structs)
            || owned_field_struct(*ty, structs)
            || plain_drop_struct(*ty, structs)
            })
    })
}

pub(super) fn owned_field_struct(ty: Type, structs: &[StructDef]) -> bool {
    let Type::Struct(sid) = ty else { return false };
    structs.get(sid).is_some_and(|defn| {
        defn.drop_fn.is_none()
            && defn.fields.iter().all(|(_, ty)| {
                scalar_type(*ty)
            // Every container the generated release routine knows (it frees a
            // vec/strvec/f64vec/map field in place, `release_member`): the
            // construction moves the value in and the exit free releases it.
            || matches!(ty, Type::String | Type::Atomic | Type::Shared(_) | Type::Mutex
                | Type::Vector(_) | Type::MapOf(_) | Type::Fn(_))
            // An enum field owns its payload (`Option[string]`, `Result[T, E]`);
            // the generated struct release calls `ae_e{k}_release`, which
            // releases the active variant's payload (a Copy enum releases
            // nothing, so the same shape is safe).
            || matches!(ty, Type::Enum(..))
            // A nested struct carries its own release routine; the generated
            // release recurses into every struct field (c_output).
            || owned_plain_struct(*ty, structs)
            || owned_field_struct(*ty, structs)
            || plain_drop_struct(*ty, structs)
            })
    })
}

mod fields;
pub(super) use fields::*;

/// Whether `pattern` (or a nested variant payload pattern) binds `name`.
/// A payload binding's type comes from the matched enum, so a field read on
/// it (`Option::Some(p) => p.x`) is admitted permissively and the lowering's
/// slot table answers the field type.
pub(super) fn pattern_binds_name(pattern: &ae_syntax::pattern::Pattern, name: &str) -> bool {
    use ae_syntax::pattern::PatternKind;
    match &pattern.kind {
        PatternKind::Binding(bound) => bound == name,
        PatternKind::Variant {
            payload: Some(subpatterns),
            ..
        } => subpatterns
            .iter()
            .any(|subpattern| pattern_binds_name(subpattern, name)),
        _ => false,
    }
}

pub(super) fn receiver_value(
    expression: &ae_syntax::expression::Expression,
) -> Option<&ae_syntax::expression::Expression> {
    use ae_syntax::expression::ExpressionKind;
    match &expression.kind {
        ExpressionKind::Group(inner) => receiver_value(inner),
        ExpressionKind::Atom(Kind::Ident(name)) if name == "self" => Some(expression),
        _ => None,
    }
}

// The type of a field chain walked from `receiver`: the root node is the
// chain's base ident (the caller supplies the root's type from its slot),
// and each step resolves through the field table. `self.a.b` and `r.a.b`
// answer the same way. An index step projects the element of a vector or
// fixed array (`v[i].x`), so the fields of an element struct read exactly
// like a local's.
pub(super) fn receiver_field_type(
    expression: &ae_syntax::expression::Expression,
    receiver: Type,
    structs: &[StructDef],
    ctx: &CompileContext,
) -> Option<Type> {
    use ae_syntax::expression::ExpressionKind;
    match &expression.kind {
        ExpressionKind::Field { base, name } => {
            let sid = match receiver_field_type(base, receiver, structs, ctx)? {
                Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid) => sid,
                _ => return None,
            };
            field_ty_in(sid, name, structs)
        }
        ExpressionKind::Index { base, .. } => {
            match receiver_field_type(base, receiver, structs, ctx)? {
                Type::Vector(id) | Type::VectorRef(id) => Some(ctx.vector_elem(id)),
                Type::ArrayOf(id, _) => Some(ctx.array_elem(id)),
                Type::Slice(id) => Some(ctx.slice_elem(id)),
                _ => None,
            }
        }
        ExpressionKind::Atom(Kind::Ident(_)) => Some(receiver),
        _ => None,
    }
}

/// Every expression in the tree rooted at `expression`. `statement.expressions()`
/// and `visit_expressions` stop at the statement's top-level values; the body
/// route's checks need the nested ones too. Closure bodies stay opaque (the
/// compiler owns capture inference), so their contents are not visited.
pub(super) fn visit_expression_tree(
    expression: &ae_syntax::expression::Expression,
    visit: &mut impl FnMut(&ae_syntax::expression::Expression),
) {
    use ae_syntax::expression::ExpressionKind;
    visit(expression);
    match &expression.kind {
        ExpressionKind::Group(inner)
        | ExpressionKind::Propagate(inner)
        | ExpressionKind::Prefix { operand: inner, .. } => {
            visit_expression_tree(inner, visit);
        }
        ExpressionKind::PointerCast { base, .. } | ExpressionKind::ScalarCast { base, .. } => {
            visit_expression_tree(base, visit)
        }
        ExpressionKind::Binary { left, right, .. } => {
            visit_expression_tree(left, visit);
            visit_expression_tree(right, visit);
        }
        ExpressionKind::Array(elements) | ExpressionKind::Vector(elements) => {
            elements
                .iter()
                .for_each(|element| visit_expression_tree(element, visit));
        }
        ExpressionKind::Struct { target, fields } => {
            visit_expression_tree(target, visit);
            fields
                .iter()
                .for_each(|field| visit_expression_tree(&field.value, visit));
        }
        ExpressionKind::Call { callee, arguments } => {
            visit_expression_tree(callee, visit);
            arguments
                .iter()
                .for_each(|argument| visit_expression_tree(argument, visit));
        }
        ExpressionKind::Index { base, index } => {
            visit_expression_tree(base, visit);
            visit_expression_tree(index, visit);
        }
        ExpressionKind::Field { base, .. }
        | ExpressionKind::Specialization { base, .. }
        | ExpressionKind::BracketedCallTarget { base, .. }
        | ExpressionKind::Qualified { base, .. } => {
            visit_expression_tree(base, visit);
        }
        _ => {}
    }
}

// The unchecked-operation walkers: route admissibility predicates over the
// compiler's typed statement/expression tree.
impl<'a> Parser<'a> {
    // (spec/unsafe.md U4): a block with none is silent decoration.
    pub(super) fn block_has_unchecked_operation(&self, statements: &[Statement]) -> bool {
        for statement in statements {
            if self.statement_has_unchecked_operation(statement) {
                return true;
            }
        }
        false
    }
    pub(super) fn statement_has_unchecked_operation(&self, statement: &Statement) -> bool {
        match statement {
            Statement::Unsafe(body) | Statement::Defer(body) => self.block_has_unchecked_operation(body),
            Statement::PtrStore(..) => true,
            Statement::If(cond, yes, no) => {
                self.expr_has_unchecked_operation(cond)
                    || self.block_has_unchecked_operation(yes)
                    || self.block_has_unchecked_operation(no)
            }
            Statement::While(cond, body) => {
                self.expr_has_unchecked_operation(cond) || self.block_has_unchecked_operation(body)
            }
            Statement::Return(expr, _) | Statement::ReturnField { value: expr, .. } => {
                self.expr_has_unchecked_operation(expr)
            }
            Statement::Exit(expr, _) => self.expr_has_unchecked_operation(expr),
            Statement::Print(printed) => match printed {
                Printed::Expr(e) => self.expr_has_unchecked_operation(e),
                Printed::Text(_) => false,
            },
            Statement::Assert(cond, ..) => self.expr_has_unchecked_operation(cond),
            Statement::Assign(_, expr, _, _, _) | Statement::AssignFromField { value: expr, .. } => {
                self.expr_has_unchecked_operation(expr)
            }
            Statement::FieldStore(_, _, _, expr, _, _) => {
                self.expr_has_unchecked_operation(expr)
            }
            Statement::Declare(_, expr)
            | Statement::DeclareFromField { value: expr, .. }
            | Statement::DeclareFromElement { value: expr, .. } => {
                self.expr_has_unchecked_operation(expr)
            }
            Statement::For(_, _, body, ..) | Statement::ForTokens(_, _, body, ..) => {
                self.block_has_unchecked_operation(body)
            }
            Statement::Match(_, _, arms) => arms
                .iter()
                .any(|arm| self.block_has_unchecked_operation(&arm.body)),
            _ => false,
        }
    }
    pub(super) fn expr_has_unchecked_operation(&self, expr: &Expr) -> bool {
        match expr {
            Expr::DerefPtr(..) => true,
            // Pointer arithmetic is the same class of unchecked operation
            // (it gates on unsafe_depth exactly like the deref).
            Expr::PtrOffset(..) | Expr::PtrDropInPlace(..) | Expr::PtrWrite(..) => true,
            Expr::Call(id, args, _, _, _) => {
                // A call to a declared `extern "C" fn` or an `unsafe fn` is
                // exactly what the block legalizes (the same test E0701
                // applies at the call site). Both registries fill during the
                // signature pass, which completes before any body parses, so
                // the id-keyed lookup is order-safe here — including a call
                // that textually precedes its declaration. `Expr::FnCall` is
                // a call through a `fn(T) -> R` pointer whose id comes from
                // the closure-signature interner, a different id space, and
                // closures are never unsafe — no registry check there.
                if self.tables.ctx.is_unsafe_fn(*id) || self.tables.ctx.is_extern_fn(*id) {
                    return true;
                }
                args.iter().any(|arg| match arg {
                    Argument::Value(e) | Argument::View(e) => self.expr_has_unchecked_operation(e),
                    _ => false,
                })
            }
            Expr::FnCall(_, args, ..) => args.iter().any(|arg| match arg {
                Argument::Value(e) | Argument::View(e) => self.expr_has_unchecked_operation(e),
                _ => false,
            }),
            Expr::FnExprCall(callee, args, ..) => {
                self.expr_has_unchecked_operation(callee)
                    || args.iter().any(|arg| match arg {
                        Argument::Value(e) | Argument::View(e) => {
                            self.expr_has_unchecked_operation(e)
                        }
                        _ => false,
                    })
            }
            Expr::Binary(a, _, b, ..) => {
                self.expr_has_unchecked_operation(a) || self.expr_has_unchecked_operation(b)
            }
            Expr::Field(base, ..) => self.expr_has_unchecked_operation(base),
            Expr::Variable(..)
            | Expr::Number(..)
            | Expr::FloatLit(..)
            | Expr::BoolLit(..)
            | Expr::CharLit(..)
            | Expr::Unit
            | Expr::StrLit(..) => false,
            _ => false,
        }
    }
}
