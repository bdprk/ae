use super::*;

pub(super) fn loan_is_view(program: &Program, body: &Body, loan: &Loan) -> bool {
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

pub(super) fn loan_from_view_intrinsic(body: &Body, loan: &Loan) -> bool {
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

pub(super) fn loan_holder<'a>(body: &'a Body, loan: &Loan) -> Option<&'a Place> {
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

pub(super) fn holder_feeds_named_view(body: &Body, holder: LocalId) -> bool {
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

pub(super) fn local_is_named_view(body: &Body, local: LocalId) -> bool {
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

pub(super) fn container_write(body: &Body, place: &Place) -> bool {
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

pub(super) fn borrow_of_moved(body: &Body, error: &BorrowError) -> bool {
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

pub(super) fn element_index_use(body: &Body, error: &BorrowError) -> bool {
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

pub(super) fn receiver_method_name<'a>(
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

pub(super) fn intrinsic_name<'a>(body: &'a Body, func: &ae_mir::Operand) -> Option<&'a str> {
    match func {
        ae_mir::Operand::Constant(constant) => match constant.value {
            ae_mir::ConstValue::FnDef(def) => body.meta.intrinsics.get(&def).map(String::as_str),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn moved_capture_call<'a>(
    program: &'a Program,
    body: &Body,
    error: &BorrowError,
    place: &Place,
) -> Option<&'a str> {
    let block = body.basic_blocks.get(error.location.block.index())?;
    if error.location.statement_index != block.statements.len() {
        return None;
    }
    let term = block.terminator.as_ref()?;
    let span = term.span.as_ref()?;
    let TerminatorKind::Call { func: ae_mir::Operand::Constant(c), args, .. } = &term.kind else {
        return None;
    };
    let ae_mir::ConstValue::FnDef(id) = c.value else { return None };
    let (name, captures) = program.ctx.closure_calls.get(&(id.0 as usize, span.line, span.column))?;
    args.iter().take(*captures)
        .any(|arg| matches!(arg, ae_mir::Operand::Move(p) if p == place))
        .then_some(name.as_str())
}

pub(super) fn self_assignment_move(body: &Body, error: &BorrowError, place: &Place) -> bool {
    drop_then_assign(body, error, place)
        && body
            .basic_blocks
            .get(error.location.block.index())
            .and_then(|block| block.statements.get(error.location.statement_index))
            .is_some_and(|stmt| matches!(stmt.kind, ae_mir::StatementKind::Drop(_)))
}

pub(super) fn moved_place(error: &BorrowError) -> Option<&Place> {
    match &error.kind {
        BorrowErrorKind::UseOfMoved { place }
        | BorrowErrorKind::UseOfMaybeUninitialized { place }
        | BorrowErrorKind::UseOfUninitialized { place }
        | BorrowErrorKind::PartialMove { place } => Some(place),
        _ => None,
    }
}

pub(super) fn binding_declared_here(program: &Program, body: &Body, place: &Place) -> Option<Span> {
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

pub(super) fn message_width(message: &str) -> usize {
    message
        .split('\'')
        .nth(1)
        .map(str::len)
        .filter(|len| *len > 0)
        .unwrap_or(1)
}

pub(super) fn fill_byte_range(span: &mut Span, width: usize) {
    if span.range.start != 0 || span.range.end != 0 {
        return;
    }
    let Some(file) = span.file.as_ref() else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(file) else {
        return;
    };
    fill_source_range(span, width, &text);
}

pub(super) fn fill_source_range(span: &mut Span, width: usize, text: &str) {
    let Some(start) = byte_offset(text, span.line, span.column) else {
        return;
    };
    let end = text.ceil_char_boundary((start + width).min(text.len()));
    span.range = start..end.max(start);
}

pub(super) fn byte_offset(text: &str, line: usize, column: usize) -> Option<usize> {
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

pub(super) fn drop_then_assign(body: &Body, error: &BorrowError, place: &Place) -> bool {
    let Some(block) = body.basic_blocks.get(error.location.block.index()) else {
        return false;
    };
    let next = error.location.statement_index + 1;
    match block.statements.get(next).map(|stmt| &stmt.kind) {
        Some(ae_mir::StatementKind::Assign(dest, _)) => dest.local == place.local,
        _ => false,
    }
}

pub(super) fn place_name(program: &Program, body: &Body, place: &Place) -> String {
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

pub(super) fn last_field_name(program: &Program, body: &Body, place: &Place) -> Option<String> {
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

pub(super) fn local_name(body: &Body, local: LocalId) -> String {
    body.local_decl(local)
        .and_then(|decl| decl.name.clone())
        .unwrap_or_else(|| format!("_{}", local.0))
}

pub(super) fn field_name(program: &Program, ty: Option<TyKind>, index: usize) -> Option<String> {
    struct_def(program, ty).and_then(|def| def.fields.get(index).map(|(name, _)| name.clone()))
}

pub(super) fn field_ty(program: &Program, ty: Option<TyKind>, index: usize) -> Option<TyKind> {
    struct_def(program, ty).and_then(|def| def.fields.get(index).map(|(_, ty)| *ty))
}

pub(super) fn struct_def(program: &Program, ty: Option<TyKind>) -> Option<&StructDef> {
    match ty? {
        TyKind::Struct(id) | TyKind::StructRef(id) | TyKind::StructMut(id) => program.structs.get(id),
        _ => None,
    }
}
