use crate::thir::*;
mod calls;
mod instances;
mod patterns;
mod places;
mod propagation;
mod records;
mod traits;
mod variants;
use ae_hir::{
    OwnedHirItemKind, OwnedHirModule,
    body::{Expr, Operator as O, Stmt, Value as V},
};
use ae_span::{LineIndex, Span};
use ae_ty::{
    DefId, FloatTy, IntTy, IntrinsicId, OrthoTyKind as T, TyCtx, TyId,
    op::{self, Scalar},
};
use instances::Instances;
use std::{collections::HashMap, ops::Range};

fn scalar(k: T) -> Option<Scalar> {
    Some(match k {
        T::Int(i) => Scalar::Int(i),
        T::Float(f) => Scalar::Float(f),
        T::Bool => Scalar::Bool,
        T::Char => Scalar::Char,
        _ => return None,
    })
}
fn kind(s: Scalar) -> T {
    match s {
        Scalar::Int(i) => T::Int(i),
        Scalar::Float(f) => T::Float(f),
        Scalar::Char => T::Char,
        Scalar::Bool => T::Bool,
    }
}
fn named(ctx: &mut TyCtx, name: &str) -> Result<TyId, String> {
    Ok(ctx.intern(match name.trim() {
        "()" => T::Unit,
        "string" => T::Str,
        n => kind(Scalar::from_spelling(n).ok_or_else(|| format!("unknown type '{n}'"))?),
    }))
}
fn binary(o: O) -> Result<ThirBinaryOp, String> {
    use ThirBinaryOp::*;
    Ok(match o {
        O::Plus => Add,
        O::Minus => Sub,
        O::Star => Mul,
        O::Slash => Div,
        O::Percent => Rem,
        O::EqEq => Eq,
        O::NotEq => Ne,
        O::Less => Lt,
        O::LessEq => Le,
        O::Greater => Gt,
        O::GreaterEq => Ge,
        O::Amp => BitAnd,
        O::Pipe => BitOr,
        O::Caret => BitXor,
        O::Shl => Shl,
        O::Shr => Shr,
        O::And => And,
        O::Or => Or,
        O::Bang => return Err("invalid binary operator".into()),
    })
}

/// Definition ownership is shared by signature resolution, layout and body checking.
struct Scopes<'a> {
    modules: &'a [OwnedHirModule],
    owners: HashMap<DefId, usize>,
    prelude: Vec<ae_hir::body::OwnedEnum>,
    next: u32,
}

impl<'a> Scopes<'a> {
    fn new(modules: &'a [OwnedHirModule]) -> Result<Self, String> {
        let mut owners = HashMap::new();
        for (index, module) in modules.iter().enumerate() {
            for id in module
                .functions
                .iter()
                .map(|f| f.def)
                .chain(module.enums.iter().map(|d| d.def))
                .chain(module.structs.iter().map(|d| d.def))
            {
                if owners.insert(id, index).is_some() {
                    return Err(format!("duplicate definition id {id:?}"));
                }
            }
        }
        let mut next = modules
            .iter()
            .try_fold(0u32, |n, m| n.checked_add(m.definition_count))
            .ok_or("definition limit exceeded")?;
        let prelude = propagation::prelude(&mut next)?;
        for d in &prelude {
            if owners.insert(d.def, 0).is_some() {
                return Err("duplicate prelude id".into());
            }
        }
        Ok(Self {
            modules,
            owners,
            prelude,
            next,
        })
    }

    fn owner(&self, id: DefId) -> &'a OwnedHirModule {
        &self.modules[self.owners[&id]]
    }
}

struct Checker<'a> {
    lines: &'a LineIndex<'a>,
    module: &'a OwnedHirModule,
    self_type: Option<TyId>,
    dispatch: Option<(DefId, Vec<TyId>)>,
    ctx: TyCtx,
    instances: Instances<'a>,
    subst: HashMap<String, TyId>,
    locals: HashMap<String, (ThirLocal, TyId, bool)>,
    next: u32,
    loop_depth: usize,
    in_defer: bool,
    runtime_calls: std::collections::BTreeMap<DefId, String>,
    function_name: &'a str,
    result: TyId,
}

mod expressions;

impl Checker<'_> {
    fn resolve_ty(&mut self, name: &str) -> Result<TyId, String> {
        if name.trim() == "Self" {
            return self.self_type.ok_or_else(|| "Self requires an impl".into());
        }
        if let Some(t) = self.subst.get(name.trim()) {
            return Ok(*t);
        }
        self.instances
            .records
            .check_visibility(self.module, name, self.subst.keys())?;
        self.instances
            .records
            .resolve(&mut self.ctx, self.module, name, &self.subst)
    }
    fn span(&self, r: &Range<usize>) -> Result<Span, String> {
        self.lines
            .span(r.clone())
            .ok_or_else(|| format!("invalid HIR span {r:?}"))
    }
    fn bind(&mut self, n: &str, t: TyId, m: bool) -> Result<ThirLocal, String> {
        if self.locals.contains_key(n) {
            return Err(format!("duplicate local '{n}'"));
        }
        let slot = ThirLocal(self.next);
        self.next += 1;
        self.locals.insert(n.to_owned(), (slot, t, m));
        Ok(slot)
    }
    fn expect(&self, t: TyId, v: &ThirExpr) -> Result<(), String> {
        if t == v.ty {
            Ok(())
        } else {
            Err(format!(
                "{}:{}: expected {:?}, found {:?}",
                v.span.line,
                v.span.column,
                self.ctx.kind(t),
                self.ctx.kind(v.ty)
            ))
        }
    }
    fn block(&mut self, body: &[Stmt], range: &Range<usize>) -> Result<(ThirExpr, bool), String> {
        use ThirExprKind as K;
        let first = self.next;
        let mut stmts = vec![];
        let mut returns = false;
        let unit = self.ctx.intern(T::Unit);
        let boolean = self.ctx.intern(T::Bool);
        for stmt in body {
            stmts.push(match stmt {
                Stmt::Propagate(binding, e) => self.propagate(binding.as_ref(), e)?,
                Stmt::Bind(n, m, annotation, e) => {
                    let expected = annotation
                        .as_ref()
                        .map(|name| self.resolve_ty(name))
                        .transpose()?;
                    let init = self.expr_with_expected(e, expected)?;
                    if *m && self.string_view(init.ty) {
                        return Err("string views must use an immutable let binding".into());
                    }
                    ThirStmt::Let {
                        local: self.bind(n, init.ty, *m)?,
                        init,
                    }
                }
                Stmt::Assign(dst, operator, e) => {
                    let place = if let V::Index(base, idx) = &dst.kind {
                        let base = self.expr(base)?;
                        let int = self.ctx.intern(T::Int(IntTy::I64));
                        let index = self.expr_with_expected(idx, Some(int))?;
                        let span = self.span(&dst.span)?;
                        if let Some(element) = self.ctx.vector_element(base.ty) {
                            if operator.is_some() {
                                return Err(
                                    "compound assignment to vector elements is unsupported".into(),
                                );
                            }
                            if !self.writable(&base) {
                                return Err("assignment target is not mutable".into());
                            }
                            // Check once before evaluating the RHS. A writable vector
                            // place has no effectful receiver to evaluate twice.
                            let checked = ThirExpr {
                                ty: int,
                                kind: self.runtime_call(
                                    "vec_check",
                                    vec![base.clone(), index],
                                    int,
                                    &span,
                                ),
                                span: span.clone(),
                            };
                            let value = self.vector_value(e, Some(element))?;
                            let kind = self.runtime_call(
                                "vec_store",
                                vec![base, checked, value],
                                element,
                                &span,
                            );
                            stmts.push(ThirStmt::Expr(ThirExpr {
                                ty: element,
                                span,
                                kind,
                            }));
                            continue;
                        }
                        let T::Array(element, _) = self.ctx.kind(base.ty) else {
                            return Err(
                                "indexed assignment requires an array or mutable vector".into()
                            );
                        };
                        ThirExpr {
                            ty: element,
                            span,
                            kind: K::Index {
                                base: Box::new(base),
                                index: Box::new(index),
                            },
                        }
                    } else {
                        self.expr(dst)?
                    };
                    if !self.writable(&place) {
                        return Err("assignment target is not mutable".into());
                    }
                    let value = self.expr_with_expected(e, Some(place.ty))?;
                    let op = if let Some(o) = operator {
                        if *o == O::Plus && self.ctx.kind(place.ty) == T::Str {
                            self.runtime_calls
                                .insert(DefId::runtime("str_concat"), "str_concat".into());
                        } else if !op::scalar_compound_assignment(
                            scalar(self.ctx.kind(place.ty)),
                            o,
                        ) {
                            return Err("invalid compound assignment for target type".into());
                        }
                        Some(binary(*o)?)
                    } else {
                        None
                    };
                    ThirStmt::Assign { place, op, value }
                }
                Stmt::Print(e) => {
                    let value = self.expr(e)?;
                    if scalar(self.ctx.kind(value.ty)).is_none() && !self.string_like(value.ty) {
                        return Err("print expects a scalar or string".into());
                    }
                    let span = value.span.clone();
                    let kind = self.runtime_call("print", vec![value], unit, &span);
                    ThirStmt::Expr(ThirExpr {
                        ty: unit,
                        span,
                        kind,
                    })
                }
                Stmt::Assert(e) => {
                    let v = self.expr(e)?;
                    self.expect(boolean, &v)?;
                    ThirStmt::Expr(ThirExpr {
                        ty: unit,
                        span: v.span.clone(),
                        kind: K::Intrinsic {
                            id: IntrinsicId::Assert,
                            args: vec![v],
                        },
                    })
                }
                Stmt::Effect(expr) => {
                    if let Some(edit) = self.vector_edit(expr)? {
                        ThirStmt::Expr(edit)
                    } else {
                        let value = self.expr(expr)?;
                        if !matches!(value.kind, K::Call { .. }) {
                            return Err("expected a call statement".into());
                        }
                        self.expect(unit, &value)?;
                        ThirStmt::Expr(value)
                    }
                }
                Stmt::Defer(items, range) => {
                    let saved = (self.loop_depth, self.in_defer);
                    self.loop_depth = 0;
                    self.in_defer = true;
                    let (cleanup, _) = self.block(items, range)?;
                    (self.loop_depth, self.in_defer) = saved;
                    ThirStmt::Defer(cleanup)
                }
                Stmt::Return(e) => {
                    if self.in_defer {
                        return Err("return cannot leave a defer block".into());
                    }
                    let v = self.expr_with_expected(e, Some(self.result))?;
                    returns = true;
                    ThirStmt::Return(Some(v))
                }
                Stmt::Scope(stmts, r) => {
                    let (inner, closed) = self.block(stmts, r)?;
                    returns |= closed;
                    ThirStmt::Expr(inner)
                }
                Stmt::Loop(stmts, r) => {
                    self.loop_depth += 1;
                    let (inner, _) = self.block(stmts, r)?;
                    self.loop_depth -= 1;
                    ThirStmt::Expr(ThirExpr {
                        ty: unit,
                        span: self.span(r)?,
                        kind: K::Loop(Box::new(inner)),
                    })
                }
                Stmt::Break | Stmt::Continue => {
                    if self.loop_depth == 0 {
                        return Err("loop control outside loop".into());
                    }
                    if matches!(stmt, Stmt::Break) {
                        ThirStmt::Break(None)
                    } else {
                        ThirStmt::Continue
                    }
                }
                Stmt::Match(subject, arms, r) => {
                    let (value, closed) = self.check_match(subject, arms, r)?;
                    returns |= closed;
                    ThirStmt::Expr(value)
                }
                Stmt::If(c, a, b, r) => {
                    let cond = Box::new(self.expr(c)?);
                    self.expect(boolean, &cond)?;
                    let (yes, y) = self.block(a, r)?;
                    let (no, n) = self.block(b, r)?;
                    returns |= y && n;
                    ThirStmt::Expr(ThirExpr {
                        ty: unit,
                        span: self.span(r)?,
                        kind: K::If {
                            cond,
                            then_branch: Box::new(yes),
                            else_branch: (!b.is_empty()).then(|| Box::new(no)),
                        },
                    })
                }
            })
        }
        self.locals.retain(|_, v| v.0.0 < first);
        Ok((
            ThirExpr {
                ty: self.ctx.intern(if returns { T::Never } else { T::Unit }),
                span: self.span(range)?,
                kind: K::Block { stmts, tail: None },
            },
            returns,
        ))
    }
}

/// Register all signatures before checking calls, including recursive ones.
pub fn check_module(module: &OwnedHirModule) -> Result<ThirProgram, String> {
    check_package(std::slice::from_ref(module))
}

/// Modules are in import post-order with package-wide definition ids.
pub fn check_package(modules: &[OwnedHirModule]) -> Result<ThirProgram, String> {
    let lines: Vec<_> = modules
        .iter()
        .map(|m| LineIndex::new(Some(&m.file), &m.source))
        .collect();
    let scopes = Scopes::new(modules)?;
    let mut ctx = TyCtx::new();
    let unit = ctx.intern(T::Unit);
    let mut ck = Checker {
        self_type: None,
        dispatch: None,
        module: modules.first().ok_or("empty package")?,
        lines: &lines[0],
        ctx,
        instances: Instances::new(&scopes)?,
        subst: HashMap::new(),
        locals: HashMap::new(),
        next: 0,
        loop_depth: 0,
        in_defer: false,
        runtime_calls: Default::default(),
        function_name: "",
        result: unit,
    };
    for module in modules {
        if module
            .items
            .iter()
            .filter(|item| item.kind != OwnedHirItemKind::Impl)
            .count()
            != module
                .functions
                .iter()
                .filter(|f| f.owner.is_none() && !f.trait_method)
                .count()
                + module.enums.len()
                + module.structs.len()
                + module.traits.len()
            || module.items.iter().any(|i| {
                !matches!(
                    i.kind,
                    OwnedHirItemKind::Function
                        | OwnedHirItemKind::Enum
                        | OwnedHirItemKind::Struct
                        | OwnedHirItemKind::Impl
                        | OwnedHirItemKind::Trait
                )
            })
        {
            return Err("expected a source-backed module of functions".into());
        }
        ck.instances.register_roots(&mut ck.ctx, module)?;
    }
    ck.instances.register_traits(&mut ck.ctx, modules)?;
    let mut bodies = vec![];
    while let Some(instance) = ck.instances.pending.pop_front() {
        let f = instance.function;
        let owner = scopes.owners[&f.def];
        ck.lines = &lines[owner];
        let module = &modules[owner];
        ck.module = module;
        ck.function_name = &f.name;
        ck.self_type = if let Some(owner) = f.owner {
            let records = &mut ck.instances.records;
            let args = f.type_params.iter().map(|p| instance.subst[p]).collect();
            Some(records.instantiate(&mut ck.ctx, owner, args)?)
        } else {
            ck.instances.traits.targets.get(&f.def).copied()
        };
        ck.dispatch = (!f.bounds.is_empty()).then(|| {
            (
                f.def,
                f.type_params.iter().map(|p| instance.subst[p]).collect(),
            )
        });
        ck.locals.clear();
        ck.subst = instance.subst;
        ck.next = 0;
        let sig = ck.ctx.sig(instance.sig).clone();
        ck.result = sig.ret;
        let mut params = vec![];
        for (i, (n, _, m)) in f.params.iter().enumerate() {
            let t = ck.ctx.list(sig.params)[i];
            params.push((ck.bind(n, t, *m)?, t));
        }
        let (body, returns) = ck
            .block(&f.body, &f.span)
            .map_err(|e| format!("{}: {}: {e}", module.file, f.name))?;
        if !returns && sig.ret != unit {
            return Err(format!("{}: missing return", f.name));
        }
        bodies.push(ThirBody {
            def: instance.def,
            name: instance.name,
            params,
            ret_ty: sig.ret,
            body,
        });
    }
    Ok(ThirProgram {
        ty_ctx: ck.ctx,
        enums: ck.instances.records.variants,
        structs: ck.instances.records.layouts,
        runtime_calls: ck.runtime_calls,
        bodies,
    })
}
