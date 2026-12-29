//! Bounded expression shape inference and scalar operator checking.

use crate::body::lower_operator;
use ae_syntax::declaration::DeclarationKind;
use ae_syntax::expression::{Expression, ExpressionKind};
use ae_syntax::Kind;

use crate::resolver::typecheck::{self, Scalar};
use crate::resolver::types::{classify, TypeSpelling};
use crate::resolver::{DefId, DefKind};

use super::{ExpressionType, Walker};

impl Walker<'_> {
    /// The shape an initializer carries, as far as the bounded inference
    /// subset can see (ADR-0229 slice 1). `None` is honest `deferred`:
    /// the initializer needs a rule the subset does not have yet. `root`
    /// is what the walk resolved the initializer's root name to - a
    /// copied binding's def or a called function's def.
    pub(super) fn infer_expression(&mut self, expression: &Expression) -> Option<TypeSpelling> {
        match &expression.kind {
            ExpressionKind::Atom(Kind::Number(_)) => Some(TypeSpelling::Primitive("i64")),
            ExpressionKind::Atom(Kind::Float(_)) => Some(TypeSpelling::Primitive("f64")),
            ExpressionKind::Atom(Kind::Text(_)) => Some(TypeSpelling::Primitive("string")),
            ExpressionKind::Atom(Kind::Char(_)) => Some(TypeSpelling::Primitive("char")),
            ExpressionKind::Atom(Kind::True) | ExpressionKind::Atom(Kind::False) => {
                Some(TypeSpelling::Primitive("bool"))
            }
            ExpressionKind::Unit => Some(TypeSpelling::Primitive("()")),
            // A name read resolves through the live bindings — the walk is
            // at this statement, so the map answers exactly what the
            // compiler's single pass would see here. Module items and the
            // compiler's prelude types follow.
            ExpressionKind::Atom(Kind::Ident(name)) => {
                if let Some(def) = self.live.get(name) {
                    return self.defs_local(*def).and_then(|entry| entry.inferred.clone());
                }
                if let Some(def) = self.items.get(name) {
                    if let Some(declaration) = self
                        .module
                        .declarations
                        .iter()
                        .find(|d| {
                            d.name == *name && matches!(d.kind, DeclarationKind::Function { .. })
                        })
                        && let DeclarationKind::Function {
                            parameters,
                            returns,
                            unsafe_fn,
                            abi,
                        } = &declaration.kind
                    {
                        if *unsafe_fn || abi.is_some() || !declaration.type_parameters.is_empty() {
                            return None;
                        }
                        let param_shapes: Vec<TypeSpelling> = parameters
                            .iter()
                            .map(|p| {
                                classify(
                                    self.tokens,
                                    &|n: &str| self.items.get(n).copied(),
                                    &[],
                                    None,
                                    p.ty.clone(),
                                )
                                .spelling
                            })
                            .collect();
                        let ret_shape = match returns.clone() {
                            Some(range) if range.start != range.end => classify(
                                self.tokens,
                                &|n: &str| self.items.get(n).copied(),
                                &[],
                                None,
                                range,
                            )
                            .spelling,
                            _ => TypeSpelling::Primitive("()"),
                        };
                        return Some(TypeSpelling::FnValue {
                            parameters: param_shapes,
                            returns: Box::new(ret_shape),
                        });
                    }
                    return Some(TypeSpelling::Named { def: *def });
                }
                if let Some(prelude) = crate::resolver::types::PRELUDE_TYPES
                    .iter()
                    .find(|prelude| **prelude == name)
                {
                    return Some(TypeSpelling::Prelude {
                        name: prelude,
                        arguments: Vec::new(),
                    });
                }
                None
            }
            ExpressionKind::Prefix { operator, operand }
                if matches!(operator, Kind::Bang | Kind::Minus) =>
            {
                let TypeSpelling::Primitive(name) = self.infer_expression(operand)? else {
                    return None;
                };
                let scalar = crate::resolver::typecheck::Scalar::from_spelling(name)?;
                let result = typecheck::prefix(&lower_operator(operator).ok()?, Some(scalar)).ok()?;
                Some(TypeSpelling::Primitive(result.spelling()))
            }
            ExpressionKind::Propagate(inner) | ExpressionKind::Group(inner) => {
                self.infer_expression(inner)
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => self.infer_binary(left, operator, right),
            // `&v as *mut T` / `expr as *mut T`: the cast target is the
            // shape — the pointee spelling classifies directly.
            ExpressionKind::AddressCast {
                mutable, pointee, ..
            } => {
                let mutable = *mutable;
                let shape = classify(
                    self.tokens,
                    &|name: &str| self.items.get(name).copied(),
                    &self.type_params,
                    self.self_name.as_deref(),
                    pointee.clone(),
                )
                .spelling;
                Some(TypeSpelling::Pointer {
                    mutable,
                    pointee: Box::new(shape),
                })
            }
            ExpressionKind::PointerCast {
                mutable, pointee, ..
            } => {
                let mutable = *mutable;
                let shape = classify(
                    self.tokens,
                    &|name: &str| self.items.get(name).copied(),
                    &self.type_params,
                    self.self_name.as_deref(),
                    pointee.clone(),
                )
                .spelling;
                Some(TypeSpelling::Pointer {
                    mutable,
                    pointee: Box::new(shape),
                })
            }
            ExpressionKind::ScalarCast { target, .. } => {
                let name = self.module.source.get(target.clone())?.trim();
                if let Some(trait_name) = name.strip_prefix("dyn ") {
                    return Some(TypeSpelling::DynTrait { trait_name: trait_name.trim().to_owned() });
                }
                let scalar = crate::resolver::typecheck::Scalar::from_spelling(name)?;
                matches!(
                    scalar,
                    crate::resolver::typecheck::Scalar::Int(_)
                        | crate::resolver::typecheck::Scalar::Float(_)
                        | crate::resolver::typecheck::Scalar::Char
                )
                .then(|| TypeSpelling::Primitive(scalar.spelling()))
            }
            // Field and index reads infer through the base's shape.
            ExpressionKind::Field { base, name } => {
                let base_shape = self.infer_expression(base)?;
                self.field_shape(&base_shape, name)
            }
            ExpressionKind::Index { base, .. } => {
                let base_shape = self.infer_expression(base)?;
                match base_shape {
                    TypeSpelling::Composite {
                        family: "vec",
                        arguments,
                    } => arguments.into_iter().next(),
                    TypeSpelling::Composite {
                        family: "map",
                        arguments,
                    } => arguments.into_iter().nth(1),
                    _ => None,
                }
            }
            // A generic value keeps its instantiated shape
            // (`Option[i64]::Some(3)` is an `Option[i64]`).
            ExpressionKind::Qualified { base, .. } => self.infer_expression(base),
            ExpressionKind::Specialization { base, arguments } => {
                let shape = self.infer_expression(base)?;
                let converted: Vec<TypeSpelling> = arguments
                    .iter()
                    .map(|argument| {
                        classify(
                            self.tokens,
                            &|name: &str| self.items.get(name).copied(),
                            &self.type_params,
                            self.self_name.as_deref(),
                            argument.clone(),
                        )
                        .spelling
                    })
                    .collect();
                Some(match shape {
                    TypeSpelling::Named { def } => TypeSpelling::GenericInstance {
                        def,
                        arguments: converted,
                    },
                    TypeSpelling::Prelude { name, .. } => TypeSpelling::Prelude {
                        name,
                        arguments: converted,
                    },
                    other => other,
                })
            }
            ExpressionKind::Call { callee, arguments: actuals } => {
                // A variant-constructor call carries the enum's
                // instantiated shape (`Opt[string]::Some("a")` is an
                // `Option[string]`).
                if let ExpressionKind::Qualified { base, name } = &callee.kind {
                    let base_shape = self.infer_expression(base)?;
                    let is_variant = match &base_shape {
                        TypeSpelling::Named { def }
                        | TypeSpelling::GenericInstance { def, .. } => self
                            .variants
                            .get(def)
                            .is_some_and(|table| table.contains_key(name)),
                        TypeSpelling::Prelude {
                            name: prelude_name, ..
                        } => prelude_name == &"Option" && matches!(name.as_str(), "Some" | "None"),
                        _ => false,
                    };
                    if is_variant {
                        return Some(base_shape);
                    }
                    return None;
                }
                if let ExpressionKind::Field { base, name } = &callee.kind {
                    if matches!(
                        name.as_str(),
                        "wrapping_add"
                            | "wrapping_sub"
                            | "wrapping_mul"
                            | "wrapping_neg"
                            | "saturating_add"
                            | "saturating_sub"
                            | "saturating_mul"
                    ) {
                        return self.infer_expression(base);
                    }
                    if matches!(
                        name.as_str(),
                        "checked_add"
                            | "checked_sub"
                            | "checked_mul"
                            | "checked_div"
                            | "checked_rem"
                            | "checked_neg"
                    ) {
                        let base_shape = self.infer_expression(base)?;
                        return Some(TypeSpelling::Prelude {
                            name: "Option",
                            arguments: vec![base_shape],
                        });
                    }
                    return None;
                }
                // The root names the module function being called; its
                // return spelling is the shape.
                let (target, explicit) = match &callee.kind {
                    ExpressionKind::BracketedCallTarget {base,arguments}
                    | ExpressionKind::Specialization {base,arguments} => (base.as_ref(),Some(arguments)),
                    _ => (callee.as_ref(),None),
                };
                let ExpressionKind::Atom(Kind::Ident(fn_name)) = &target.kind else {
                    return None;
                };
                let declaration = self.module.declarations.iter().find(|declaration| {
                    declaration.name == *fn_name
                        && matches!(declaration.kind, DeclarationKind::Function { .. })
                })?;
                let DeclarationKind::Function { returns, parameters,.. } = &declaration.kind else {
                    return None;
                };
                let Some(range) = returns.clone() else {
                    return (declaration.name != "main").then_some(TypeSpelling::Primitive("()"));
                };
                let params: Vec<String> = declaration.type_parameters.iter()
                    .map(|parameter| parameter.name.clone()).collect();
                let shape = |range,scope:&[String],owner:Option<&str>| classify(
                        self.tokens,
                        &|name: &str| self.items.get(name).copied(),
                        scope,owner,range,
                    ).spelling;
                let mut result = shape(range, &params, None);
                if params.is_empty() {
                    return Some(result);
                }
                // A callee's parameters have no identity in the caller, including
                // when nested in a record. Leave context-only results to typeck.
                let mut inferred = vec![None; params.len()];
                let mut unresolved = false;
                crate::resolver::types::visit_parameters(&mut result, &mut |name| {
                    let index = params.iter().position(|p| p == name)?;
                    let actual = inferred[index].get_or_insert_with(|| {
                        if let Some(types) = explicit {
                            return Some(shape(types.get(index)?.clone(), &self.type_params, self.self_name.as_deref()));
                        }
                        let param = TypeSpelling::TypeParameter(name.to_owned());
                        let arg = parameters.iter().position(|p| shape(p.ty.clone(), &params, None) == param)?;
                        self.infer_expression(actuals.get(arg)?)
                    });
                    unresolved |= actual.is_none();
                    actual.clone()
                });
                (!unresolved).then_some(result)
            }
            ExpressionKind::Vector(items) => {
                // The first typed element decides the vector (ADR-61).
                let element = items.iter().find_map(|item| match &item.kind {
                    ExpressionKind::Atom(Kind::Number(_)) => Some(TypeSpelling::Primitive("i64")),
                    ExpressionKind::Atom(Kind::Float(_)) => Some(TypeSpelling::Primitive("f64")),
                    ExpressionKind::Atom(Kind::Text(_)) => Some(TypeSpelling::Primitive("string")),
                    _ => None,
                })?;
                Some(TypeSpelling::Composite {
                    family: "vec",
                    arguments: vec![element],
                })
            }
            ExpressionKind::Struct { target, .. } => {
                let ExpressionKind::Atom(Kind::Ident(name)) = &target.kind else {
                    return None;
                };
                Some(TypeSpelling::Named {
                    def: self.items.get(name).copied()?,
                })
            }
            ExpressionKind::Closure {
                params,
                return_type,
                ..
            } => {
                let lookup = |name: &str| self.items.get(name).copied();
                let mut shapes = Vec::new();
                for param in params {
                    if param.ty.start == param.ty.end {
                        return None;
                    }
                    shapes.push(
                        classify(
                            self.tokens,
                            &lookup,
                            &self.type_params,
                            self.self_name.as_deref(),
                            param.ty.clone(),
                        )
                        .spelling,
                    );
                }
                if return_type.start == return_type.end {
                    return None;
                }
                let returns = classify(
                    self.tokens,
                    &lookup,
                    &self.type_params,
                    self.self_name.as_deref(),
                    return_type.clone(),
                )
                .spelling;
                Some(TypeSpelling::FnValue {
                    parameters: shapes,
                    returns: Box::new(returns),
                })
            }
            _ => None,
        }
    }

    fn infer_binary(
        &mut self,
        left: &Expression,
        operator: &Kind,
        right: &Expression,
    ) -> Option<TypeSpelling> {
        use crate::resolver::typecheck::{infix, Scalar};
        let (TypeSpelling::Primitive(left), TypeSpelling::Primitive(right)) =
            (self.infer_expression(left)?, self.infer_expression(right)?)
        else {
            return None;
        };
        if left == "string"
            && right == "string"
            && matches!(
                operator,
                Kind::EqEq | Kind::NotEq | Kind::Less | Kind::LessEq | Kind::Greater | Kind::GreaterEq
            )
        {
            return Some(TypeSpelling::Primitive("bool"));
        }
        let result = infix(
            &lower_operator(operator).ok()?,
            Some(Scalar::from_spelling(left)?),
            Some(Scalar::from_spelling(right)?),
        )
        .ok()?;
        Some(TypeSpelling::Primitive(result.spelling()))
    }

    /// The shape of a field read through a base shape: named structs look
    /// their field up in the declaration; borrowed receivers read through
    /// (the compiler auto-borrows `&self` fields).
    fn field_shape(&mut self, base_shape: &TypeSpelling, name: &str) -> Option<TypeSpelling> {
        // `p.deref()` is spelled as a field on a pointer (the resolved
        // route's form of the method call); it yields the pointee's shape,
        // so a following field read chains through it (`p.deref().val`).
        if let TypeSpelling::Pointer { pointee, .. } = base_shape
            && name == "deref"
        {
            return Some((**pointee).clone());
        }
        let shape = match base_shape {
            TypeSpelling::Borrow { inner, .. } => inner.as_ref(),
            other => other,
        };
        let (def, arguments) = match shape {
            TypeSpelling::Named { def } => (*def, &[][..]),
            TypeSpelling::GenericInstance { def, arguments } => (*def, arguments.as_slice()),
            _ => return None,
        };
        let DefId(index) = def;
        let struct_name = self.defs.get(index as usize)?.name.clone();
        let declaration = self.module.declarations.iter().find(|declaration| {
            declaration.name == struct_name
                && matches!(declaration.kind, DeclarationKind::Struct { .. })
        })?;
        let DeclarationKind::Struct { fields } = &declaration.kind else {
            return None;
        };
        let field = fields.iter().find(|field| field.name == name)?;
        let params: Vec<_> = declaration.type_parameters.iter().map(|p| p.name.clone()).collect();
        let field_ty = classify(
            self.tokens,
            &|lookup_name: &str| self.items.get(lookup_name).copied(),
            &params,
            None,
            field.ty.clone(),
        ).spelling;
        Some(crate::resolver::types::substitute(field_ty, &params, arguments))
    }

    pub(super) fn check_scalar_expression(
        &self,
        expression: &Expression,
        target: Option<DefId>,
    ) -> ExpressionType {
        use ExpressionType::{Checked, Deferred, Rejected};
        let checked_child = |child: &Expression| match self.expression_types.get(&child.range) {
            Some(Checked(scalar)) => Some(*scalar),
            _ => None,
        };
        let result = match &expression.kind {
            ExpressionKind::Atom(Kind::Number(_)) => {
                return Checked(Scalar::Int(ae_ty::IntTy::I64));
            }
            ExpressionKind::Atom(Kind::Float(_)) => {
                return Checked(Scalar::Float(ae_ty::FloatTy::F64));
            }
            ExpressionKind::Atom(Kind::Char(_)) => return Checked(Scalar::Char),
            ExpressionKind::Atom(Kind::True | Kind::False) => return Checked(Scalar::Bool),
            ExpressionKind::Atom(Kind::Ident(_)) => {
                let scalar = target.and_then(|id| {
                    if let Some(scalar) = self.scalar_bindings.get(&id) {
                        return Some(*scalar);
                    }
                    let entry = self.defs_local(id)?;
                    let Some(TypeSpelling::Primitive(name)) = entry.inferred.as_ref() else {
                        return None;
                    };
                    if matches!(entry.kind, DefKind::Parameter | DefKind::ClosureParameter) {
                        Scalar::from_spelling(name)
                    } else {
                        None
                    }
                });
                return scalar.map_or(Deferred, Checked);
            }
            ExpressionKind::Group(inner) => return checked_child(inner).map_or(Deferred, Checked),
            ExpressionKind::Prefix { operator, operand }
                if matches!(operator, Kind::Bang | Kind::Minus) =>
            {
                let Some(operand) = checked_child(operand) else {
                    return Deferred;
                };
                let Ok(op) = lower_operator(operator) else { return Deferred };
                typecheck::prefix(&op, Some(operand))
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let (Some(left), Some(right)) = (checked_child(left), checked_child(right)) else {
                    return Deferred;
                };
                let Ok(op) = lower_operator(operator) else { return Deferred };
                typecheck::infix(&op, Some(left), Some(right))
            }
            ExpressionKind::ScalarCast { base, target } => {
                let Some(target_scalar) = self
                    .module
                    .source
                    .get(target.clone())
                    .and_then(|name| Scalar::from_spelling(name.trim()))
                else {
                    return Deferred;
                };
                let Some(base_scalar) = checked_child(base) else {
                    return Deferred;
                };
                if !ae_ty::valid_scalar_cast(base_scalar, target_scalar) {
                    return Deferred;
                }
                return Checked(target_scalar);
            }
            _ => return Deferred,
        };
        result.map_or_else(Rejected, Checked)
    }
}
