//! Pass 2: type, annotation, and type-level match reference resolution.
//!
//! Resolves named types (including qualified paths such as `Int.Int32`),
//! annotation names and arguments, type computation blocks, and `infer`
//! bindings. Resolved symbols are recorded in `type_refs`; failures produce
//! explicit `cannot find type` / `cannot find annotation` diagnostics.

use std::collections::HashSet;

use tsp_diagnostics::{Diagnostic, Span};
use tsp_syntax::ast::{
    Annotation, AnnotationArg, BindingPattern, Expr, ExprKind, Ident, NodeId, Parameter,
    QualifiedName, TypeKind, TypeMatch, TypeMatchArmBody, TypeMatchBlock, TypeMatchBlockItem,
    TypeMatchPattern, TypeNode, TypeQuery, TypeReference,
};

use crate::bindings::declare_type_alias;
use crate::resolve::Resolver;
use crate::symbol::{ScopeId, ScopeKind, SymbolId, SymbolKind};

impl Resolver<'_> {
    // ------------------------------------------------------------------
    // Annotations and types
    // ------------------------------------------------------------------

    /// Resolves annotation names and their argument expressions.
    pub(crate) fn resolve_annotations(&mut self, annotations: &[Annotation], scope: ScopeId) {
        self.resolve_annotations_for_params(annotations, scope, &[]);
    }

    /// Resolves annotations on a callable whose `@Throws(...)` / `@Inject(...)`
    /// arguments may name one of its callable parameters instead of a type.
    pub(crate) fn resolve_callable_annotations(
        &mut self,
        annotations: &[Annotation],
        scope: ScopeId,
        params: &[Parameter],
    ) {
        let names: Vec<&str> = params
            .iter()
            .filter_map(|param| match &param.pattern {
                BindingPattern::Ident { name, .. } if !name.name.is_empty() => {
                    Some(name.name.as_str())
                }
                _ => None,
            })
            .collect();
        for annotation in annotations {
            let mut annotation_symbol = None;
            match self.lookup_qualified_segments(scope, &annotation.name, false) {
                Some(segments) => {
                    self.record_qualified_refs(&annotation.name, &segments);
                    annotation_symbol = segments.last().map(|&(_, symbol)| symbol);
                }
                None => {
                    let display = display_qualified(&annotation.name);
                    self.diagnostics.push(
                        Diagnostic::error(format!("cannot find annotation `{display}`"))
                            .with_code("E2008")
                            .with_primary(annotation.name.span, "annotation not found"),
                    );
                }
            }
            let type_arguments = annotation_symbol
                .map(|symbol| self.is_type_annotation_macro(symbol))
                .unwrap_or(false);
            if let Some(arguments) = &annotation.arguments {
                for argument in arguments {
                    match argument {
                        AnnotationArg::Type(ty) => {
                            if type_arguments
                                && !names.is_empty()
                                && type_node_is_param_reference(ty, &names)
                            {
                                continue;
                            }
                            self.resolve_type(ty, scope);
                        }
                        AnnotationArg::Expr(expr) | AnnotationArg::Spread(expr) => {
                            if type_arguments {
                                if let Some(reference) = expr_as_type_reference(expr) {
                                    if names.contains(&reference.name.parts[0].name.as_str())
                                        && reference.name.parts.len() == 1
                                        && reference.type_args.is_empty()
                                    {
                                        continue;
                                    }
                                    self.resolve_type_reference(&reference, scope, Some(expr.id));
                                } else {
                                    self.resolve_expr(expr, scope);
                                }
                            } else {
                                self.resolve_expr(expr, scope);
                            }
                        }
                    }
                }
            }
        }
    }

    fn resolve_annotations_for_params(
        &mut self,
        annotations: &[Annotation],
        scope: ScopeId,
        _params: &[Parameter],
    ) {
        for annotation in annotations {
            let mut annotation_symbol = None;
            match self.lookup_qualified_segments(scope, &annotation.name, false) {
                Some(segments) => {
                    self.record_qualified_refs(&annotation.name, &segments);
                    annotation_symbol = segments.last().map(|&(_, symbol)| symbol);
                }
                None => {
                    let display = display_qualified(&annotation.name);
                    self.diagnostics.push(
                        Diagnostic::error(format!("cannot find annotation `{display}`"))
                            .with_code("E2008")
                            .with_primary(annotation.name.span, "annotation not found"),
                    );
                }
            }
            let type_arguments = annotation_symbol
                .map(|symbol| self.is_type_annotation_macro(symbol))
                .unwrap_or(false);
            if let Some(arguments) = &annotation.arguments {
                for argument in arguments {
                    match argument {
                        AnnotationArg::Type(ty) => self.resolve_type(ty, scope),
                        AnnotationArg::Expr(expr) | AnnotationArg::Spread(expr) => {
                            if type_arguments {
                                if let Some(reference) = expr_as_type_reference(expr) {
                                    self.resolve_type_reference(&reference, scope, Some(expr.id));
                                } else {
                                    self.resolve_expr(expr, scope);
                                }
                            } else {
                                self.resolve_expr(expr, scope);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Built-in standard-library macros whose arguments denote types
    /// (`@Throws(E)`, `@Inject(Repository<User>)`, `@Provide(...)`).
    fn is_type_annotation_macro(&self, symbol: SymbolId) -> bool {
        let symbol = self.symbols.symbol(symbol);
        symbol.kind == SymbolKind::Macro
            && (symbol.module == self.std_module || self.std_alias_modules.contains(&symbol.module))
            && matches!(symbol.name.as_str(), "Throws" | "Inject" | "Provide")
    }

    /// Resolves every name occurring inside `ty`.
    pub(crate) fn resolve_type(&mut self, ty: &TypeNode, scope: ScopeId) {
        match &ty.kind {
            TypeKind::Conditional {
                check,
                extends,
                true_type,
                false_type,
            } => {
                self.resolve_type(check, scope);
                let extends_scope = self.scope_with_infer(extends, scope);
                self.resolve_type(extends, extends_scope);
                self.resolve_type(true_type, extends_scope);
                self.resolve_type(false_type, scope);
            }
            TypeKind::Union(items) | TypeKind::Intersection(items) => {
                for item in items {
                    self.resolve_type(item, scope);
                }
            }
            TypeKind::Readonly(inner) | TypeKind::Array(inner) | TypeKind::Paren(inner) => {
                self.resolve_type(inner, scope);
            }
            TypeKind::IndexedAccess { object, index } => {
                self.resolve_type(object, scope);
                self.resolve_type(index, scope);
            }
            TypeKind::Reference(reference) => {
                self.resolve_type_reference(reference, scope, Some(ty.id));
            }
            TypeKind::Tuple(elements) => {
                for element in elements {
                    self.resolve_type(&element.ty, scope);
                }
            }
            TypeKind::Literal(_) | TypeKind::Keyword(_) => {}
            TypeKind::TypeQuery(query) => {
                if let TypeQuery::QualifiedName(name) = query {
                    self.resolve_type_query_path(name, ty.id, scope);
                }
            }
            TypeKind::Infer { name, constraint } => {
                let symbol = self
                    .symbols
                    .lookup_type(scope, &name.name)
                    .unwrap_or_else(|| self.bind_type_parameter(scope, name));
                self.type_refs.insert((self.module, ty.id), symbol);
                if let Some(constraint) = constraint {
                    self.resolve_type(constraint, scope);
                }
            }
            TypeKind::Match(type_match) => self.resolve_type_match(type_match, scope),
            TypeKind::Function(function) => {
                let param_scope = self.resolve_type_params(&function.type_params, scope);
                self.resolve_callable_annotations(
                    &function.annotations,
                    param_scope,
                    &function.params,
                );
                for parameter in &function.params {
                    self.resolve_annotations(&parameter.annotations, param_scope);
                    if let Some(ty) = &parameter.ty {
                        self.resolve_type(ty, param_scope);
                    }
                    if let Some(default) = &parameter.default {
                        self.resolve_expr(default, param_scope);
                    }
                }
                self.resolve_type(&function.return_type, param_scope);
            }
        }
    }

    /// Resolves a named type reference and its type arguments.
    pub(crate) fn resolve_type_reference(
        &mut self,
        reference: &TypeReference,
        scope: ScopeId,
        node: Option<NodeId>,
    ) {
        match self.lookup_qualified_segments(scope, &reference.name, true) {
            Some(segments) => {
                self.record_qualified_refs(&reference.name, &segments);
                if let Some(node) = node {
                    if let Some(&(_, symbol)) = segments.last() {
                        self.type_refs.insert((self.module, node), symbol);
                    }
                }
            }
            None => {
                let display = display_qualified(&reference.name);
                self.diagnostics.push(
                    Diagnostic::error(format!("cannot find type `{display}`"))
                        .with_code("E2009")
                        .with_primary(reference.name.span, "not found in this scope"),
                );
            }
        }
        for argument in &reference.type_args {
            self.resolve_type(argument, scope);
        }
    }

    /// Resolves a type-level `match` expression, binding `infer` names per arm.
    pub(crate) fn resolve_type_match(&mut self, type_match: &TypeMatch, scope: ScopeId) {
        self.resolve_type(&type_match.scrutinee, scope);
        for arm in &type_match.arms {
            let arm_scope = self.symbols.add_scope(Some(scope), ScopeKind::MatchArm);
            if let TypeMatchPattern::Type(pattern) = &arm.pattern {
                self.bind_infer_names(pattern, arm_scope);
                self.resolve_type(pattern, arm_scope);
            }
            match &arm.body {
                TypeMatchArmBody::Type(ty) => self.resolve_type(ty, arm_scope),
                TypeMatchArmBody::Block(block) => self.resolve_type_match_block(block, arm_scope),
            }
        }
    }

    fn resolve_type_match_block(&mut self, block: &TypeMatchBlock, parent: ScopeId) {
        let scope = self.symbols.add_scope(Some(parent), ScopeKind::TypeBlock);
        for item in &block.items {
            if let TypeMatchBlockItem::TypeAlias(alias) = item {
                declare_type_alias(
                    self.symbols,
                    self.diagnostics,
                    &mut self.span_refs,
                    self.module,
                    scope,
                    &alias.name,
                );
            }
        }
        for item in &block.items {
            match item {
                TypeMatchBlockItem::TypeAlias(alias) => {
                    self.resolve_type_alias_stmt(alias, scope);
                }
                TypeMatchBlockItem::Return(return_stmt) => {
                    self.resolve_return(return_stmt, scope);
                }
                TypeMatchBlockItem::Match(nested) => self.resolve_type_match(nested, scope),
                TypeMatchBlockItem::Yield { ty, .. } => self.resolve_type(ty, scope),
            }
        }
        if let Some(tail) = &block.tail {
            self.resolve_type(tail, scope);
        }
    }

    /// Creates a child scope for `infer` names when `ty` introduces any.
    fn scope_with_infer(&mut self, ty: &TypeNode, parent: ScopeId) -> ScopeId {
        let mut names = Vec::new();
        collect_infer_names(ty, &mut names);
        if names.is_empty() {
            return parent;
        }
        let scope = self.symbols.add_scope(Some(parent), ScopeKind::TypeParams);
        self.bind_infers(&names, scope);
        scope
    }

    fn bind_infer_names(&mut self, ty: &TypeNode, scope: ScopeId) {
        let mut names = Vec::new();
        collect_infer_names(ty, &mut names);
        self.bind_infers(&names, scope);
    }

    fn bind_infers(&mut self, names: &[&Ident], scope: ScopeId) {
        for name in names {
            if !name.name.is_empty()
                && self
                    .symbols
                    .lookup_type_in_scope(scope, &name.name)
                    .is_none()
            {
                self.bind_type_parameter(scope, name);
            }
        }
    }

    fn resolve_type_query_path(&mut self, name: &QualifiedName, node: NodeId, scope: ScopeId) {
        let Some(first) = name.parts.first() else {
            return;
        };
        let mut symbol = match self.symbols.lookup_value(scope, &first.name) {
            Some(symbol) => symbol,
            None => {
                if self
                    .symbols
                    .lookup_type_only_binding(scope, &first.name)
                    .is_none()
                    && self.symbols.lookup_type(scope, &first.name).is_some()
                {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "`typeof` cannot be applied to `{}`: not a value",
                            first.name
                        ))
                        .with_code("E2103")
                        .with_primary(first.span, "expected a value declaration"),
                    );
                } else {
                    self.resolve_qualified_value(name, node, scope);
                }
                return;
            }
        };
        self.value_refs.insert((self.module, node), symbol);
        self.span_refs.entry(first.span).or_insert(symbol);
        for part in &name.parts[1..] {
            // Ordinary receivers are resolved from their types during lowering.
            if !matches!(
                self.symbols.symbol(symbol).kind,
                SymbolKind::Class | SymbolKind::Namespace | SymbolKind::Enum
            ) {
                return;
            }
            let Some(member) = self.symbols.lookup_member_in_namespace(symbol, &part.name) else {
                return;
            };
            symbol = member;
            self.span_refs.entry(part.span).or_insert(symbol);
        }
        self.span_refs.entry(name.span).or_insert(symbol);
    }

    /// Resolves a qualified path segment by segment, returning each segment's
    /// span and symbol. `type_only` selects the type namespace for the first
    /// segment (type references) or values with type fallback (annotations).
    fn lookup_qualified_segments(
        &self,
        scope: ScopeId,
        name: &QualifiedName,
        type_only: bool,
    ) -> Option<Vec<(Span, SymbolId)>> {
        let first = name.parts.first()?;
        let mut symbol = if type_only {
            self.symbols.lookup_type(scope, &first.name)?
        } else {
            self.symbols
                .lookup_value(scope, &first.name)
                .or_else(|| self.symbols.lookup_type(scope, &first.name))?
        };
        let mut seen = HashSet::new();
        seen.insert(symbol);
        let mut segments = vec![(first.span, symbol)];
        for part in &name.parts[1..] {
            symbol = self
                .symbols
                .lookup_member_in_namespace(symbol, &part.name)?;
            if !seen.insert(symbol) {
                return None;
            }
            segments.push((part.span, symbol));
        }
        Some(segments)
    }

    fn record_qualified_refs(&mut self, name: &QualifiedName, segments: &[(Span, SymbolId)]) {
        if let Some(&(_, symbol)) = segments.last() {
            self.span_refs.insert(name.span, symbol);
        }
        for &(span, symbol) in segments {
            self.span_refs.entry(span).or_insert(symbol);
        }
    }
}

fn display_qualified(name: &QualifiedName) -> String {
    name.parts
        .iter()
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

fn collect_infer_names<'a>(ty: &'a TypeNode, out: &mut Vec<&'a Ident>) {
    match &ty.kind {
        TypeKind::Infer { name, constraint } => {
            out.push(name);
            if let Some(constraint) = constraint {
                collect_infer_names(constraint, out);
            }
        }
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => {
            collect_infer_names(check, out);
            collect_infer_names(extends, out);
            collect_infer_names(true_type, out);
            collect_infer_names(false_type, out);
        }
        TypeKind::Union(items) | TypeKind::Intersection(items) => {
            for item in items {
                collect_infer_names(item, out);
            }
        }
        TypeKind::Function(function) => {
            for param in &function.type_params {
                if let Some(constraint) = &param.constraint {
                    collect_infer_names(constraint, out);
                }
                if let Some(default) = &param.default {
                    collect_infer_names(default, out);
                }
            }
            for param in &function.params {
                if let Some(ty) = &param.ty {
                    collect_infer_names(ty, out);
                }
            }
            collect_infer_names(&function.return_type, out);
        }
        TypeKind::Readonly(inner) | TypeKind::Array(inner) | TypeKind::Paren(inner) => {
            collect_infer_names(inner, out);
        }
        TypeKind::IndexedAccess { object, index } => {
            collect_infer_names(object, out);
            collect_infer_names(index, out);
        }
        TypeKind::Reference(reference) => {
            for argument in &reference.type_args {
                collect_infer_names(argument, out);
            }
        }
        TypeKind::Tuple(elements) => {
            for element in elements {
                collect_infer_names(&element.ty, out);
            }
        }
        TypeKind::Match(type_match) => {
            for arm in &type_match.arms {
                if let TypeMatchPattern::Type(pattern) = &arm.pattern {
                    collect_infer_names(pattern, out);
                }
            }
        }
        TypeKind::Literal(_) | TypeKind::Keyword(_) | TypeKind::TypeQuery(_) => {}
    }
}

/// Flattens a plain identifier / non-optional member chain (`ParseError`,
/// `Mod.ParseError`) into a [`TypeReference`] so it can be resolved as a type.
pub(crate) fn expr_as_type_reference(expr: &Expr) -> Option<TypeReference> {
    fn collect(expr: &Expr, parts: &mut Vec<Ident>) -> bool {
        match &expr.kind {
            ExprKind::Ident(ident) => {
                parts.push(ident.clone());
                true
            }
            ExprKind::Member {
                object,
                property,
                optional: false,
            } => {
                let mut prefix = Vec::new();
                if !collect(object, &mut prefix) {
                    return false;
                }
                prefix.push(property.clone());
                *parts = prefix;
                true
            }
            _ => false,
        }
    }
    let mut parts = Vec::new();
    if !collect(expr, &mut parts) || parts.is_empty() {
        return None;
    }
    let span = expr.span;
    Some(TypeReference {
        name: QualifiedName { parts, span },
        type_args: Vec::new(),
        span,
    })
}

fn type_node_is_param_reference(ty: &TypeNode, names: &[&str]) -> bool {
    match &ty.kind {
        TypeKind::Paren(inner) => type_node_is_param_reference(inner, names),
        TypeKind::Reference(reference) => {
            reference.name.parts.len() == 1
                && reference.type_args.is_empty()
                && names.contains(&reference.name.parts[0].name.as_str())
        }
        _ => false,
    }
}
