//! Register concrete signatures before checking bodies. Recursive calls
//! reuse a pending instance without recursing on the Rust stack.
use super::{T, scalar};
use ae_hir::{OwnedHirModule, body::OwnedFunction};
use ae_ty::{DefId, FnSigId, TyCtx, TyId};
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) struct Instance<'a> {
    pub function: &'a OwnedFunction,
    pub def: DefId,
    pub name: String,
    pub sig: FnSigId,
    pub subst: HashMap<String, TyId>,
}

pub(super) struct Instances<'a> {
    pub traits: super::traits::Traits,
    pub records: super::records::Records<'a>,
    templates: HashMap<DefId, &'a OwnedFunction>,
    symbols: HashMap<DefId, String>,
    pub methods: HashMap<DefId, HashMap<&'a str, &'a OwnedFunction>>,
    cache: HashMap<(DefId, Vec<TyId>), (DefId, TyId)>,
    next: u32,
    pub globals: HashMap<DefId, TyId>,
    pub pending: VecDeque<Instance<'a>>,
}
impl<'a> Instances<'a> {
    pub fn new(scopes: &'a super::Scopes<'a>) -> Result<Self, String> {
        let modules = scopes.modules;
        let mut templates = HashMap::new();
        let mut names = HashSet::new();
        let mut repeated = HashSet::new();
        for f in modules.iter().flat_map(|m| &m.functions) {
            if !names.insert(&f.name) {
                repeated.insert(&f.name);
            }
        }
        let mut symbols = HashMap::new();
        let mut methods: HashMap<DefId, HashMap<&str, &OwnedFunction>> = HashMap::new();
        let records = super::records::Records::new(scopes)?;
        for (i, module) in modules.iter().enumerate() {
            for f in &module.functions {
                let symbol = if f.trait_method {
                    format!("trait#{}#{}", f.def.0, f.name)
                } else if let Some(owner) = f.owner {
                    let (name, params, collision) = if let Some(d) = records.enums.get(&owner) {
                        (
                            &d.name,
                            &d.type_params,
                            d.variants.iter().any(|v| v.name == f.name),
                        )
                    } else {
                        let d = records.defs.get(&owner).ok_or("unknown impl owner")?;
                        (
                            &d.name,
                            &d.type_params,
                            d.fields.iter().any(|(n, _)| *n == f.name),
                        )
                    };
                    if params.len() != f.type_params.len() {
                        return Err(format!("wrong impl parameter count for {name}"));
                    }
                    if collision {
                        return Err(format!(
                            "method {} collides with a field or variant",
                            f.name
                        ));
                    }
                    if methods
                        .entry(owner)
                        .or_default()
                        .insert(&f.name, f)
                        .is_some()
                    {
                        return Err(format!("duplicate inherent method {}", f.name));
                    }
                    format!("method#{}#{}", owner.0, f.name)
                } else if i + 1 != modules.len() && (f.name == "main" || repeated.contains(&f.name))
                {
                    format!("{}#{}", f.name, f.def.0)
                } else {
                    f.name.clone()
                };
                symbols.insert(f.def, symbol);
                if !f.type_params.is_empty() {
                    if f.name == "main" {
                        return Err("main cannot be generic".into());
                    }
                    if f.type_params.iter().collect::<HashSet<_>>().len() != f.type_params.len() {
                        return Err(format!("duplicate type parameter in {}", f.name));
                    }
                    templates.insert(f.def, f);
                }
            }
        }
        Ok(Self {
            traits: Default::default(),
            records,
            symbols,
            methods,
            templates,
            cache: HashMap::new(),
            next: scopes.next,
            globals: HashMap::new(),
            pending: VecDeque::new(),
        })
    }

    pub fn register_roots(
        &mut self,
        ctx: &mut TyCtx,
        module: &'a OwnedHirModule,
    ) -> Result<(), String> {
        for d in &module.enums {
            for ty in d.variants.iter().flat_map(|v| &v.payload) {
                self.records
                    .check_visibility(module, ty, d.type_params.iter())?;
            }
            if d.type_params.is_empty() {
                self.records
                    .resolve(ctx, module, &d.name, &HashMap::new())?;
            }
        }
        for d in &module.structs {
            for (_, ty) in &d.fields {
                self.records
                    .check_visibility(module, ty, d.type_params.iter())?;
            }
            if d.type_params.is_empty() {
                self.records
                    .resolve(ctx, module, &d.name, &HashMap::new())?;
            }
        }
        for f in &module.functions {
            for ty in f
                .params
                .iter()
                .map(|p| super::places::parameter(&p.1).1)
                .chain([f.result.as_str()])
            {
                self.records
                    .check_visibility(module, ty, f.type_params.iter())?;
            }
            if self.templates.contains_key(&f.def) {
                continue;
            }
            let ty = self.enqueue(ctx, f, f.def, self.symbols[&f.def].clone(), HashMap::new())?;
            self.globals.insert(f.def, ty);
        }
        Ok(())
    }

    fn enqueue(
        &mut self,
        ctx: &mut TyCtx,
        function: &'a OwnedFunction,
        def: DefId,
        name: String,
        subst: HashMap<String, TyId>,
    ) -> Result<TyId, String> {
        let owner = self.records.scopes.owner(function.def);
        let params = function
            .params
            .iter()
            .map(|p| self.records.parameter(ctx, owner, &p.1, &subst))
            .collect::<Result<_, _>>()?;
        let ret = self.records.resolve(ctx, owner, &function.result, &subst)?;
        let sig = ctx.intern_sig(params, ret);
        self.pending.push_back(Instance {
            function,
            def,
            name,
            sig,
            subst,
        });
        Ok(ctx.intern(T::FnPtr(sig)))
    }

    pub fn explicit(
        &mut self,
        ctx: &mut TyCtx,
        module: &OwnedHirModule,
        name: &str,
        types: Vec<TyId>,
    ) -> Result<(DefId, TyId), String> {
        let f = self
            .template(module, name)
            .ok_or_else(|| format!("'{name}' is not a generic function"))?;
        self.specialize(ctx, f, types)
    }

    pub fn specialize(
        &mut self,
        ctx: &mut TyCtx,
        f: &'a OwnedFunction,
        types: Vec<TyId>,
    ) -> Result<(DefId, TyId), String> {
        let name = &f.name;
        if types.len() != f.type_params.len() {
            return Err(format!(
                "{name} expects {} type arguments, found {}",
                f.type_params.len(),
                types.len()
            ));
        }
        self.traits.require(f.def, &types)?;
        let key = (f.def, types);
        if let Some(&existing) = self.cache.get(&key) {
            return Ok(existing);
        }
        // Without a bound, polymorphic recursion can produce infinitely many
        // distinct function pointer types even with a finite source program.
        if self.cache.len() >= 4096 || self.next >= 0x8000_0000 {
            return Err(format!("generic instantiation limit exceeded in {name}"));
        }
        let def = DefId(self.next);
        self.next += 1;
        let labels = key
            .1
            .iter()
            .map(|&id| match ctx.kind(id) {
                T::Str => "string".to_owned(),
                T::Unit => "unit".to_owned(),
                ty => scalar(ty)
                    .map(|s| s.spelling().to_owned())
                    .unwrap_or_else(|| format!("ty{}", id.0)),
            })
            .collect::<Vec<_>>();
        let symbol = format!("{}[{}]", self.symbols[&f.def], labels.join(","));
        let subst = f
            .type_params
            .iter()
            .cloned()
            .zip(key.1.iter().copied())
            .collect();
        let ty = self.enqueue(ctx, f, def, symbol, subst)?;
        self.cache.insert(key, (def, ty));
        Ok((def, ty))
    }

    pub fn template(&self, module: &OwnedHirModule, name: &str) -> Option<&'a OwnedFunction> {
        self.templates.get(module.visible.get(name)?).copied()
    }
}
