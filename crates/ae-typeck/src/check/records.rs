//! Instantiate nominal types once per concrete argument list.
use super::{Checker, Expr, T, ThirExpr, V, named};
use crate::thir::{ThirExprKind as K, ThirStruct};
use ae_hir::{
    OwnedHirModule,
    body::{OwnedEnum, OwnedStruct},
};
use ae_ty::DefId;
use ae_ty::{TyCtx, TyId};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) struct Records<'a> {
    pub enums: HashMap<DefId, &'a OwnedEnum>,
    pub variants: BTreeMap<TyId, Vec<crate::thir::ThirVariant>>,
    pub defs: HashMap<DefId, &'a OwnedStruct>,
    pub scopes: &'a super::Scopes<'a>,
    pub layouts: BTreeMap<TyId, ThirStruct>,
}

pub(super) fn application(text: &str) -> Result<(&str, Vec<&str>), String> {
    let text = text.trim();
    let Some((name, rest)) = text.split_once('[') else {
        return Ok((text, vec![]));
    };
    let rest = rest
        .strip_suffix(']')
        .ok_or("unclosed type argument list")?;
    let mut start = 0;
    let mut depth = 0;
    let mut args = vec![];
    for (i, c) in rest.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            ',' if depth == 0 => {
                args.push(rest[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        if !(0..=64).contains(&depth) {
            return Err("invalid type nesting".into());
        }
    }
    if depth != 0 {
        return Err("unbalanced type arguments".into());
    }
    args.push(rest[start..].trim());
    Ok((name.trim(), args))
}

// Each completed task leaves one type on the value stack. Type arguments
// use the caller's bindings, while fields use the instantiated declaration's.
enum Task<'a> {
    Resolve(&'a str, &'a OwnedHirModule),
    Apply(DefId, usize),
    FinishEnum(&'a OwnedEnum, TyId, usize),
    Finish(&'a OwnedStruct, TyId),
}

impl<'a> Records<'a> {
    pub fn new(scopes: &'a super::Scopes<'a>) -> Result<Self, String> {
        let mut defs = HashMap::new();
        for d in scopes.modules.iter().flat_map(|m| &m.structs) {
            if defs.insert(d.def, d).is_some() {
                return Err(format!("duplicate struct {}", d.name));
            }
            if d.type_params.iter().collect::<HashSet<_>>().len() != d.type_params.len() {
                return Err(format!("duplicate type parameter in {}", d.name));
            }
            let mut fields = HashSet::new();
            for (n, _) in &d.fields {
                if !fields.insert(n) {
                    return Err(format!("duplicate field {n}"));
                }
            }
        }
        let mut enums = HashMap::new();
        for d in scopes
            .modules
            .iter()
            .flat_map(|m| &m.enums)
            .chain(&scopes.prelude)
        {
            if defs.contains_key(&d.def) || enums.insert(d.def, d).is_some() {
                return Err(format!("duplicate enum {}", d.name));
            }
            if d.type_params.iter().collect::<HashSet<_>>().len() != d.type_params.len() {
                return Err(format!("duplicate type parameter in {}", d.name));
            }
            let mut names = HashSet::new();
            for v in &d.variants {
                if !names.insert(&v.name) {
                    return Err(format!("duplicate variant {}", v.name));
                }
            }
        }
        Ok(Self {
            enums,
            variants: BTreeMap::new(),
            defs,
            scopes,
            layouts: BTreeMap::new(),
        })
    }
    pub(super) fn builtin_result(
        &mut self,
        ctx: &mut TyCtx,
        success: TyId,
    ) -> Result<TyId, String> {
        let def = self
            .scopes
            .prelude
            .iter()
            .find(|d| d.name == "Result")
            .ok_or("missing prelude Result")?
            .def;
        let error = ctx.intern(T::Str);
        self.instantiate(ctx, def, vec![success, error])
    }

    pub(super) fn nominal(&self, module: &OwnedHirModule, name: &str) -> Option<DefId> {
        if matches!(name, "Vec" | "vec") && !module.visible.contains_key(name) {
            return Some(DefId::VECTOR);
        }
        let builtin = if module.result_alias(name).is_some() {
            "Result"
        } else {
            name
        };
        let id = module.visible.get(name).copied().or_else(|| {
            self.scopes
                .prelude
                .iter()
                .find(|d| d.name == builtin)
                .map(|d| d.def)
        })?;
        (self.defs.contains_key(&id) || self.enums.contains_key(&id)).then_some(id)
    }
    fn lookup(&self, module: &OwnedHirModule, name: &str) -> Option<&'a OwnedStruct> {
        self.defs.get(module.visible.get(name)?).copied()
    }

    // Check explicit spellings in the declaring scope, before substitutions.
    // Inferred types may include private implementation details of the callee.
    pub fn check_visibility<'b>(
        &self,
        module: &ae_hir::OwnedHirModule,
        text: &str,
        params: impl Iterator<Item = &'b String> + Clone,
    ) -> Result<(), String> {
        let mut pending = vec![text];
        while let Some(text) = pending.pop() {
            let (name, args) = application(text)?;
            if self.nominal(module, name).is_none()
                && !matches!(name, "()" | "string")
                && ae_ty::op::Scalar::from_spelling(name).is_none()
                && !params.clone().any(|p| p == name)
            {
                return Err(format!("{}: unknown struct {name}", module.file));
            }
            pending.extend(args);
        }
        Ok(())
    }

    pub fn parameter(
        &mut self,
        ctx: &mut TyCtx,
        module: &OwnedHirModule,
        text: &str,
        subst: &HashMap<String, TyId>,
    ) -> Result<TyId, String> {
        let (borrow, inner) = super::places::parameter(text);
        let ty = self.resolve(ctx, module, inner, subst)?;
        if let Some(mode) = borrow {
            if !self.layouts.contains_key(&ty)
                && !(mode == ae_ty::TyMut::Not
                    && (ctx.kind(ty) == T::Str || ctx.vector_element(ty).is_some()))
            {
                return Err(format!(
                    "expected a struct or shared string reference, found {text}"
                ));
            }
            return Ok(ctx.mk_ref(mode, ty));
        }
        Ok(ty)
    }

    pub fn resolve(
        &mut self,
        ctx: &mut TyCtx,
        module: &OwnedHirModule,
        text: &str,
        subst: &HashMap<String, TyId>,
    ) -> Result<TyId, String> {
        self.evaluate(ctx, Task::Resolve(text, module), vec![], subst)
    }

    pub fn instantiate(
        &mut self,
        ctx: &mut TyCtx,
        decl: DefId,
        args: Vec<TyId>,
    ) -> Result<TyId, String> {
        self.evaluate(ctx, Task::Apply(decl, args.len()), args, &HashMap::new())
    }

    fn evaluate(
        &mut self,
        ctx: &mut TyCtx,
        first: Task<'_>,
        mut values: Vec<TyId>,
        outer: &HashMap<String, TyId>,
    ) -> Result<TyId, String> {
        let mut tasks = vec![first];
        let mut active = HashSet::new();
        let mut bindings = Vec::<HashMap<String, TyId>>::new();
        while let Some(task) = tasks.pop() {
            match task {
                Task::Resolve(text, scope) => {
                    let (name, parts) = application(text)?;
                    if parts.is_empty() {
                        if let Some(&id) = bindings.last().unwrap_or(outer).get(name) {
                            values.push(id);
                            continue;
                        }
                        if self.nominal(scope, name).is_none() {
                            values.push(named(ctx, name)?);
                            continue;
                        }
                    }
                    let decl = self
                        .nominal(scope, name)
                        .ok_or_else(|| format!("unknown struct {name}"))?;
                    if let Some(ok) = scope.result_alias(name) {
                        if !parts.is_empty() {
                            return Err(format!("result alias {name} takes no type arguments"));
                        }
                        values.push(named(ctx, ok)?);
                        values.push(ctx.intern(T::Str));
                        tasks.push(Task::Apply(decl, 2));
                        continue;
                    }
                    tasks.push(Task::Apply(decl, parts.len()));
                    tasks.extend(parts.into_iter().rev().map(|t| Task::Resolve(t, scope)));
                }
                Task::Apply(DefId::VECTOR, count) => {
                    let element = match count {
                        0 => ctx.intern(T::Int(ae_ty::IntTy::I64)),
                        1 => values.pop().ok_or("missing vector element type")?,
                        _ => return Err("Vec expects one element type".into()),
                    };
                    values.push(ctx.mk_vector(element));
                }
                Task::Apply(def, count) => {
                    let (name, params) = if let Some(d) = self.enums.get(&def) {
                        (&d.name, &d.type_params)
                    } else {
                        let d = self.defs.get(&def).ok_or("unknown nominal type")?;
                        (&d.name, &d.type_params)
                    };
                    if count != params.len() {
                        return Err(format!("wrong type argument count for {name}"));
                    }
                    let args = values.split_off(values.len() - count);
                    let id = ctx.mk_adt(def, args.clone());
                    if self.layouts.contains_key(&id) || self.variants.contains_key(&id) {
                        values.push(id);
                        continue;
                    }
                    if !active.insert(def) {
                        return Err(format!("recursive inline layout for {name}"));
                    }
                    bindings.push(params.iter().cloned().zip(args).collect());
                    if let Some(&d) = self.enums.get(&def) {
                        tasks.push(Task::FinishEnum(d, id, values.len()));
                        let scope = self.scopes.owner(def);
                        tasks.extend(
                            d.variants
                                .iter()
                                .flat_map(|v| &v.payload)
                                .rev()
                                .map(|t| Task::Resolve(t, scope)),
                        );
                        continue;
                    }
                    let d = self.defs[&def];
                    tasks.push(Task::Finish(d, id));
                    tasks.extend(
                        d.fields
                            .iter()
                            .rev()
                            .map(|(_, spelling)| Task::Resolve(spelling, self.scopes.owner(d.def))),
                    );
                }
                Task::FinishEnum(d, id, start) => {
                    let mut types = values.drain(start..);
                    let variants = d
                        .variants
                        .iter()
                        .map(|v| crate::thir::ThirVariant {
                            name: v.name.clone(),
                            payload: types.by_ref().take(v.payload.len()).collect(),
                        })
                        .collect();
                    drop(types);
                    self.variants.insert(id, variants);
                    active.remove(&d.def);
                    bindings.pop();
                    values.push(id);
                }
                Task::Finish(d, id) => {
                    let types = values.split_off(values.len() - d.fields.len());
                    let mut fields = Vec::with_capacity(types.len());
                    for ((field, _), ty) in d.fields.iter().zip(types) {
                        if d.copy
                            && (matches!(ctx.kind(ty), T::Str)
                                || self.variants.contains_key(&ty)
                                || self.layouts.get(&ty).is_some_and(|d| !d.copy))
                        {
                            return Err(format!("non-copy field {field} in {}", d.name));
                        }
                        fields.push((field.clone(), ty));
                    }
                    self.layouts.insert(
                        id,
                        ThirStruct {
                            fields,
                            copy: d.copy,
                        },
                    );
                    active.remove(&d.def);
                    bindings.pop();
                    values.push(id);
                }
            }
        }
        debug_assert_eq!(values.len(), 1);
        values.pop().ok_or_else(|| "missing resolved type".into())
    }

    pub fn collect_types(
        &self,
        ctx: &TyCtx,
        owner: DefId,
        pattern: &str,
        actual: TyId,
        params: &[String],
        subst: &mut HashMap<String, TyId>,
    ) -> Result<(), String> {
        let (borrow, pattern) = super::places::parameter(pattern);
        let actual = if let Some(mode) = borrow {
            match ctx.kind(actual) {
                T::Ref(m, inner) if m == mode => inner,
                _ => return Err("reference argument mismatch".into()),
            }
        } else {
            actual
        };
        let (name, args) = application(pattern)?;
        if args.is_empty() && params.iter().any(|p| p == name) {
            if subst
                .insert(name.to_string(), actual)
                .is_some_and(|t| t != actual)
            {
                return Err(format!("conflicting types for {name}"));
            }
        } else if !args.is_empty() {
            let T::Adt(def, list) = ctx.kind(actual) else {
                return Err(format!("expected {name}"));
            };
            if self.nominal(self.scopes.owner(owner), name) != Some(def)
                || args.len() != ctx.list(list).len()
            {
                return Err(format!("expected {name}"));
            }
            for (p, &t) in args.iter().zip(ctx.list(list)) {
                self.collect_types(ctx, owner, p, t, params, subst)?;
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    /// Push a known parameter or field type into a nested expression.
    /// Otherwise learn missing bindings from its inferred type.
    pub(super) fn check_argument(
        &mut self,
        expr: &Expr,
        owner: DefId,
        pattern: &str,
        parameters: &[String],
        inferred: &mut HashMap<String, TyId>,
    ) -> Result<ThirExpr, String> {
        let mut pending = vec![super::places::parameter(pattern).1];
        while let Some(text) = pending.pop() {
            let (name, args) = application(text)?;
            if parameters.iter().any(|p| p == name) && !inferred.contains_key(name) {
                let value = self.expr(expr)?;
                self.instances
                    .records
                    .collect_types(&self.ctx, owner, pattern, value.ty, parameters, inferred)?;
                return Ok(value);
            }
            pending.extend(args);
        }
        let ty = self.instances.records.parameter(
            &mut self.ctx,
            self.instances.records.scopes.owner(owner),
            pattern,
            inferred,
        )?;
        self.expr_with_expected(expr, Some(ty))
    }

    pub(super) fn record(
        &mut self,
        target: &Expr,
        fields: &[(String, Expr)],
        expected: Option<TyId>,
    ) -> Result<(TyId, K), String> {
        let (name, explicit) = match &target.kind {
            V::Name(n) => (n, None),
            V::Specialize(n, ts) => (n, Some(ts)),
            _ => return Err("expected struct name".into()),
        };
        let records = &self.instances.records;
        let decl = if name == "Self" {
            self.self_type.and_then(|ty| match self.ctx.kind(ty) {
                T::Adt(id, _) => records.defs.get(&id).copied(),
                _ => None,
            })
        } else {
            records.lookup(self.module, name)
        }
        .ok_or_else(|| format!("unknown struct {name}"))?;
        let mut values = vec![None; decl.fields.len()];
        let mut inferred = HashMap::new();
        if let Some(names) = explicit {
            if names.len() != decl.type_params.len() {
                return Err(format!("wrong type argument count for {name}"));
            }
            for (param, arg) in decl.type_params.iter().zip(names) {
                inferred.insert(param.clone(), self.resolve_ty(arg)?);
            }
        } else if let Some(ty) = if name == "Self" {
            self.self_type
        } else {
            expected
        } && let T::Adt(def, list) = self.ctx.kind(ty)
            && def == decl.def
        {
            inferred.extend(
                decl.type_params
                    .iter()
                    .cloned()
                    .zip(self.ctx.list(list).iter().copied()),
            );
        }
        for (n, e) in fields {
            let i = decl
                .fields
                .iter()
                .position(|f| f.0 == *n)
                .ok_or_else(|| format!("unknown field {name}.{n}"))?;
            if values[i].is_some() {
                return Err(format!("duplicate field {name}.{n}"));
            }
            values[i] = Some(self.check_argument(
                e,
                decl.def,
                &decl.fields[i].1,
                &decl.type_params,
                &mut inferred,
            )?);
        }
        let args = decl
            .type_params
            .iter()
            .map(|p| {
                inferred
                    .get(p)
                    .copied()
                    .ok_or_else(|| format!("cannot infer {p} for {name}"))
            })
            .collect::<Result<_, _>>()?;
        let ty = self
            .instances
            .records
            .instantiate(&mut self.ctx, decl.def, args)?;
        let layout = &self.instances.records.layouts[&ty];
        let fields = values
            .into_iter()
            .zip(&layout.fields)
            .map(|(v, (n, t))| {
                let v = v.ok_or_else(|| format!("missing field {name}.{n}"))?;
                self.expect(*t, &v)?;
                Ok(v)
            })
            .collect::<Result<Vec<ThirExpr>, String>>()?;
        Ok((
            ty,
            K::Aggregate {
                def: decl.def,
                variant: None,
                fields,
            },
        ))
    }
}
