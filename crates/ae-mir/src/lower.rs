//! Lower checked, owned THIR to the MIR consumed by all three backends.
use crate::{
    AssertMessage, BasicBlockData, BasicBlockId, BinOp, Body, ConstFloat, ConstValue, Constant,
    LocalDecl, LocalId, LocalKind, Mutability, Operand, Place, Rvalue, Statement, StatementKind,
    SwitchTargets, Terminator, TerminatorKind as End, UnOp,
};
use ae_span::Span;
use ae_ty::thir::{
    ThirBinaryOp as B, ThirExpr as Expr, ThirExprKind as K, ThirLocal, ThirProgram, ThirStmt as S,
    ThirUnaryOp,
};
use ae_ty::{IntrinsicId, OrthoTyKind as T, TyId, TyKind};
use std::collections::HashMap;

fn concrete(program: &ThirProgram, id: TyId) -> Result<TyKind, String> {
    let ctx = &program.ty_ctx;
    Ok(match ctx.kind(id) {
        T::Int(i) => TyKind::Int(i),
        T::Float(f) => TyKind::Float(f),
        T::Adt(ae_ty::DefId::VECTOR, _) => {
            let element = ctx.vector_element(id).ok_or("invalid vector type")?;
            TyKind::Vector(element.0 as usize)
        }
        T::Adt(..) if program.enums.contains_key(&id) => TyKind::Enum("Enum", id.0 as usize),
        T::Adt(..) => TyKind::Struct(id.0 as usize),
        T::Ref(ae_ty::TyMut::Not, inner) if ctx.vector_element(inner).is_some() => {
            TyKind::VectorRef(ctx.vector_element(inner).unwrap().0 as usize)
        }
        T::Ref(ae_ty::TyMut::Not, inner) if matches!(ctx.kind(inner), T::Adt(..)) => {
            TyKind::StructRef(inner.0 as usize)
        }
        T::Ref(ae_ty::TyMut::Mut, inner) if matches!(ctx.kind(inner), T::Adt(..)) => {
            TyKind::StructMut(inner.0 as usize)
        }
        T::Array(element, len) => TyKind::ArrayOf(element.0 as usize, len),
        T::Bool => TyKind::Bool,
        T::Str => TyKind::String,
        T::Ref(ae_ty::TyMut::Not, inner) if ctx.kind(inner) == T::Str => TyKind::StrView,
        T::Unit => TyKind::Unit,
        T::Char => TyKind::Char,
        T::FnPtr(sig) => TyKind::Fn(sig.0 as usize),
        other => return Err(format!("unsupported THIR storage type {other:?}")),
    })
}

fn binary(op: B) -> Result<BinOp, String> {
    Ok(match op {
        B::Add => BinOp::Add,
        B::Sub => BinOp::Sub,
        B::Mul => BinOp::Mul,
        B::Div => BinOp::Div,
        B::Rem => BinOp::Rem,
        B::Eq => BinOp::Eq,
        B::Ne => BinOp::Ne,
        B::Lt => BinOp::Lt,
        B::Le => BinOp::Le,
        B::Gt => BinOp::Gt,
        B::Ge => BinOp::Ge,
        B::BitAnd => BinOp::BitAnd,
        B::BitOr => BinOp::BitOr,
        B::BitXor => BinOp::BitXor,
        B::Shl => BinOp::Shl,
        B::Shr => BinOp::Shr,
        B::And | B::Or => return Err("short circuit requires a branch".into()),
    })
}

#[derive(Clone, Copy)]
enum Cleanup<'a> {
    Drop(LocalId),
    Deferred(&'a Expr),
}

struct Lower<'a> {
    program: &'a ThirProgram,
    body: Body,
    current: BasicBlockId,
    slots: HashMap<ThirLocal, LocalId>,
    subjects: Vec<Place>,
    loops: Vec<(BasicBlockId, BasicBlockId, usize)>,
    cleanups: Vec<Cleanup<'a>>,
}
mod expressions;
mod patterns;

impl<'a> Lower<'a> {
    fn owns(&self, ty: TyKind) -> bool {
        ty.owned() && !matches!(ty,TyKind::Struct(id) if self.body.meta.copy_structs.contains(&id))
    }
    fn local(&mut self, ty: TyId, kind: LocalKind, span: &Span) -> Result<LocalId, String> {
        let id = LocalId(self.body.locals.len() as u32);
        let decl = LocalDecl::new(concrete(self.program, ty)?, Mutability::Mut, kind)
            .with_span(span.clone());
        if self.owns(decl.ty) && kind != LocalKind::ReturnPlace {
            self.cleanups.push(Cleanup::Drop(id));
        }
        self.body.locals.push(decl);
        Ok(id)
    }
    fn slot(&self, id: ThirLocal) -> Result<LocalId, String> {
        self.slots
            .get(&id)
            .copied()
            .ok_or_else(|| format!("missing THIR local {id:?}"))
    }
    fn new_block(&mut self) -> BasicBlockId {
        let id = BasicBlockId(self.body.basic_blocks.len() as u32);
        self.body
            .basic_blocks
            .push(BasicBlockData::new(vec![], None));
        id
    }
    fn end(&mut self, kind: End, span: &Span) {
        let block = &mut self.body.basic_blocks[self.current.index()];
        debug_assert!(block.terminator.is_none());
        block.terminator = Some(Terminator::with_span(kind, span.clone()));
    }
    fn assign(&mut self, id: LocalId, value: Rvalue, span: &Span) {
        self.body.basic_blocks[self.current.index()]
            .statements
            .push(Statement::with_span(
                StatementKind::Assign(Place::from_local(id), value),
                span.clone(),
            ));
    }
    fn branch(&mut self, c: &'a Expr) -> Result<(BasicBlockId, BasicBlockId), String> {
        let discr = self.operand(c)?;
        let yes = self.new_block();
        let no = self.new_block();
        self.end(
            End::SwitchInt {
                discr,
                targets: SwitchTargets::if_bool(yes, no),
            },
            &c.span,
        );
        Ok((yes, no))
    }
    fn logical(
        &mut self,
        e: &'a Expr,
        lhs: &'a Expr,
        rhs: &'a Expr,
        and: bool,
    ) -> Result<Operand, String> {
        let out = self.local(e.ty, LocalKind::Temp, &e.span)?;
        let (yes, no) = self.branch(lhs)?;
        let join = self.new_block();
        self.current = if and { no } else { yes };
        let skipped = Operand::Constant(Constant::new(TyKind::Bool, ConstValue::Bool(!and)));
        self.assign(out, Rvalue::Use(skipped), &lhs.span);
        self.end(End::Goto { target: join }, &lhs.span);
        self.current = if and { yes } else { no };
        let value = self.operand(rhs)?;
        self.assign(out, Rvalue::Use(value), &rhs.span);
        self.end(End::Goto { target: join }, &rhs.span);
        self.current = join;
        Ok(Operand::Copy(Place::from_local(out)))
    }
    fn release_from(&mut self, start: usize, span: &Span) -> Result<(), String> {
        // Retain the registrations while emitting a branch exit. Sibling
        // edges may still need the same sequence of cleanups.
        for i in (start..self.cleanups.len()).rev() {
            match self.cleanups[i] {
                Cleanup::Drop(id) => self.body.basic_blocks[self.current.index()]
                    .statements
                    .push(Statement::with_span(
                        StatementKind::Drop(Place::from_local(id)),
                        span.clone(),
                    )),
                Cleanup::Deferred(block) => {
                    if self.block(block)? {
                        return Err("control flow escapes a defer block".into());
                    }
                }
            }
        }
        Ok(())
    }
    // A closed block has no continuation. In particular, avoid constructing
    // a spurious return edge when both arms have already returned.
    fn block(&mut self, e: &'a Expr) -> Result<bool, String> {
        let mark = self.cleanups.len();
        let K::Block { stmts, tail: None } = &e.kind else {
            return Err("expected statement block".into());
        };
        let closed = self.statements(e, stmts)?;
        if !closed {
            self.release_from(mark, &e.span)?;
        }
        self.cleanups.truncate(mark);
        Ok(closed)
    }
    fn return_value(&mut self, v: &'a Expr) -> Result<(), String> {
        let value = self.moving(v)?;
        self.assign(LocalId(0), Rvalue::Use(value), &v.span);
        self.release_from(0, &v.span)?;
        self.end(End::Return, &v.span);
        Ok(())
    }
    fn statements(&mut self, e: &'a Expr, stmts: &'a [S]) -> Result<bool, String> {
        for stmt in stmts {
            match stmt {
                S::Propagate {
                    value,
                    success,
                    error,
                    failure,
                } => self.propagate(value, *success, *error, failure)?,
                S::Defer(body) => self.cleanups.push(Cleanup::Deferred(body)),
                S::Let { local, init } => {
                    let value = self.moving(init)?;
                    let id = self.local(init.ty, LocalKind::Var, &init.span)?;
                    self.assign(id, Rvalue::Use(value), &init.span);
                    self.slots.insert(*local, id);
                }
                S::Assign { place, op, value } => {
                    let Operand::Copy(dest) = self.operand(place)? else {
                        return Err("expected writable place".into());
                    };
                    self.check_subject(&dest)?;
                    let mut v = if matches!(op, Some(B::Add))
                        && self.program.ty_ctx.kind(place.ty) == T::Str
                    {
                        // Evaluate a borrowing RHS before replacing the old buffer.
                        let rhs = self.moving(value)?;
                        let result = Place::from_local(self.local(
                            place.ty,
                            LocalKind::Temp,
                            &place.span,
                        )?);
                        let next = self.new_block();
                        let id = ae_ty::DefId::runtime("str_concat");
                        self.end(
                            End::Call {
                                func: Operand::Constant(Constant::new(
                                    TyKind::Fn(0),
                                    ConstValue::FnDef(id),
                                )),
                                args: vec![Operand::Copy(dest.clone()), rhs],
                                destination: result.clone(),
                                target: Some(next),
                            },
                            &place.span,
                        );
                        self.current = next;
                        Operand::Move(result)
                    } else if let Some(op) = op {
                        // Reuse the checked destination, including its saved index.
                        let old = self.local(place.ty, LocalKind::Temp, &place.span)?;
                        self.assign(old, Rvalue::Use(Operand::Copy(dest.clone())), &place.span);
                        let rhs = self.operand(value)?;
                        let result = Rvalue::BinaryOp(
                            binary(*op)?,
                            Operand::Copy(Place::from_local(old)),
                            rhs,
                        );
                        self.body.basic_blocks[self.current.index()]
                            .statements
                            .push(Statement::with_span(
                                StatementKind::Assign(dest, result),
                                place.span.clone(),
                            ));
                        continue;
                    } else {
                        self.moving(value)?
                    };
                    if self.owns(concrete(self.program, place.ty)?) {
                        // Evaluate the RHS before releasing the overwritten slot.
                        let tmp = self.local(value.ty, LocalKind::Temp, &value.span)?;
                        self.assign(tmp, Rvalue::Use(v), &value.span);
                        self.body.basic_blocks[self.current.index()]
                            .statements
                            .push(Statement::with_span(
                                StatementKind::Drop(dest.clone()),
                                place.span.clone(),
                            ));
                        v = Operand::Move(Place::from_local(tmp));
                    }
                    self.body.basic_blocks[self.current.index()]
                        .statements
                        .push(Statement::with_span(
                            StatementKind::Assign(dest, Rvalue::Use(v)),
                            place.span.clone(),
                        ));
                }
                S::Return(Some(v)) => {
                    self.return_value(v)?;
                    return Ok(true);
                }
                S::Break(None) | S::Continue => {
                    let &(head, exit, mark) =
                        self.loops.last().ok_or("loop control outside loop")?;
                    self.release_from(mark, &e.span)?;
                    let target = if matches!(stmt, S::Continue) {
                        head
                    } else {
                        exit
                    };
                    self.end(End::Goto { target }, &e.span);
                    return Ok(true);
                }
                S::Expr(v) => match &v.kind {
                    K::Block { tail: None, .. } => {
                        if self.block(v)? {
                            return Ok(true);
                        }
                    }
                    K::Loop(inner) => {
                        let head = self.new_block();
                        let exit = self.new_block();
                        self.end(End::Goto { target: head }, &v.span);
                        self.loops.push((head, exit, self.cleanups.len()));
                        self.current = head;
                        if !self.block(inner)? {
                            self.end(End::Goto { target: head }, &v.span)
                        }
                        self.loops.pop();
                        self.current = exit;
                    }
                    K::Intrinsic {
                        id: IntrinsicId::Assert,
                        args,
                    } if args.len() == 1 => {
                        let cond = self.operand(&args[0])?;
                        let target = self.new_block();
                        self.end(
                            End::Assert {
                                cond,
                                expected: true,
                                msg: AssertMessage::Custom("assertion failed".into()),
                                target,
                            },
                            &v.span,
                        );
                        self.current = target;
                    }
                    K::Match { scrutinee, arms } => {
                        if self.match_arms(scrutinee, arms)? {
                            return Ok(true);
                        }
                    }
                    K::If {
                        cond,
                        then_branch,
                        else_branch,
                    } => {
                        let (yes, no) = self.branch(cond)?;
                        self.current = yes;
                        let y = self.block(then_branch)?;
                        let left = self.current;
                        self.current = no;
                        let n = if let Some(other) = else_branch {
                            self.block(other)?
                        } else {
                            false
                        };
                        let right = self.current;
                        if y && n {
                            return Ok(true);
                        }
                        let target = self.new_block();
                        for (closed, id) in [(y, left), (n, right)] {
                            if !closed {
                                self.current = id;
                                self.end(End::Goto { target }, &v.span)
                            }
                        }
                        self.current = target;
                    }
                    _ => {
                        let mark = self.cleanups.len();
                        self.operand(v)?;
                        self.release_from(mark, &v.span)?;
                        self.cleanups.truncate(mark);
                    }
                },
                _ => return Err("unsupported THIR statement".into()),
            }
        }
        Ok(false)
    }
}

/// Compile owned THIR through the same optimizer and borrow checker as the driver.
pub fn lower_thir(program: &ThirProgram) -> Result<crate::MirProgram, String> {
    let ctx = &program.ty_ctx;
    let mut meta = crate::ProgramMeta {
        intrinsics: program.runtime_calls.clone(),
        ..Default::default()
    };
    for (&ty, variants) in &program.enums {
        let layout = variants
            .iter()
            .map(|v| {
                v.payload
                    .iter()
                    .map(|&t| concrete(program, t))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        meta.enum_layouts.insert(ty.0 as usize, layout);
    }
    for (&ty, layout) in &program.structs {
        let id = ty.0 as usize;
        let fields = layout
            .fields
            .iter()
            .map(|(_, t)| concrete(program, *t))
            .collect::<Result<_, _>>()?;
        meta.struct_layouts.insert(id, fields);
        if layout.copy {
            meta.copy_structs.insert(id);
        }
    }
    for i in 0..ctx.len() {
        if let Some(element) = ctx.vector_element(TyId(i as u32)) {
            meta.vector_elems
                .insert(element.0 as usize, concrete(program, element)?);
        }
        if let T::FnPtr(id) = ctx.kind(TyId(i as u32)) {
            let sig = ctx.sig(id);
            let params = ctx
                .list(sig.params)
                .iter()
                .map(|&t| concrete(program, t))
                .collect::<Result<_, _>>()?;
            meta.fn_sigs
                .insert(id.0 as usize, (params, concrete(program, sig.ret)?));
        }
    }
    let meta = std::sync::Arc::new(meta);
    let mut bodies = vec![];
    for f in &program.bodies {
        let span = &f.body.span;
        let mut b = Lower {
            body: Body::with_meta(&f.name, f.params.len(), meta.clone()),
            program,
            current: BasicBlockId(0),
            slots: HashMap::new(),
            subjects: vec![],
            loops: vec![],
            cleanups: vec![],
        };
        b.body.def = Some(f.def);
        b.body.span = Some(span.clone());
        b.new_block();
        b.local(f.ret_ty, LocalKind::ReturnPlace, span)?;
        for &(slot, ty) in &f.params {
            let id = b.local(ty, LocalKind::Arg, span)?;
            b.slots.insert(slot, id);
        }
        if !b.block(&f.body)? {
            if ctx.kind(f.ret_ty) != T::Unit {
                return Err(format!("missing return in {}", f.name));
            }
            b.assign(
                LocalId(0),
                Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::Unit,
                    ConstValue::Unit,
                ))),
                span,
            );
            b.release_from(0, span)?;
            b.end(End::Return, span);
        }
        crate::validate(&b.body).map_err(|e| format!("invalid MIR for {}: {e:?}", f.name))?;
        bodies.push(b.body);
    }
    crate::optimize_and_check(&mut bodies, |body, errors| {
        let formatted = errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        format!("MIR borrow check failed for `{}`: {formatted}", body.name)
    })?;
    Ok(crate::MirProgram::new(meta, bodies))
}
