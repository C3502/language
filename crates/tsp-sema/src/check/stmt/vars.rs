//! Variable declarations, binding patterns, and return-path helpers.

use std::collections::BTreeMap;

use tsp_syntax::ast::{
    Annotation, BindingPattern, BlockStmt, Expr, Pattern, PatternKind, QualifiedName, Statement,
    StmtKind, VariableDeclaration, VariableKind, VariableStmt,
};

use super::super::{LocalBinding, TypeChecker};
use crate::ty::arena::{Type, TypeId};

impl<'a> TypeChecker<'a> {
    // ------------------------------------------------------------------
    // Variables and returns
    // ------------------------------------------------------------------

    pub(super) fn check_variable_statement(
        &mut self,
        variable: &VariableStmt,
        annotations: &[Annotation],
    ) {
        let mutable = matches!(variable.kind, VariableKind::Let);
        let declared = variable.ty.as_ref().map(|ty| self.lower_type(ty));
        let injected = self.check_variable_capability_annotations(variable, declared, annotations);
        self.check_variable_binding(
            &variable.pattern,
            declared,
            variable.default.as_deref(),
            mutable,
            variable.is_await,
            injected,
        );
        self.finalize_provide_annotations(variable, declared, annotations);
    }

    pub(super) fn check_variable_declaration(&mut self, declaration: &VariableDeclaration) {
        let mutable = matches!(declaration.kind, VariableKind::Let);
        let declared = declaration.ty.as_ref().map(|ty| self.lower_type(ty));
        self.check_variable_binding(
            &declaration.pattern,
            declared,
            declaration.default.as_deref(),
            mutable,
            declaration.is_await,
            false,
        );
    }

    fn check_variable_binding(
        &mut self,
        pattern: &BindingPattern,
        declared: Option<TypeId>,
        default: Option<&Expr>,
        mutable: bool,
        is_await: bool,
        injected: bool,
    ) {
        self.bind_pattern_with_state(
            pattern,
            declared.unwrap_or(TypeId::UNKNOWN),
            mutable,
            injected,
        );
        if default.is_some() {
            let ty = self.check_initializer(declared, default, mutable, is_await);
            self.bind_binding_pattern(pattern, ty, mutable);
        }
    }

    /// All parameter names are in scope in defaults, but become readable in
    /// declaration order, only after their own default has been checked.
    pub(crate) fn predeclare_parameter(&mut self, param: &tsp_syntax::ast::Parameter, ty: TypeId) {
        self.bind_pattern_with_state(&param.pattern, ty, !param.is_readonly, false);
    }

    pub(crate) fn check_parameter_default(
        &mut self,
        param: &tsp_syntax::ast::Parameter,
        base: Option<TypeId>,
    ) -> TypeId {
        let ty = self.check_initializer(base, param.default.as_ref(), true, false);
        let ty = self.parameter_binding_type(param, ty);
        self.bind_binding_pattern(&param.pattern, ty, !param.is_readonly);
        ty
    }

    pub(crate) fn parameter_binding_type(
        &mut self,
        param: &tsp_syntax::ast::Parameter,
        base: TypeId,
    ) -> TypeId {
        if param.is_optional && !param.is_rest {
            self.arena_mut().optional(base)
        } else {
            base
        }
    }

    /// Computes the type bound by a variable declaration from an annotation,
    /// an initializer, or both.
    pub(super) fn check_initializer(
        &mut self,
        declared: Option<TypeId>,
        default: Option<&Expr>,
        mutable: bool,
        is_await: bool,
    ) -> TypeId {
        if let Some(declared) = declared {
            if let Some(default) = default {
                if is_await {
                    // `await using` awaits a Promise initializer before it is
                    // bound to the annotated resource type.
                    let ty = self.synth_expr(default);
                    let awaited = self.unwrap_promise(ty);
                    if !matches!(awaited, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
                        && !matches!(declared, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
                        && !self.is_assignable(awaited, declared)
                    {
                        let found = self.display(awaited);
                        let wanted = self.display(declared);
                        self.error(
                            "E3055",
                            format!("type mismatch: expected `{wanted}`, found `{found}`"),
                            default.span,
                        );
                    }
                } else {
                    self.check_expr(default, Some(declared));
                }
            }
            return declared;
        }
        let Some(default) = default else {
            return TypeId::UNKNOWN;
        };
        let mut ty = self.synth_expr(default);
        if is_await {
            ty = self.unwrap_promise(ty);
        }
        if mutable {
            self.widen_literal(ty)
        } else {
            ty
        }
    }

    // ------------------------------------------------------------------
    // Patterns
    // ------------------------------------------------------------------

    /// Binds the identifiers introduced by a `BindingPattern` to `ty`.
    pub(crate) fn bind_binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        ty: TypeId,
        mutable: bool,
    ) {
        self.bind_pattern_with_state(pattern, ty, mutable, true);
    }

    fn bind_pattern_with_state(
        &mut self,
        pattern: &BindingPattern,
        ty: TypeId,
        mutable: bool,
        initialized: bool,
    ) {
        match pattern {
            BindingPattern::Ident { name, .. } => {
                let symbol = self.symbol_at(name.span);
                self.record_binding(symbol, ty);
                self.bind_local(
                    &name.name,
                    LocalBinding {
                        symbol,
                        ty,
                        mutable,
                        initialized,
                    },
                );
            }
            BindingPattern::Array { elements, rest, .. } => {
                let (fixed, rest_ty) = self.destructure_types(ty, elements.len());
                for (index, element) in elements.iter().enumerate() {
                    if let Some(element) = element {
                        let element_ty = fixed.get(index).copied().unwrap_or(TypeId::UNKNOWN);
                        self.bind_pattern_with_state(element, element_ty, mutable, initialized);
                    }
                }
                if let Some(rest) = rest {
                    let rest_ty = rest_ty.unwrap_or(TypeId::UNKNOWN);
                    self.bind_pattern_with_state(rest, rest_ty, mutable, initialized);
                }
            }
        }
    }

    /// Binds the variables introduced by a match or catch `Pattern`.
    pub(crate) fn bind_pattern(&mut self, pattern: &Pattern, ty: TypeId) {
        let mut bindings = BTreeMap::new();
        self.collect_pattern_bindings(pattern, ty, &mut bindings);
        for (name, (symbol, types, mutable)) in bindings {
            let ty = self.arena_mut().union(&types);
            self.record_binding(symbol, ty);
            self.bind_local(
                &name,
                LocalBinding {
                    symbol,
                    ty,
                    mutable,
                    initialized: true,
                },
            );
        }
    }

    /// Collect pattern bindings before installing them in the local frame.
    ///
    /// In an or-pattern, each alternative is a possible source of the same
    /// binding.  The binding therefore has the union of all alternative
    /// types, rather than the type of whichever alternative happened to be
    /// visited last.
    fn collect_pattern_bindings(
        &mut self,
        pattern: &Pattern,
        ty: TypeId,
        bindings: &mut BTreeMap<String, (Option<crate::symbol::SymbolId>, Vec<TypeId>, bool)>,
    ) {
        match &pattern.kind {
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.collect_pattern_bindings(alternative, ty, bindings);
                }
            }
            PatternKind::Ident { is_mutable, name } => {
                let entry = bindings
                    .entry(name.name.clone())
                    .or_insert_with(|| (self.symbol_at(name.span), Vec::new(), false));
                entry.1.push(ty);
                if entry.1.len() == 1 {
                    entry.2 = *is_mutable;
                } else if entry.2 != *is_mutable {
                    entry.2 = false;
                }
            }
            PatternKind::Wildcard | PatternKind::Literal(_) | PatternKind::FloatConstant(_) => {}
            PatternKind::Type {
                is_mutable,
                name,
                ty: type_node,
            } => {
                let bound = self.lower_type(type_node);
                let entry = bindings
                    .entry(name.name.clone())
                    .or_insert_with(|| (self.symbol_at(name.span), Vec::new(), false));
                entry.1.push(bound);
                if entry.1.len() == 1 {
                    entry.2 = *is_mutable;
                } else if entry.2 != *is_mutable {
                    entry.2 = false;
                }
            }
            PatternKind::Array { elements, rest } => {
                let (fixed, rest_ty) = self.destructure_types(ty, elements.len());
                for (index, element) in elements.iter().enumerate() {
                    if let Some(element) = element {
                        self.collect_pattern_bindings(
                            element,
                            fixed.get(index).copied().unwrap_or(TypeId::UNKNOWN),
                            bindings,
                        );
                    }
                }
                if let Some(rest) = rest {
                    self.collect_pattern_bindings(
                        rest,
                        rest_ty.unwrap_or(TypeId::UNKNOWN),
                        bindings,
                    );
                }
            }
            PatternKind::Enum { path, args } => {
                let Some(args) = args else {
                    return;
                };
                let Some(payloads) = self.enum_variant_payloads(path, ty) else {
                    return;
                };
                for (arg, payload) in args.iter().zip(payloads) {
                    self.collect_pattern_bindings(arg, payload, bindings);
                }
            }
        }
    }

    /// Computes the fixed element types and optional rest type for an array
    /// destructuring of `ty` with `count` fixed positions.
    pub(super) fn destructure_types(
        &mut self,
        ty: TypeId,
        count: usize,
    ) -> (Vec<TypeId>, Option<TypeId>) {
        match self.arena().get(ty).clone() {
            Type::Tuple {
                is_readonly,
                elements,
            } => {
                let rest_index = elements.iter().position(|element| element.is_rest);
                let mut fixed = Vec::with_capacity(count);
                for index in 0..count {
                    let element_ty = match elements.get(index) {
                        Some(element) if !element.is_rest => element.ty,
                        Some(element) => self
                            .arena()
                            .array_element(element.ty)
                            .unwrap_or(TypeId::UNKNOWN),
                        None => rest_index
                            .and_then(|rest_index| elements.get(rest_index))
                            .map(|element| {
                                self.arena()
                                    .array_element(element.ty)
                                    .unwrap_or(TypeId::UNKNOWN)
                            })
                            .unwrap_or(TypeId::UNKNOWN),
                    };
                    fixed.push(element_ty);
                }
                let mut remaining = Vec::new();
                for element in elements.iter().skip(count) {
                    if element.is_rest {
                        remaining.push(
                            self.arena()
                                .array_element(element.ty)
                                .unwrap_or(TypeId::UNKNOWN),
                        );
                    } else {
                        remaining.push(element.ty);
                    }
                }
                let rest_ty = if remaining.is_empty() {
                    self.arena_mut().array(TypeId::UNKNOWN, is_readonly)
                } else {
                    let element = self.arena_mut().union(&remaining);
                    self.arena_mut().array(element, is_readonly)
                };
                (fixed, Some(rest_ty))
            }
            Type::Nominal { .. } if self.array_element_of(ty).is_some() => {
                let element = self.array_element_of(ty).unwrap_or(TypeId::UNKNOWN);
                (vec![element; count], Some(ty))
            }
            _ if self.is_string_like(ty) => {
                let string = self.string_type();
                (vec![string; count], Some(string))
            }
            _ if ty == TypeId::UNKNOWN || ty == TypeId::ERROR => (vec![ty; count], Some(ty)),
            _ => (vec![TypeId::UNKNOWN; count], Some(TypeId::UNKNOWN)),
        }
    }

    /// Looks up the payload types of an enum variant named by `path`,
    /// substituted with the type arguments of `scrutinee_ty`.
    pub(super) fn enum_variant_payloads(
        &mut self,
        path: &QualifiedName,
        scrutinee_ty: TypeId,
    ) -> Option<Vec<TypeId>> {
        let first = path.parts.first()?;
        let enum_symbol = self
            .analysis
            .symbols
            .lookup_type(self.module_scope, &first.name)?;
        let mut member = enum_symbol;
        for part in path.parts.iter().skip(1) {
            member = self
                .analysis
                .symbols
                .lookup_member_in_namespace(member, &part.name)?;
        }
        let info = self.world.registry.enumeration(enum_symbol)?.clone();
        let variant_name = path.parts.last().map(|part| part.name.as_str())?;
        let variant = info
            .variants
            .iter()
            .find(|variant| variant.name == variant_name)?;
        let type_args = self
            .nominal_parts(scrutinee_ty)
            .map(|(_, args)| args)
            .unwrap_or_default();
        let subst = self.nominal_subst(enum_symbol, &type_args);
        let payloads = variant
            .payload
            .iter()
            .map(|payload| self.substitute_type(*payload, &subst))
            .collect();
        Some(payloads)
    }
}
/// Returns whether `block` guarantees that control leaves through `return`.
pub(crate) fn block_returns(block: &BlockStmt) -> bool {
    block.statements.iter().any(statement_returns)
}

fn statement_returns(statement: &Statement) -> bool {
    match &statement.kind {
        StmtKind::Return(_) | StmtKind::Throw(_) => true,
        StmtKind::Block(block) => block_returns(block),
        StmtKind::If(if_stmt) => {
            statement_returns(&if_stmt.then_branch)
                && if_stmt
                    .else_branch
                    .as_ref()
                    .is_some_and(|branch| statement_returns(branch))
        }
        StmtKind::Try(try_stmt) => {
            if try_stmt.finally.as_ref().is_some_and(block_returns) {
                true
            } else {
                block_returns(&try_stmt.body)
                    && (try_stmt.catches.is_empty()
                        || try_stmt
                            .catches
                            .iter()
                            .all(|catch| block_returns(&catch.body)))
            }
        }
        _ => false,
    }
}
