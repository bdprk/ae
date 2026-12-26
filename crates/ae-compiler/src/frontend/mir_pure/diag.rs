//! User-facing diagnostics for `ae-mir::borrowck` rejections.

use ae_mir::borrowck::{AccessKind, BorrowError, BorrowErrorKind, Loan};
use ae_mir::{Body, LocalId, Place, ProjectionElem, StatementKind, TerminatorKind};
use ae_span::{Diagnostic, Span};
use ae_ty::TyKind;

use crate::frontend::{Program, StructDef};

pub(super) fn borrowck_diagnostic(program: &Program, body: &Body, error: &BorrowError) -> Diagnostic {
    let mut span = location_span(body, error);
    let message = match &error.kind {
        BorrowErrorKind::PartialMove { .. } => {
            "cannot move a partially moved value; reassign it or move the remaining fields individually".to_owned()
        }
        BorrowErrorKind::UseOfMoved { place } | BorrowErrorKind::UseOfMaybeUninitialized { place } => {
            if self_assignment_move(body, error, place) {
                format!(
                    "cannot assign to '{}' because it was moved in the same statement",
                    place_name(program, body, place)
                )
            } else if span.as_ref().is_some_and(|span| program.ctx.is_closure_lit_pos(span.line, span.column))
            {
                format!(
                    "cannot capture '{}' because it was moved",
                    place_name(program, body, place)
                )
            } else if element_index_use(body, error) {
                "cannot use a vector element because it was moved".to_owned()
            } else if borrow_of_moved(body, error) {
                format!(
                    "cannot borrow '{}' because it was moved",
                    place_name(program, body, place)
                )
            } else {
                moved_message(program, body, place)
            }
        }
        BorrowErrorKind::UseOfUninitialized { place } => {
            format!("cannot use '{}' because it is not initialized", place_name(program, body, place))
        }
        BorrowErrorKind::BorrowConflict { access, place, loan } => {
            conflict_message(program, body, error, *access, place, loan)
        }
        BorrowErrorKind::EscapingReference { .. } => {
            "cannot move a value while it is borrowed".to_owned()
        }
        BorrowErrorKind::UnjoinedSpawn { .. } => {
            "spawn borrows from the caller but the handle is not joined before this function exits on every path; add a wait of the handle on the escaping path".to_owned()
        }
    };
    let code = match &error.kind {
        BorrowErrorKind::BorrowConflict { .. }
        | BorrowErrorKind::EscapingReference { .. }
        | BorrowErrorKind::UnjoinedSpawn { .. } => "E0105",
        _ => "E0102",
    };
    if matches!(
        &error.kind,
        BorrowErrorKind::BorrowConflict {
            access: AccessKind::Write | AccessKind::Move,
            ..
        }
    ) && message.starts_with("cannot assign to ")
        && !message.contains("view binding")
        && let Some(current) = span.as_mut()
        && let Some(column) = equals_column(current)
    {
        current.column = column;
    }
    if message.contains("cannot borrow the receiver of ")
        && message.contains("mutably while it is borrowed in this statement")
        && let Some(current) = span.as_mut()
    {
        current.column += 1;
    }
    if message.starts_with("cannot mutate '")
        && message.contains("view binding")
        && let Some(current) = span.as_mut()
        && let Some(name) = message.split('\'').nth(1)
        && let Some(column) = mut_arg_column(current, name)
    {
        current.column = column;
    }
    if message.starts_with("cannot use '")
        && !message.starts_with("cannot use field ")
        && let Some(current) = span.as_mut()
        && let Some(name) = message.split('\'').nth(1)
        && !span_on_ident(current, name)
        && let Some(column) = nearest_ident_column(current, name)
    {
        current.column = column;
    }
    let mut diagnostic = match span {
        Some(mut span) => {
            fill_byte_range(&mut span, message_width(&message));
            Diagnostic::at(span, message.clone()).with_code(code)
        }
        None => Diagnostic {
            code: Some(code.to_owned()),
            message: message.clone(),
            primary: None,
            secondary: Vec::new(),
            suggestions: Vec::new(),
        },
    };
    if message.contains("because it was moved in the same statement") {
        diagnostic = diagnostic.with_suggestion(
            "This call consumes the value being assigned to; bind the result to a new name, or read its fields into locals first.",
        );
    } else if code == "E0102" {
        diagnostic = diagnostic.with_suggestion(
            "Owned values move on assignment or when passed by value; read what you need before the move, or build a fresh value.",
        );
    }
    if let Some(place) = moved_place(error)
        && let Some(label) = binding_declared_here(program, body, place)
    {
        diagnostic = diagnostic.with_secondary(label, "binding declared here");
    }
    diagnostic
}

pub(super) fn collect_borrowck_diagnostics(program: &Program, bodies: &[Body]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for body in bodies {
        if let Err(errors) = ae_mir::borrowck::check_body(body) {
            for error in errors {
                diagnostics.push(borrowck_diagnostic(program, body, &error));
            }
        }
    }
    diagnostics
}

fn location_span(body: &Body, error: &BorrowError) -> Option<Span> {
    if let BorrowErrorKind::UnjoinedSpawn { loan, .. } = &error.kind
        && let Some(span) = span_at_location(body, loan.issued_at)
    {
        return Some(span);
    }
    span_at_location(body, error.location).or_else(|| body.span.clone())
}

fn span_at_location(body: &Body, location: ae_mir::borrowck::Location) -> Option<Span> {
    let block = body.basic_blocks.get(location.block.index())?;
    let span = if location.statement_index < block.statements.len() {
        block.statements[location.statement_index].span.clone()
    } else {
        block.terminator.as_ref().and_then(|term| term.span.clone())
    };
    span.filter(|span| span.line > 0 && span.column > 0)
}

fn equals_column(span: &Span) -> Option<usize> {
    let file = span.file.as_ref()?;
    let text = std::fs::read_to_string(file).ok()?;
    let line = text.lines().nth(span.line.checked_sub(1)?)?;
    let start = span.column.saturating_sub(1);
    let rest = line.get(start..)?;
    rest.find('=').map(|offset| span.column + offset)
}

fn mut_arg_column(span: &Span, name: &str) -> Option<usize> {
    let file = span.file.as_ref()?;
    let text = std::fs::read_to_string(file).ok()?;
    let line = text.lines().nth(span.line.checked_sub(1)?)?;
    let needle = format!("&mut {name}");
    let at = line.find(&needle)?;
    Some(at + "&mut ".len() + 1)
}

fn span_on_ident(span: &Span, name: &str) -> bool {
    let Some(file) = span.file.as_ref() else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(file) else {
        return false;
    };
    let Some(line) = span.line.checked_sub(1).and_then(|idx| text.lines().nth(idx)) else {
        return false;
    };
    let start = span.column.saturating_sub(1);
    line.get(start..).is_some_and(|rest| rest.starts_with(name))
}

fn nearest_ident_column(span: &Span, name: &str) -> Option<usize> {
    let file = span.file.as_ref()?;
    let text = std::fs::read_to_string(file).ok()?;
    let line = text.lines().nth(span.line.checked_sub(1)?)?;
    let bytes = line.as_bytes();
    let mut best = None;
    let mut best_dist = usize::MAX;
    let mut start = 0usize;
    while let Some(rel) = line[start..].find(name) {
        let at = start + rel;
        let before_ok = at == 0 || !is_ident_byte(bytes[at - 1]);
        let after = at + name.len();
        let after_ok = after >= bytes.len() || !is_ident_byte(bytes[after]);
        if before_ok && after_ok {
            let column = at + 1;
            let dist = column.abs_diff(span.column);
            if dist < best_dist {
                best = Some(column);
                best_dist = dist;
            }
        }
        start = at + 1;
        if start >= line.len() {
            break;
        }
    }
    best
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn moved_message(program: &Program, body: &Body, place: &Place) -> String {
    if whole_local_moved(body, place) {
        format!(
            "cannot use '{}' because it was moved",
            local_name(body, place.local)
        )
    } else if let Some(field) = last_field_name(program, body, place) {
        format!("cannot use field '{field}' because it was moved")
    } else {
        format!(
            "cannot use '{}' because it was moved",
            place_name(program, body, place)
        )
    }
}

fn whole_local_moved(body: &Body, place: &Place) -> bool {
    if place.projection.is_empty() {
        return false;
    }
    body.basic_blocks.iter().any(|block| {
        block.statements.iter().any(|stmt| match &stmt.kind {
            ae_mir::StatementKind::Assign(_, rvalue) => rvalue_moves_local(rvalue, place.local),
            _ => false,
        }) || block.terminator.as_ref().is_some_and(|term| match &term.kind {
            ae_mir::TerminatorKind::Call { args, .. } => args.iter().any(|arg| {
                matches!(arg, ae_mir::Operand::Move(moved) if moved.local == place.local && moved.projection.is_empty())
            }),
            _ => false,
        })
    })
}

fn rvalue_moves_local(rvalue: &ae_mir::Rvalue, local: LocalId) -> bool {
    match rvalue {
        ae_mir::Rvalue::Use(ae_mir::Operand::Move(place))
        | ae_mir::Rvalue::Cast(_, ae_mir::Operand::Move(place), _)
        | ae_mir::Rvalue::UnaryOp(_, ae_mir::Operand::Move(place)) => {
            place.local == local && place.projection.is_empty()
        }
        ae_mir::Rvalue::BinaryOp(_, lhs, rhs) => {
            operand_moves_local(lhs, local) || operand_moves_local(rhs, local)
        }
        ae_mir::Rvalue::Aggregate(_, ops) => ops.iter().any(|op| operand_moves_local(op, local)),
        _ => false,
    }
}

fn operand_moves_local(op: &ae_mir::Operand, local: LocalId) -> bool {
    matches!(op, ae_mir::Operand::Move(place) if place.local == local && place.projection.is_empty())
}

fn conflict_message(
    program: &Program,
    body: &Body,
    error: &BorrowError,
    access: AccessKind,
    place: &Place,
    loan: &Loan,
) -> String {
    let name = place_name(program, body, place);
    let write_via_drop = access == AccessKind::Move && drop_then_assign(body, error, place);
    match access {
        AccessKind::Move if write_via_drop => {
            if loan_is_view(program, body, loan) {
                format!("cannot assign to '{name}' while a view binding of it may still be read")
            } else {
                format!("cannot assign to '{name}' while it is borrowed")
            }
        }
        AccessKind::Move => {
            if loan_is_view(program, body, loan) {
                format!("cannot move '{name}' while a view binding of it may still be read")
            } else {
                "cannot move a value while it is borrowed".to_owned()
            }
        }
        AccessKind::Write => {
            if container_write(body, place) {
                format!(
                    "cannot modify '{}' while it is borrowed",
                    local_name(body, place.local)
                )
            } else if loan_is_view(program, body, loan) {
                format!("cannot assign to '{name}' while a view binding of it may still be read")
            } else {
                format!("cannot assign to '{name}' while it is borrowed")
            }
        }
        AccessKind::Read => {
            format!("cannot use '{name}' while it is borrowed")
        }
        AccessKind::Borrow(ae_mir::BorrowKind::Mut) => {
            if loan_is_view(program, body, loan) {
                format!("cannot mutate '{name}' while a view binding of it may still be read")
            } else if let Some(method) = receiver_method_name(program, body, error) {
                format!("cannot borrow the receiver of '{method}' mutably while it is borrowed in this statement")
            } else {
                format!("cannot borrow '{name}' mutably while it is borrowed in this statement")
            }
        }
        AccessKind::Borrow(_) => {
            format!("cannot borrow '{name}' while it is borrowed")
        }
    }
}

fn loan_is_view(program: &Program, body: &Body, loan: &Loan) -> bool {
    if loan_from_view_intrinsic(body, loan)
        && let Some(holder) = loan_holder(body, loan)
        && holder.projection.is_empty()
        && holder_feeds_named_view(body, holder.local)
    {
        return true;
    }
    let mut ty = body.local_decl(loan.place.local).map(|decl| decl.ty);
    for elem in &loan.place.projection {
        match elem {
            ProjectionElem::Field(index) => {
                ty = field_ty(program, ty, *index).or(ty);
            }
            ProjectionElem::Deref => {}
            _ => {}
        }
    }
    matches!(
        ty,
        Some(
            TyKind::StrView
                | TyKind::VectorRef(_)
                | TyKind::Slice(_)
                | TyKind::SliceMut(_)
                | TyKind::Tokens
        )
    )
}

fn loan_from_view_intrinsic(body: &Body, loan: &Loan) -> bool {
    let Some(block) = body.basic_blocks.get(loan.issued_at.block.index()) else {
        return false;
    };
    if loan.issued_at.statement_index < block.statements.len() {
        return false;
    }
    let Some(term) = block.terminator.as_ref() else {
        return false;
    };
    let TerminatorKind::Call { func, .. } = &term.kind else {
        return false;
    };
    matches!(
        intrinsic_name(body, func),
        Some("slice_view" | "string_view" | "tokens" | "slice_of" | "slice_range")
    )
}

fn loan_holder<'a>(body: &'a Body, loan: &Loan) -> Option<&'a Place> {
    let block = body.basic_blocks.get(loan.issued_at.block.index())?;
    if loan.issued_at.statement_index < block.statements.len() {
        match &block.statements[loan.issued_at.statement_index].kind {
            StatementKind::Assign(dest, _) => Some(dest),
            _ => None,
        }
    } else {
        match &block.terminator.as_ref()?.kind {
            TerminatorKind::Call { destination, .. } => Some(destination),
            _ => None,
        }
    }
}

fn holder_feeds_named_view(body: &Body, holder: LocalId) -> bool {
    if local_is_named_view(body, holder) {
        return true;
    }
    body.basic_blocks.iter().any(|block| {
        block.statements.iter().any(|stmt| match &stmt.kind {
            StatementKind::Assign(dest, ae_mir::Rvalue::Use(operand))
                if dest.projection.is_empty() && local_is_named_view(body, dest.local) =>
            {
                matches!(
                    operand,
                    ae_mir::Operand::Copy(place) | ae_mir::Operand::Move(place)
                        if place.local == holder && place.projection.is_empty()
                )
            }
            _ => false,
        })
    })
}

fn local_is_named_view(body: &Body, local: LocalId) -> bool {
    body.local_decl(local).is_some_and(|decl| {
        decl.name.is_some()
            && matches!(
                decl.ty,
                TyKind::StrView
                    | TyKind::VectorRef(_)
                    | TyKind::Slice(_)
                    | TyKind::SliceMut(_)
                    | TyKind::Tokens
            )
    })
}

fn container_write(body: &Body, place: &Place) -> bool {
    if place
        .projection
        .iter()
        .any(|elem| matches!(elem, ProjectionElem::Index(_) | ProjectionElem::Field(_)))
    {
        return true;
    }
    matches!(
        body.local_decl(place.local).map(|decl| decl.ty),
        Some(
            TyKind::Vector(_)
                | TyKind::VectorRef(_)
                | TyKind::ArrayOf(_, _)
                | TyKind::Slice(_)
                | TyKind::SliceMut(_)
                | TyKind::MapOf(_)
                | TyKind::MapRef(_)
        )
    )
}

fn borrow_of_moved(body: &Body, error: &BorrowError) -> bool {
    let Some(block) = body.basic_blocks.get(error.location.block.index()) else {
        return false;
    };
    if matches!(
        block.statements.get(error.location.statement_index).map(|stmt| &stmt.kind),
        Some(ae_mir::StatementKind::Assign(_, ae_mir::Rvalue::Ref { .. }))
    ) {
        return true;
    }
    let Some(term) = block.terminator.as_ref() else {
        return false;
    };
    if error.location.statement_index != block.statements.len() {
        return false;
    }
    let ae_mir::TerminatorKind::Call { func, .. } = &term.kind else {
        return false;
    };
    matches!(
        intrinsic_name(body, func),
        Some("vec_index" | "str_vec_index" | "slice_index" | "vec_index_of" | "slice_of" | "slice_range" | "slice_view")
    )
}

fn element_index_use(body: &Body, error: &BorrowError) -> bool {
    let Some(block) = body.basic_blocks.get(error.location.block.index()) else {
        return false;
    };
    if error.location.statement_index < block.statements.len() {
        return false;
    }
    let Some(term) = &block.terminator else {
        return false;
    };
    let ae_mir::TerminatorKind::Call { func, .. } = &term.kind else {
        return false;
    };
    intrinsic_name(body, func) == Some("vec_index")
}

fn receiver_method_name<'a>(
    program: &'a Program,
    body: &Body,
    error: &BorrowError,
) -> Option<&'a str> {
    let block = body.basic_blocks.get(error.location.block.index())?;
    let term = block.terminator.as_ref()?;
    let ae_mir::TerminatorKind::Call { func, .. } = &term.kind else {
        return None;
    };
    let ae_mir::Operand::Constant(constant) = func else {
        return None;
    };
    let ae_mir::ConstValue::FnDef(def) = constant.value else {
        return None;
    };
    let name = program.ctx.fn_name(def.0 as usize)?;
    name.rsplit_once("::").map(|(_, method)| method)
}

fn intrinsic_name<'a>(body: &'a Body, func: &ae_mir::Operand) -> Option<&'a str> {
    match func {
        ae_mir::Operand::Constant(constant) => match constant.value {
            ae_mir::ConstValue::FnDef(def) => body.meta.intrinsics.get(&def).map(String::as_str),
            _ => None,
        },
        _ => None,
    }
}

fn self_assignment_move(body: &Body, error: &BorrowError, place: &Place) -> bool {
    drop_then_assign(body, error, place)
        && body
            .basic_blocks
            .get(error.location.block.index())
            .and_then(|block| block.statements.get(error.location.statement_index))
            .is_some_and(|stmt| matches!(stmt.kind, ae_mir::StatementKind::Drop(_)))
}

fn moved_place(error: &BorrowError) -> Option<&Place> {
    match &error.kind {
        BorrowErrorKind::UseOfMoved { place }
        | BorrowErrorKind::UseOfMaybeUninitialized { place }
        | BorrowErrorKind::UseOfUninitialized { place }
        | BorrowErrorKind::PartialMove { place } => Some(place),
        _ => None,
    }
}

fn binding_declared_here(program: &Program, body: &Body, place: &Place) -> Option<Span> {
    let name = body.local_decl(place.local)?.name.as_ref()?;
    let function = program.files.iter().flatten().find(|function| {
        (function.is_main && body.name == "main") || body.name == format!("fn#{}", function.id)
    })?;
    let slot = function
        .slot_names
        .iter()
        .find_map(|(slot, slot_name)| (slot_name == name).then_some(*slot))?;
    let range = function.binding_ranges.get(&slot)?.clone();
    let text = std::fs::read_to_string(&function.source_file).ok()?;
    ae_span::SourceFile {
        name: Some(&function.source_file),
        text: &text,
    }
    .span(range)
}

fn message_width(message: &str) -> usize {
    message
        .split('\'')
        .nth(1)
        .map(str::len)
        .filter(|len| *len > 0)
        .unwrap_or(1)
}

fn fill_byte_range(span: &mut Span, width: usize) {
    if span.range.start != 0 || span.range.end != 0 {
        return;
    }
    let Some(file) = span.file.as_ref() else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(file) else {
        return;
    };
    let Some(start) = byte_offset(&text, span.line, span.column) else {
        return;
    };
    let end = (start + width).min(text.len());
    span.range = start..end.max(start);
}

fn byte_offset(text: &str, line: usize, column: usize) -> Option<usize> {
    let mut current_line = 1usize;
    let mut line_start = 0usize;
    for (idx, ch) in text.char_indices() {
        if current_line == line {
            break;
        }
        if ch == '\n' {
            current_line += 1;
            line_start = idx + 1;
        }
    }
    if current_line != line {
        return None;
    }
    let line_text = text.get(line_start..).unwrap_or("");
    let mut chars = 1usize;
    for (idx, _) in line_text.char_indices() {
        if chars == column {
            return Some(line_start + idx);
        }
        chars += 1;
    }
    if chars == column {
        Some(text.len())
    } else {
        None
    }
}

fn drop_then_assign(body: &Body, error: &BorrowError, place: &Place) -> bool {
    let Some(block) = body.basic_blocks.get(error.location.block.index()) else {
        return false;
    };
    let next = error.location.statement_index + 1;
    match block.statements.get(next).map(|stmt| &stmt.kind) {
        Some(ae_mir::StatementKind::Assign(dest, _)) => dest.local == place.local,
        _ => false,
    }
}

fn place_name(program: &Program, body: &Body, place: &Place) -> String {
    let mut name = local_name(body, place.local);
    let mut ty = body.local_decl(place.local).map(|decl| decl.ty);
    for elem in &place.projection {
        match elem {
            ProjectionElem::Deref => {}
            ProjectionElem::Field(index) => {
                if let Some(field) = field_name(program, ty, *index) {
                    name = field;
                } else {
                    name = format!("{name}.{index}");
                }
                ty = field_ty(program, ty, *index);
            }
            ProjectionElem::Index(_) => name = format!("{name}[]"),
            ProjectionElem::Downcast(_) => {}
        }
    }
    name
}

fn last_field_name(program: &Program, body: &Body, place: &Place) -> Option<String> {
    let mut ty = body.local_decl(place.local).map(|decl| decl.ty);
    let mut last = None;
    for elem in &place.projection {
        match elem {
            ProjectionElem::Field(index) => {
                last = field_name(program, ty, *index);
                ty = field_ty(program, ty, *index);
            }
            ProjectionElem::Deref => {}
            _ => last = None,
        }
    }
    last
}

fn local_name(body: &Body, local: LocalId) -> String {
    body.local_decl(local)
        .and_then(|decl| decl.name.clone())
        .unwrap_or_else(|| format!("_{}", local.0))
}

fn field_name(program: &Program, ty: Option<TyKind>, index: usize) -> Option<String> {
    struct_def(program, ty).and_then(|def| def.fields.get(index).map(|(name, _)| name.clone()))
}

fn field_ty(program: &Program, ty: Option<TyKind>, index: usize) -> Option<TyKind> {
    struct_def(program, ty).and_then(|def| def.fields.get(index).map(|(_, ty)| *ty))
}

fn struct_def(program: &Program, ty: Option<TyKind>) -> Option<&StructDef> {
    match ty? {
        TyKind::Struct(id) | TyKind::StructRef(id) | TyKind::StructMut(id) => program.structs.get(id),
        _ => None,
    }
}
