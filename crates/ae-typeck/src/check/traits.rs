//! Validate static trait implementations before selecting monomorphic calls.
use super::{DefId, OwnedHirModule, T, TyCtx, TyId, instances::Instances};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Traits {
    implementations: HashMap<(DefId, TyId), HashMap<String, DefId>>,
    bounds: HashMap<DefId, Vec<(usize, DefId, String)>>,
    pub targets: HashMap<DefId, TyId>,
}

impl Traits {
    pub fn require(&self, function: DefId, types: &[TyId]) -> Result<(), String> {
        for (index, id, name) in self.bounds.get(&function).into_iter().flatten() {
            if !self.implementations.contains_key(&(*id, types[*index])) {
                return Err(format!("type argument does not implement {name}"));
            }
        }
        Ok(())
    }

    pub fn bound_method(
        &self,
        function: DefId,
        types: &[TyId],
        name: &str,
    ) -> Result<Option<DefId>, String> {
        let mut found = None;
        for (index, id, _) in self.bounds.get(&function).into_iter().flatten() {
            if let Some(&method) = self.implementations[&(*id, types[*index])].get(name)
                && found.replace(method).is_some()
            {
                return Err(format!("ambiguous trait method {name}"));
            }
        }
        Ok(found)
    }

    pub fn concrete(
        &self,
        module: &OwnedHirModule,
        ty: TyId,
        name: &str,
    ) -> Result<Option<DefId>, String> {
        let mut found = None;
        for &id in module.visible.values() {
            if let Some(methods) = self.implementations.get(&(id, ty))
                && let Some(&method) = methods.get(name)
                && found.replace(method).is_some()
            {
                return Err(format!("ambiguous trait method {name}"));
            }
        }
        Ok(found)
    }
}

impl<'a> Instances<'a> {
    pub fn register_traits(
        &mut self,
        ctx: &mut TyCtx,
        modules: &'a [OwnedHirModule],
    ) -> Result<(), String> {
        let mut declarations = HashMap::new();
        for module in modules {
            for decl in &module.traits {
                if decl.name == "Drop" {
                    return Err("Drop is a built-in trait".into());
                }
                let mut names = HashSet::new();
                for method in &decl.methods {
                    if !names.insert(&method.name) || method.name == "main" {
                        return Err(format!("invalid or duplicate trait method {}", method.name));
                    }
                    if !method
                        .params
                        .first()
                        .is_some_and(|p| super::places::parameter(p).1 == "T")
                    {
                        return Err(format!("first parameter of {} must be T", method.name));
                    }
                    for text in method.params.iter().chain([&method.result]) {
                        if super::places::parameter(text).1 != "T" {
                            self.records.resolve(ctx, module, text, &HashMap::new())?;
                        }
                    }
                }
                declarations.insert(decl.def, (module, decl));
            }
        }
        for module in modules {
            let lookup = |name: &str| {
                module
                    .visible
                    .get(name)
                    .and_then(|id| declarations.get(id))
                    .copied()
                    .ok_or_else(|| format!("unknown trait {name}"))
            };
            for f in &module.functions {
                for (param, name) in &f.bounds {
                    let (_, decl) = lookup(name)?;
                    let index = f
                        .type_params
                        .iter()
                        .position(|p| p == param)
                        .ok_or("unknown bounded parameter")?;
                    self.traits.bounds.entry(f.def).or_default().push((
                        index,
                        decl.def,
                        name.clone(),
                    ));
                }
            }
            let functions: HashMap<_, _> = module.functions.iter().map(|f| (f.def, f)).collect();
            for implementation in &module.implementations {
                let (origin, decl) = lookup(&implementation.name)?;
                let target =
                    self.records
                        .resolve(ctx, module, &implementation.target, &HashMap::new())?;
                let local = matches!(ctx.kind(target), T::Adt(id, _) if std::ptr::eq(module, self.records.scopes.owner(id)));
                if !local && !std::ptr::eq(origin, module) {
                    return Err(format!(
                        "impl must live with trait {} or its type",
                        decl.name
                    ));
                }
                let key = (decl.def, target);
                if self.traits.implementations.contains_key(&key) {
                    return Err(format!(
                        "duplicate impl of {} for {}",
                        decl.name, implementation.target
                    ));
                }
                let mut methods = HashMap::new();
                let subst = HashMap::from([("T".to_owned(), target)]);
                for &id in &implementation.methods {
                    let f = functions[&id];
                    let expected = decl
                        .methods
                        .iter()
                        .find(|m| m.name == f.name)
                        .ok_or_else(|| format!("{} has no method {}", decl.name, f.name))?;
                    if methods.insert(f.name.clone(), id).is_some() {
                        return Err(format!("duplicate method {}", f.name));
                    }
                    let T::FnPtr(sig) = ctx.kind(self.globals[&id]) else {
                        return Err("expected trait function".into());
                    };
                    let actual = ctx.sig(sig).clone();
                    let params = expected
                        .params
                        .iter()
                        .map(|s| self.records.parameter(ctx, origin, s, &subst))
                        .collect::<Result<Vec<_>, _>>()?;
                    let result = self
                        .records
                        .resolve(ctx, origin, &expected.result, &subst)?;
                    if ctx.list(actual.params) != params || actual.ret != result {
                        return Err(format!("signature mismatch for {}::{}", decl.name, f.name));
                    }
                    self.traits.targets.insert(id, target);
                }
                for method in &decl.methods {
                    if !methods.contains_key(&method.name) {
                        return Err(format!("missing method {}::{}", decl.name, method.name));
                    }
                }
                self.traits.implementations.insert(key, methods);
            }
        }
        Ok(())
    }
}
