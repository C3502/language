//! Type queries, conditional types, indexed access, and signature utilities.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, Span};
use tsp_syntax::ast::{
    Annotation, AnnotationArg, BindingPattern, ClassMember, ExprKind, InterfaceMember, LiteralKind,
    Parameter, TypeKind, TypeNode, TypeQuery,
};

use super::{DeclRef, TypeEnv, TypeLowerer};
use crate::ty::arena::{
    normalize_capabilities, CallableParam, CallableType, CapabilityKey, LiteralTypeValue,
    TupleElementType, Type, TypeId,
};
use crate::{SymbolId, SymbolKind};

use super::qualified;
use super::substitution::{substitute, substitute_callable};

impl<'a> TypeLowerer<'a> {
    /// Lowers `@Inject` / `@Inject("tag")` binding annotations whose capability
    /// key is the declared binding type. Used for readonly class fields whose
    /// requirements become constructor requirements.
    pub(crate) fn binding_injects_from_annotations(
        &mut self,
        annotations: &[Annotation],
        binding_ty: TypeId,
    ) -> Vec<CapabilityKey> {
        let mut keys = Vec::new();
        for annotation in annotations {
            let Some(symbol) = self.analysis.span_refs.get(&annotation.name.span).copied() else {
                continue;
            };
            let symbol = self.analysis.symbols.symbol(symbol);
            if symbol.kind != SymbolKind::Macro
                || symbol.module != self.analysis.modules.std
                || symbol.name != "Inject"
            {
                continue;
            }
            let tag = match annotation.arguments.as_deref() {
                None | Some([]) => None,
                Some([AnnotationArg::Expr(expr)]) => {
                    annotation_string_literal(expr).map(super::unescape_string)
                }
                _ => continue,
            };
            keys.push(CapabilityKey::new(binding_ty, tag));
        }
        normalize_capabilities(&mut keys);
        keys
    }

    pub(super) fn lower_type_query(
        &mut self,
        query: &TypeQuery,
        node: &TypeNode,
        env: &TypeEnv,
    ) -> TypeId {
        let name = match query {
            TypeQuery::Import(source) => return self.lower_import_type_query(source, node.span),
            TypeQuery::QualifiedName(name) => name,
        };
        let Some(first) = name.parts.first() else {
            return TypeId::ERROR;
        };
        let symbol = self
            .world
            .module_for_source(node.span.source)
            .and_then(|module| self.analysis.value_refs.get(&(module, node.id)).copied())
            .or_else(|| self.analysis.symbols.lookup_value(env.scope, &first.name));
        let Some(symbol) = symbol else {
            return self.fail(
                "E2103",
                format!("cannot find value `{}`", first.name),
                first.span,
            );
        };
        let Some(mut ty) = self.query_symbol_type(symbol) else {
            return self.fail(
                "E2103",
                format!(
                    "`typeof` cannot be applied to `{}`: not a value",
                    first.name
                ),
                first.span,
            );
        };
        for part in &name.parts[1..] {
            let next = match self.world.arena.get(ty).clone() {
                Type::Namespace(symbol) => self
                    .analysis
                    .symbols
                    .lookup_member_in_namespace(symbol, &part.name)
                    .and_then(|member| self.query_symbol_type(member)),
                Type::ConstructorOf(symbol) => self
                    .query_member_type(symbol, &[], &part.name, true, &mut HashSet::new())
                    .or_else(|| {
                        let member = self
                            .analysis
                            .symbols
                            .lookup_member_in_namespace(symbol, &part.name)?;
                        // A nested namespace export is separate from an instance member.
                        matches!(
                            self.analysis.symbols.symbol(member).kind,
                            SymbolKind::Class | SymbolKind::Namespace | SymbolKind::Enum
                        )
                        .then(|| self.query_symbol_type(member))
                        .flatten()
                    }),
                Type::Nominal { symbol, args } => {
                    self.query_member_type(symbol, &args, &part.name, false, &mut HashSet::new())
                }
                Type::Unknown | Type::Error => return ty,
                _ => None,
            };
            let Some(next) = next else {
                return self.fail(
                    "E2103",
                    format!(
                        "`typeof {}`: `{}` is not a readable member",
                        qualified(name),
                        part.name
                    ),
                    part.span,
                );
            };
            ty = next;
        }
        substitute(&mut self.world.arena, ty, &env.subst)
    }

    pub(crate) fn symbol_value_type(&mut self, symbol: SymbolId) -> Option<TypeId> {
        self.query_symbol_type(symbol)
    }

    fn query_symbol_type(&mut self, symbol: SymbolId) -> Option<TypeId> {
        let symbol = self.analysis.canonical_namespace(symbol);
        Some(match self.analysis.symbols.symbol(symbol).kind {
            SymbolKind::Class => self.world.arena.intern(Type::ConstructorOf(symbol)),
            SymbolKind::Namespace | SymbolKind::Enum => {
                self.world.arena.intern(Type::Namespace(symbol))
            }
            SymbolKind::Function => self.function_value_type(symbol),
            SymbolKind::Variable(_) | SymbolKind::Parameter => self
                .world
                .value_types
                .get(&symbol)
                .copied()
                .unwrap_or_else(|| self.query_unchecked_binding(symbol)),
            _ => return None,
        })
    }

    // The nominal registry is built before expression checking. An explicit
    // declaration can already supply its type (and literal initializers need
    // no expression context). Other bindings use the normal checker result.
    fn query_unchecked_binding(&mut self, symbol: SymbolId) -> TypeId {
        let Some(DeclRef::Variable(variable)) = self.decl_ref(symbol) else {
            return TypeId::UNKNOWN;
        };
        if !matches!(variable.pattern, BindingPattern::Ident { .. }) {
            return TypeId::UNKNOWN;
        }
        if let Some(ty) = &variable.ty {
            return self.lower(ty, &TypeEnv::new(self.world.decl_scope(symbol)));
        }
        let Some(ExprKind::Literal(literal)) = variable.default.as_ref().map(|expr| &expr.kind)
        else {
            return TypeId::UNKNOWN;
        };
        let ty = match &literal.kind {
            LiteralKind::Int(raw) => self.world.arena.intern(Type::Literal(LiteralTypeValue::Int(
                super::parse_int(false, raw).unwrap_or_default(),
            ))),
            LiteralKind::Float(raw) => {
                self.world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::float(
                        super::parse_float(false, raw).unwrap_or_default(),
                    )))
            }
            LiteralKind::Boolean(value) => self
                .world
                .arena
                .intern(Type::Literal(LiteralTypeValue::Bool(*value))),
            LiteralKind::String(value) => {
                self.world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::String(
                        super::unescape_string(value),
                    )))
            }
            LiteralKind::Null => TypeId::NULL,
            LiteralKind::Undefined => TypeId::UNDEFINED,
            LiteralKind::RegExp { .. } => return TypeId::UNKNOWN,
        };
        if variable.kind != tsp_syntax::ast::VariableKind::Let {
            return ty;
        }
        let known = self.world.well_known();
        let combined = match literal.kind {
            LiteralKind::Int(_) => known.int,
            LiteralKind::Float(_) => known.float,
            LiteralKind::Boolean(_) => known.boolean,
            LiteralKind::String(_) => known.string,
            _ => None,
        };
        combined.map_or(ty, |primitive| {
            self.world.arena.nominal(primitive, Vec::new())
        })
    }

    pub(crate) fn function_value_type(&mut self, symbol: SymbolId) -> TypeId {
        let info = self.analysis.symbols.symbol(symbol);
        self.decl_ref(symbol); // Populate the shared declaration index.
        let mut signatures = Vec::with_capacity(info.overloads.len());
        for node in &info.overloads {
            let Some(DeclRef::Function(function)) = self
                .decls
                .get()
                .and_then(|decls| decls.get(&(info.module, *node)))
                .copied()
            else {
                continue;
            };
            signatures.push(self.lower_function_value_signature(symbol, function));
        }
        self.query_overloads(signatures)
    }

    pub(crate) fn lower_function_value_signature(
        &mut self,
        symbol: SymbolId,
        function: &tsp_syntax::ast::FunctionDeclaration,
    ) -> TypeId {
        let scope =
            self.type_scope_for_params(&function.type_params, self.world.decl_scope(symbol));
        let env = TypeEnv::new(scope);
        let type_params = self.record_type_params(&function.type_params, &env);
        let params = self.lower_params(&function.params, &env);
        let mut return_type = self
            .world
            .body_returns
            .get(&function.span)
            .copied()
            .unwrap_or_else(|| {
                function
                    .return_type
                    .as_ref()
                    .map_or(TypeId::UNKNOWN, |ty| self.lower(ty, &env))
            });
        if function.is_async && !function.is_generator {
            return_type = self.async_query_return(return_type);
        }
        let (mut throws, _) = self.throws_and_params_from_annotations(
            &function.annotations,
            &env,
            function.is_async,
            &params,
        );
        let (mut injects, _) =
            self.injects_and_params_from_annotations(&function.annotations, &env, &params);
        let mut with_row_vars = Vec::new();
        self.merge_with_effects(
            &function.with_effects,
            &env,
            &mut throws,
            &mut injects,
            &mut with_row_vars,
        );
        let forward = self.forward_params_from_params(&function.params, &params);
        self.world.arena.intern(Type::Callable(CallableType {
            is_constructor: false,
            is_async: function.is_async,
            type_params,
            params,
            return_type,
            throws,
            injects,
            throws_params: forward.clone(),
            inject_params: forward,
            with_row_vars,
        }))
    }

    /// Resolves built-in `@Inject(T1, T2, ...)` / `@Inject(T, "tag")`
    /// annotations on a declaration head or function type into canonical
    /// capability keys. One annotation may list plain types or a single type
    /// with a compile-time string tag, never a mix of multiple types and a tag.
    pub(crate) fn injects_from_annotations(
        &mut self,
        annotations: &[Annotation],
        env: &TypeEnv,
    ) -> Vec<CapabilityKey> {
        self.injects_and_params_from_annotations(annotations, env, &[])
            .0
    }

    /// Resolves `@Inject(...)` annotation arguments as capability/effect types
    /// and an optional compile-time string tag. Callback parameters are never
    /// referenced by name here; non-callable forwarding uses `@Forward`.
    pub(crate) fn injects_and_params_from_annotations(
        &mut self,
        annotations: &[Annotation],
        env: &TypeEnv,
        params: &[CallableParam],
    ) -> (Vec<CapabilityKey>, Vec<usize>) {
        let mut keys: Vec<CapabilityKey> = Vec::new();
        let mut param_refs: Vec<usize> = Vec::new();
        for annotation in annotations {
            let Some(&symbol) = self.analysis.span_refs.get(&annotation.name.span) else {
                continue;
            };
            let symbol_info = self.analysis.symbols.symbol(symbol);
            if symbol_info.kind != SymbolKind::Macro
                || symbol_info.module != self.analysis.modules.std
                || symbol_info.name != "Inject"
            {
                continue;
            }
            let arguments = match annotation.arguments.as_deref() {
                Some(arguments) if !arguments.is_empty() => arguments,
                _ => {
                    self.error(
                        "E4040",
                        "`@Inject` on a declaration requires at least one capability type argument",
                        annotation.span,
                    );
                    continue;
                }
            };
            let mut types: Vec<TypeId> = Vec::new();
            let mut tag: Option<String> = None;
            let mut invalid = false;
            for argument in arguments {
                if let Some((name, span)) = annotation_param_name(argument) {
                    if params
                        .iter()
                        .any(|param| !param.name.is_empty() && param.name == name)
                    {
                        if let Some(ty) = self.probe_annotation_type(argument, env) {
                            types.push(ty);
                        } else {
                            self.error(
                                "E4046",
                                format!(
                                    "`@Inject` argument `{name}` names a parameter, not a capability type; annotate parameter `{name}` with `@Forward` instead"
                                ),
                                span,
                            );
                        }
                        continue;
                    }
                }
                match self.capability_argument(argument, env) {
                    Some(CapabilityArgument::Type(ty)) => types.push(ty),
                    Some(CapabilityArgument::Tag(text)) => {
                        if tag.is_some() {
                            self.error(
                                "E4041",
                                "`@Inject` accepts at most one string tag per annotation",
                                argument.span(),
                            );
                            invalid = true;
                        } else {
                            tag = Some(text);
                        }
                    }
                    None => invalid = true,
                }
            }
            if invalid {
                continue;
            }
            if let Some(tag) = tag {
                let tagged_effect = types.first().is_some_and(|ty| {
                    matches!(
                        self.world.arena.get(*ty),
                        Type::Nominal { symbol, .. } if self.world.registry.is_effect(*symbol)
                    )
                });
                match types.len() {
                    0 => self.error(
                        "E4040",
                        "`@Inject` requires at least one capability type argument",
                        annotation.span,
                    ),
                    1 if tagged_effect => self.error(
                        "E4064",
                        "string tags are not allowed for `effect` capabilities",
                        annotation.span,
                    ),
                    1 => keys.push(CapabilityKey::new(types[0], Some(tag))),
                    _ => self.error(
                        "E4042",
                        "`@Inject(...)` may not mix multiple capability types with a string tag;                      write `@Inject(T, \"tag\")` for a tagged key",
                        annotation.span,
                    ),
                }
            } else if types.is_empty() {
                self.error(
                    "E4040",
                    "`@Inject` requires at least one capability type argument",
                    annotation.span,
                );
            } else {
                for ty in types {
                    let effect = match self.world.arena.get(ty) {
                        Type::Nominal { symbol, .. } if self.world.registry.is_effect(*symbol) => {
                            Some(*symbol)
                        }
                        _ => None,
                    };
                    match effect {
                        // `@Inject(Eff)` on a declaration covers every
                        // operation of `Eff`.
                        Some(effect_symbol) => {
                            let Some(info) = self.world.registry.effect(effect_symbol).cloned()
                            else {
                                continue;
                            };
                            let mut pending = vec![effect_symbol];
                            let mut visited = HashSet::new();
                            let mut operations = info.members.keys().cloned().collect::<Vec<_>>();
                            while let Some(current) = pending.pop() {
                                if !visited.insert(current) {
                                    continue;
                                }
                                let Some(current_info) = self.world.registry.effect(current) else {
                                    continue;
                                };
                                operations.extend(current_info.members.keys().cloned());
                                for parent in &current_info.extends {
                                    if let Type::Nominal { symbol, .. } =
                                        self.world.arena.get(*parent)
                                    {
                                        pending.push(*symbol);
                                    }
                                }
                            }
                            operations.sort_unstable();
                            operations.dedup();
                            for operation in operations {
                                keys.push(CapabilityKey::effect(ty, &operation));
                            }
                        }
                        None => keys.push(CapabilityKey::new(ty, None)),
                    }
                }
            }
        }
        normalize_capabilities(&mut keys);
        param_refs.sort_unstable();
        param_refs.dedup();
        (keys, param_refs)
    }

    fn capability_argument(
        &mut self,
        argument: &AnnotationArg,
        env: &TypeEnv,
    ) -> Option<CapabilityArgument> {
        let expr = match argument {
            AnnotationArg::Type(ty) => return Some(CapabilityArgument::Type(self.lower(ty, env))),
            AnnotationArg::Spread(_) => {
                self.error(
                    "E4043",
                    "spread arguments are not allowed in `@Inject` / `@Provide`",
                    argument.span(),
                );
                return None;
            }
            AnnotationArg::Expr(expr) => expr,
        };
        if let Some(tag) = annotation_string_literal(expr) {
            return Some(CapabilityArgument::Tag(super::unescape_string(tag)));
        }
        if let Some(reference) = crate::types::expr_as_type_reference(expr) {
            let node = TypeNode {
                id: expr.id,
                span: expr.span,
                kind: TypeKind::Reference(reference),
            };
            return Some(CapabilityArgument::Type(self.lower(&node, env)));
        }
        self.error(
            "E4044",
            "`@Inject` / `@Provide` arguments must be capability types or a compile-time string literal tag",
            argument.span(),
        );
        None
    }

    /// Lowers an annotation argument as a type for diagnostics that distinguish
    /// a real type from an unresolved identifier matching a parameter name.
    /// Speculative resolution must not leave behind an unrelated
    /// "cannot find type" diagnostic when the identifier is a parameter.
    fn probe_annotation_type(&mut self, argument: &AnnotationArg, env: &TypeEnv) -> Option<TypeId> {
        let node = match argument {
            AnnotationArg::Type(ty) => ty.clone(),
            AnnotationArg::Expr(expr) | AnnotationArg::Spread(expr) => {
                let reference = crate::types::expr_as_type_reference(expr)?;
                TypeNode {
                    id: expr.id,
                    span: expr.span,
                    kind: TypeKind::Reference(reference),
                }
            }
        };
        let mark = self.world.diagnostics.len();
        let ty = self.lower(&node, env);
        if ty == TypeId::ERROR {
            self.world.diagnostics.truncate(mark);
            None
        } else {
            Some(ty)
        }
    }

    /// Lowers parameter-level `@Forward` annotations to callable parameter
    /// indices. Forwarding applies to both unhandled errors and capabilities,
    /// so callers populate `throws_params` and `inject_params` with the same
    /// indices.
    pub(crate) fn forward_params_from_params(
        &mut self,
        ast_params: &[Parameter],
        lowered_params: &[CallableParam],
    ) -> Vec<usize> {
        let mut indices = Vec::new();
        for (index, (ast, lowered)) in ast_params.iter().zip(lowered_params).enumerate() {
            for annotation in &ast.annotations {
                if !crate::is_std_macro_annotation(self.analysis, annotation, "Forward") {
                    continue;
                }
                if annotation
                    .arguments
                    .as_deref()
                    .is_some_and(|arguments| !arguments.is_empty())
                {
                    self.error(
                        "E4045",
                        "`@Forward` does not accept arguments",
                        annotation.span,
                    );
                }
                if !self.param_type_is_callable(lowered.ty) {
                    self.error(
                        "E4042",
                        "`@Forward` is only valid on a callable parameter",
                        annotation.span,
                    );
                } else {
                    indices.push(index);
                }
            }
        }
        indices.sort_unstable();
        indices.dedup();
        indices
    }

    /// Resolves built-in `@Throws(E1, E2, ...)` annotations into the merged
    /// error type of a callable. Returns [`TypeId::NEVER`] when no `@Throws`
    /// annotation is present.
    pub(crate) fn throws_from_annotations(
        &mut self,
        annotations: &[Annotation],
        env: &TypeEnv,
        is_async: bool,
    ) -> TypeId {
        self.throws_and_params_from_annotations(annotations, env, is_async, &[])
            .0
    }

    /// Resolves `@Throws(...)` error types. Callback parameters are never
    /// referenced by name here; non-escaping forwarding uses `@Forward`.
    pub(crate) fn throws_and_params_from_annotations(
        &mut self,
        annotations: &[Annotation],
        env: &TypeEnv,
        is_async: bool,
        params: &[CallableParam],
    ) -> (TypeId, Vec<usize>) {
        let mut members: Vec<TypeId> = Vec::new();
        let mut param_refs: Vec<usize> = Vec::new();
        for annotation in annotations {
            let Some(&symbol) = self.analysis.span_refs.get(&annotation.name.span) else {
                continue;
            };
            let symbol_info = self.analysis.symbols.symbol(symbol);
            if symbol_info.kind != SymbolKind::Macro
                || symbol_info.module != self.analysis.modules.std
                || symbol_info.name != "Throws"
            {
                continue;
            }
            if is_async {
                self.error(
                    "E4034",
                    "`@Throws` cannot be used on an async function; declare the error type with \
                     `Promise<T, E>` instead",
                    annotation.span,
                );
                continue;
            }
            let arguments = match annotation.arguments.as_deref() {
                Some(arguments) if !arguments.is_empty() => arguments,
                _ => {
                    self.error(
                        "E4035",
                        "`@Throws` requires at least one error type argument",
                        annotation.span,
                    );
                    continue;
                }
            };
            let error_ty = self
                .world
                .well_known()
                .error
                .map(|error| self.world.arena.nominal(error, Vec::new()));
            for argument in arguments {
                if let Some((name, span)) = annotation_param_name(argument) {
                    if params
                        .iter()
                        .any(|param| !param.name.is_empty() && param.name == name)
                    {
                        let Some(ty) = self.probe_annotation_type(argument, env) else {
                            self.error(
                                "E4038",
                                format!(
                                    "`@Throws` argument `{name}` names a parameter, not an error type; annotate parameter `{name}` with `@Forward` instead"
                                ),
                                span,
                            );
                            continue;
                        };
                        if ty == TypeId::ERROR {
                            continue;
                        }
                        if let Some(error_ty) = error_ty {
                            if !crate::ty::subtype::is_assignable(self.world, ty, error_ty) {
                                let display = self.world.arena.display(ty, &self.analysis.symbols);
                                self.error(
                                    "E4037",
                                    format!(
                                        "`@Throws` argument `{display}` is not a subtype of `Error`"
                                    ),
                                    argument.span(),
                                );
                                continue;
                            }
                        }
                        members.push(ty);
                        continue;
                    }
                }
                let ty = match argument {
                    AnnotationArg::Type(ty) => self.lower(ty, env),
                    AnnotationArg::Expr(expr) | AnnotationArg::Spread(expr) => {
                        match crate::types::expr_as_type_reference(expr) {
                            Some(reference) => {
                                let node = TypeNode {
                                    id: expr.id,
                                    span: expr.span,
                                    kind: TypeKind::Reference(reference),
                                };
                                let env = env.clone();
                                self.lower(&node, &env)
                            }
                            None => {
                                self.error(
                                    "E4036",
                                    "`@Throws` arguments must be error types",
                                    argument.span(),
                                );
                                continue;
                            }
                        }
                    }
                };
                if ty == TypeId::ERROR {
                    continue;
                }
                if let Some(error_ty) = error_ty {
                    if !crate::ty::subtype::is_assignable(self.world, ty, error_ty) {
                        let display = self.world.arena.display(ty, &self.analysis.symbols);
                        self.error(
                            "E4037",
                            format!("`@Throws` argument `{display}` is not a subtype of `Error`"),
                            argument.span(),
                        );
                        continue;
                    }
                }
                members.push(ty);
            }
        }
        param_refs.sort_unstable();
        param_refs.dedup();
        if members.is_empty() {
            return (TypeId::NEVER, param_refs);
        }
        (self.world.arena.union(&members), param_refs)
    }

    fn param_type_is_callable(&mut self, ty: TypeId) -> bool {
        if !self.signatures_of(ty, false).is_empty() {
            return true;
        }
        match self.world.arena.get(ty).clone() {
            Type::Union(items) => {
                !items.is_empty()
                    && items.iter().all(|item| {
                        matches!(self.world.arena.get(*item), Type::Null | Type::Undefined)
                            || self.param_type_is_callable(*item)
                    })
            }
            Type::Intersection(items) => {
                !items.is_empty() && items.iter().any(|item| self.param_type_is_callable(*item))
            }
            // The nominal registry fills interfaces in symbol order, so an
            // interface's call signatures may not be lowered yet when an
            // earlier declaration references it. Fall back to the declaration
            // surface, which is available before member lowering completes.
            Type::Nominal { symbol, .. } => self.nominal_declares_call_signature(symbol, 0),
            _ => false,
        }
    }

    fn nominal_declares_call_signature(&self, symbol: SymbolId, depth: u32) -> bool {
        if depth > 16 {
            return false;
        }
        let Some(DeclRef::Interface(interface)) = self.decl_ref(symbol) else {
            return false;
        };
        if interface
            .members
            .iter()
            .any(|member| matches!(member, InterfaceMember::CallSignature { .. }))
        {
            return true;
        }
        interface.extends.iter().any(|base| {
            let Some(module) = self.world.module_for_source(base.span.source) else {
                return false;
            };
            let Some(base_symbol) = self.analysis.type_refs.get(&(module, base.id)).copied() else {
                return false;
            };
            self.nominal_declares_call_signature(base_symbol, depth + 1)
        })
    }

    fn async_query_return(&mut self, ty: TypeId) -> TypeId {
        let Some(promise) = self.world.well_known().promise else {
            return ty;
        };
        if matches!(self.world.arena.get(ty), Type::Nominal { symbol, .. } if *symbol == promise) {
            ty
        } else {
            self.world.arena.nominal(promise, vec![ty, TypeId::NEVER])
        }
    }

    fn query_overloads(&mut self, signatures: Vec<TypeId>) -> TypeId {
        match signatures.as_slice() {
            [] => TypeId::UNKNOWN,
            [only] => *only,
            _ => self.world.arena.intern(Type::OverloadSet(signatures)),
        }
    }

    fn query_member_type(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        name: &str,
        is_static: bool,
        seen: &mut HashSet<SymbolId>,
    ) -> Option<TypeId> {
        if !seen.insert(symbol) {
            return None;
        }
        let subst = self.nominal_subst(symbol, args);
        let class_members = match self.decl_ref(symbol) {
            Some(DeclRef::Class(class)) => class.members.as_slice(),
            _ => &[],
        };
        if let Some(member) = self.world.registry.member(symbol, name).cloned() {
            if !member.overloads.is_empty() {
                let mut signatures = Vec::new();
                let mut method_decls = class_members.iter().filter_map(|member| match member {
                    ClassMember::Method {
                        is_static: static_member,
                        name: ident,
                        return_type,
                        span,
                        ..
                    } if *static_member == is_static && ident.name == name => {
                        Some((*span, return_type.is_some()))
                    }
                    _ => None,
                });
                for method in member
                    .overloads
                    .iter()
                    .filter(|method| method.is_static == is_static)
                {
                    let decl = method_decls.next();
                    let Type::Callable(mut sig) = self.world.arena.get(method.ty).clone() else {
                        continue;
                    };
                    if let Some(inferred) = decl
                        .filter(|(_, annotated)| !annotated || method.is_generator)
                        .and_then(|(span, _)| self.world.body_returns.get(&span).copied())
                    {
                        sig.return_type = inferred;
                    }
                    if sig.is_async && !method.is_generator {
                        sig.return_type = self.async_query_return(sig.return_type);
                    }
                    let sig = substitute_callable(&mut self.world.arena, &sig, &subst);
                    signatures.push(self.world.arena.intern(Type::Callable(sig)));
                }
                if !signatures.is_empty() {
                    let ty = self.query_overloads(signatures);
                    return Some(if member.is_optional {
                        self.world.arena.optional(ty)
                    } else {
                        ty
                    });
                }
            } else if member.is_static == is_static {
                if let Some(mut ty) = member.read_ty {
                    if member.is_accessor && ty == TypeId::UNKNOWN {
                        ty = self
                            .world
                            .inferred_getter_type(class_members, name, is_static)
                            .unwrap_or(ty);
                    }
                    return Some(substitute(&mut self.world.arena, ty, &subst));
                }
                if !member.is_accessor {
                    return None;
                }
            }
        }
        for supertype in self.world.registry.supertypes(symbol) {
            let ty = substitute(&mut self.world.arena, supertype, &subst);
            if let Type::Nominal { symbol, args } = self.world.arena.get(ty).clone() {
                if let Some(ty) = self.query_member_type(symbol, &args, name, is_static, seen) {
                    return Some(ty);
                }
            }
        }
        None
    }

    /// Lowers `typeof import("./target")` to the target module's namespace
    /// type. The module is already loaded by the module graph because
    /// import-type queries participate in dependency discovery.
    pub(super) fn lower_import_type_query(&mut self, raw_source: &str, span: Span) -> TypeId {
        let specifier = crate::module_graph::specifier_text(raw_source);
        let Some(from) = self.world.module_for_source(span.source) else {
            return self.fail(
                "E2103",
                format!("cannot resolve module `{specifier}`"),
                span,
            );
        };
        let Some(target) = self.analysis.modules.resolve_specifier(from, raw_source) else {
            return self.fail(
                "E2103",
                format!("cannot resolve module `{specifier}`"),
                span,
            );
        };
        let Some(namespace) = self.analysis.module_namespace(target) else {
            return self.fail(
                "E2103",
                format!("module `{specifier}` has no namespace type"),
                span,
            );
        };
        self.world.arena.intern(Type::Namespace(namespace))
    }

    pub(super) fn lower_conditional(
        &mut self,
        check: &TypeNode,
        extends: &TypeNode,
        true_type: &TypeNode,
        false_type: &TypeNode,
        env: &TypeEnv,
    ) -> TypeId {
        let check_ty = self.lower(check, env);
        if check_ty == TypeId::ERROR || check_ty == TypeId::NEVER {
            return check_ty;
        }
        if self.pending_return.is_some() {
            return TypeId::ERROR;
        }
        let (members, distributed) = match self.world.arena.get(check_ty).clone() {
            Type::Union(m) => (m, true),
            _ => (vec![check_ty], false),
        };
        let mut results = Vec::with_capacity(members.len());
        for member in members {
            let branch_env = if distributed {
                self.narrow_env(check, env, member)
            } else {
                env.clone()
            };
            let (pattern, infers) = self.lower_pattern(extends, &branch_env);
            let mut bindings = HashMap::new();
            let matched = self.match_type(member, pattern, &infers, &mut bindings);
            if self.pending_return.is_some() {
                return TypeId::ERROR;
            }
            if matched {
                let mut true_env = branch_env;
                for info in &infers {
                    true_env.locals.insert(
                        info.name.clone(),
                        bindings
                            .get(&info.symbol)
                            .copied()
                            .unwrap_or(TypeId::UNKNOWN),
                    );
                }
                results.push(self.lower(true_type, &true_env));
            } else {
                results.push(self.lower(false_type, &branch_env));
            }
            if distributed && self.pending_return.is_some() {
                return TypeId::ERROR;
            }
        }
        self.world.arena.union(&results)
    }
    pub(super) fn lower_indexed_access(
        &mut self,
        object: &TypeNode,
        index: &TypeNode,
        span: Span,
        env: &TypeEnv,
    ) -> TypeId {
        let (object_ty, index_ty) = (self.lower(object, env), self.lower(index, env));
        if object_ty == TypeId::ERROR || index_ty == TypeId::ERROR || self.pending_return.is_some()
        {
            return TypeId::ERROR;
        }
        if let Some(ty) = self.index_type(object_ty, index_ty) {
            return ty;
        }
        let (o, i) = (
            self.world.arena.display(object_ty, &self.analysis.symbols),
            self.world.arena.display(index_ty, &self.analysis.symbols),
        );
        self.fail("E2105", format!("cannot index type `{o}` with `{i}`"), span)
    }
    fn index_type(&mut self, object: TypeId, index: TypeId) -> Option<TypeId> {
        if object == TypeId::ERROR || index == TypeId::ERROR {
            return Some(TypeId::ERROR);
        }
        if index == TypeId::NEVER {
            return Some(TypeId::NEVER);
        }
        if let Type::Union(ms) = self.world.arena.get(index).clone() {
            let mut out = Vec::with_capacity(ms.len());
            for m in ms {
                out.push(self.index_type(object, m)?);
            }
            return Some(self.world.arena.union(&out));
        }
        match self.world.arena.get(object).clone() {
            Type::Union(ms) => {
                let mut out = Vec::with_capacity(ms.len());
                for m in ms {
                    out.push(self.index_type(m, index)?);
                }
                Some(self.world.arena.union(&out))
            }
            Type::Intersection(ms) => {
                let out: Vec<_> = ms
                    .into_iter()
                    .filter_map(|m| self.index_single(m, index))
                    .collect();
                (!out.is_empty()).then(|| self.world.arena.intersection(&out))
            }
            _ => self.index_single(object, index),
        }
    }
    fn index_single(&mut self, object: TypeId, index: TypeId) -> Option<TypeId> {
        match self.world.arena.get(object).clone() {
            Type::Error => Some(TypeId::ERROR),
            Type::Never => Some(TypeId::NEVER),
            Type::Tuple { elements, .. } => self.index_tuple(&elements, index),
            Type::Nominal { symbol, args } => {
                let wk = self.world.well_known();
                if args.len() == 1
                    && (wk.is_array(symbol) || wk.is_readonly_array(symbol))
                    && self.is_int_index(index)
                {
                    return Some(args[0]);
                }
                self.index_member(symbol, &args, index)
            }
            Type::Intersection(ms) => {
                let out: Vec<_> = ms
                    .into_iter()
                    .filter_map(|m| self.index_single(m, index))
                    .collect();
                (!out.is_empty()).then(|| self.world.arena.intersection(&out))
            }
            _ => None,
        }
    }
    fn index_tuple(&mut self, elements: &[TupleElementType], index: TypeId) -> Option<TypeId> {
        if let Type::Literal(LiteralTypeValue::Int(value)) = self.world.arena.get(index).clone() {
            return self.index_tuple_literal(elements, value);
        }
        if !self.is_int_index(index) {
            return None;
        }
        if elements.is_empty() {
            return Some(TypeId::NEVER);
        }
        let parts: Vec<_> = elements
            .iter()
            .map(|e| {
                if e.is_rest {
                    self.rest_element(e.ty)
                } else {
                    e.ty
                }
            })
            .collect();
        Some(self.world.arena.union(&parts))
    }
    fn index_tuple_literal(&mut self, elements: &[TupleElementType], value: i64) -> Option<TypeId> {
        let rest = elements.iter().position(|e| e.is_rest);
        if value < 0 {
            if let Some(position) = rest {
                let fixed: Vec<_> = elements.iter().filter(|e| !e.is_rest).collect();
                let offset = value.unsigned_abs() as usize;
                let mut parts = vec![self.rest_element(elements[position].ty)];
                if offset <= fixed.len() {
                    parts.push(fixed[fixed.len() - offset].ty);
                }
                return Some(self.world.arena.union(&parts));
            }
            let position = elements.len() as i64 + value;
            return (position >= 0)
                .then(|| elements.get(position as usize).map(|e| e.ty))
                .flatten();
        }
        let index = value as usize;
        if let Some(position) = rest {
            if index < position {
                return elements.get(index).map(|e| e.ty);
            }
            return elements.get(position).map(|e| self.rest_element(e.ty));
        }
        elements.get(index).map(|e| e.ty)
    }
    fn index_member(&mut self, symbol: SymbolId, args: &[TypeId], index: TypeId) -> Option<TypeId> {
        match self.world.arena.get(index).clone() {
            Type::Literal(LiteralTypeValue::String(name)) => {
                self.member_type_of(symbol, args, &name, &mut HashSet::new())
            }
            Type::Union(members) => {
                let mut out = Vec::with_capacity(members.len());
                for member in members {
                    let Type::Literal(LiteralTypeValue::String(name)) =
                        self.world.arena.get(member).clone()
                    else {
                        return None;
                    };
                    out.push(self.member_type_of(symbol, args, &name, &mut HashSet::new())?);
                }
                Some(self.world.arena.union(&out))
            }
            _ => None,
        }
    }
    fn member_type_of(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        name: &str,
        visited: &mut HashSet<(SymbolId, Vec<TypeId>)>,
    ) -> Option<TypeId> {
        if !visited.insert((symbol, args.to_vec())) {
            return None;
        }
        let subst = self.nominal_subst(symbol, args);
        if let Some(s) = self
            .world
            .registry
            .member(symbol, name)
            .cloned()
            .filter(|s| !s.is_static)
        {
            return Some(substitute(&mut self.world.arena, s.ty, &subst));
        }
        for supertype in self.world.registry.supertypes(symbol) {
            let mut stack = vec![substitute(&mut self.world.arena, supertype, &subst)];
            while let Some(ty) = stack.pop() {
                match self.world.arena.get(ty).clone() {
                    Type::Nominal { symbol, args } => {
                        if let Some(found) = self.member_type_of(symbol, &args, name, visited) {
                            return Some(found);
                        }
                    }
                    Type::Intersection(members) => stack.extend(members),
                    _ => {}
                }
            }
        }
        None
    }
    fn is_int_index(&self, ty: TypeId) -> bool {
        match self.world.arena.get(ty) {
            Type::Literal(LiteralTypeValue::Int(_)) => true,
            Type::Nominal { symbol, args } if args.is_empty() => {
                let wk = self.world.well_known();
                wk.is_int(*symbol) || wk.int_range(*symbol).is_some()
            }
            _ => false,
        }
    }

    pub(crate) fn tuple_from_params(&mut self, params: &[CallableParam]) -> TypeId {
        let mut elements = Vec::with_capacity(params.len());
        for param in params {
            if param.is_rest {
                if let Type::Tuple {
                    elements: inner, ..
                } = self.world.arena.get(param.ty).clone()
                {
                    elements.extend(inner);
                } else {
                    elements.push(TupleElementType {
                        label: None,
                        ty: param.ty,
                        is_rest: true,
                    });
                }
            } else {
                let ty = if param.is_optional {
                    self.world.arena.optional(param.ty)
                } else {
                    param.ty
                };
                elements.push(TupleElementType {
                    label: None,
                    ty,
                    is_rest: false,
                });
            }
        }
        self.world.arena.intern(Type::Tuple {
            is_readonly: false,
            elements,
        })
    }
    /// Call or construct signatures provided by `ty`.
    pub(crate) fn signatures_of(&mut self, ty: TypeId, constructor: bool) -> Vec<CallableType> {
        match self.world.arena.get(ty).clone() {
            Type::Callable(c) if c.is_constructor == constructor => vec![c],
            Type::ConstructorOf(symbol) if constructor => {
                self.world.registry.constructors(symbol).to_vec()
            }
            Type::Nominal { symbol, args } => {
                let sigs = if constructor {
                    self.world.registry.construct_signatures(symbol)
                } else {
                    self.world.registry.call_signatures(symbol)
                }
                .map(<[_]>::to_vec);
                sigs.map(|sigs| {
                    let subst = self.nominal_subst(symbol, &args);
                    sigs.iter()
                        .map(|s| substitute_callable(&mut self.world.arena, s, &subst))
                        .collect()
                })
                .unwrap_or_default()
            }
            Type::Intersection(members) => members
                .into_iter()
                .flat_map(|m| self.signatures_of(m, constructor))
                .collect(),
            _ => Vec::new(),
        }
    }
    pub(crate) fn nominal_subst(
        &self,
        symbol: SymbolId,
        args: &[TypeId],
    ) -> HashMap<SymbolId, TypeId> {
        let Some(params) = self.world.registry.type_params(symbol) else {
            return HashMap::new();
        };
        params
            .iter()
            .zip(args)
            .map(|(param, arg)| (param.symbol, *arg))
            .collect()
    }
    pub(crate) fn error(&mut self, code: &'static str, message: impl Into<String>, span: Span) {
        self.world.diagnostics.push(
            Diagnostic::error(message)
                .with_code(code)
                .with_primary(span, "here"),
        );
    }
    /// Records an error diagnostic and returns [`TypeId::ERROR`].
    pub(crate) fn fail(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        span: Span,
    ) -> TypeId {
        self.error(code, message, span);
        TypeId::ERROR
    }
}

/// One parsed argument of an `@Inject` / `@Provide` capability spec.
enum CapabilityArgument {
    Type(TypeId),
    Tag(String),
}

/// Returns the bare identifier named by an annotation argument, when the
/// argument can denote a callable parameter of the enclosing declaration.
fn annotation_param_name(argument: &AnnotationArg) -> Option<(String, Span)> {
    match argument {
        AnnotationArg::Expr(expr) => {
            let mut expr = expr;
            while let ExprKind::Paren(inner) = &expr.kind {
                expr = inner;
            }
            match &expr.kind {
                ExprKind::Ident(ident) => Some((ident.name.clone(), argument.span())),
                _ => None,
            }
        }
        AnnotationArg::Type(ty) => {
            let mut ty = ty;
            while let TypeKind::Paren(inner) = &ty.kind {
                ty = inner;
            }
            match &ty.kind {
                TypeKind::Reference(reference)
                    if reference.type_args.is_empty() && reference.name.parts.len() == 1 =>
                {
                    Some((reference.name.parts[0].name.clone(), argument.span()))
                }
                _ => None,
            }
        }
        AnnotationArg::Spread(_) => None,
    }
}

/// Extracts a compile-time string literal from an annotation argument
/// expression (unwrapping parentheses).
pub(crate) fn annotation_string_literal(expr: &tsp_syntax::ast::Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Literal(literal) => match &literal.kind {
            LiteralKind::String(raw) => Some(raw.as_str()),
            _ => None,
        },
        ExprKind::Paren(inner) => annotation_string_literal(inner),
        _ => None,
    }
}
