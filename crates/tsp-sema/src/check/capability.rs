//! Placement and argument validation for the built-in `@Inject` / `@Provide`
//! capability macros.
//!
//! Declaration-head `@Inject(...)` arguments are lowered together with the
//! callable type. This module handles the binding forms (`@Inject const` and
//! `@Provide const/using`) and records the exact export keys consumed by the
//! effects pass.

use tsp_syntax::ast::{
    Annotation, AnnotationArg, BindingPattern, Expr, ExprKind, LiteralKind, Statement, StmtKind,
    TypeKind, TypeNode, VariableKind, VariableStmt,
};

use super::{CapabilityAnnotation, TypeChecker};
use crate::ty::arena::{normalize_capabilities, CapabilityKey};
use crate::ty::TypeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CapabilityMacro {
    Inject,
    Provide,
}

impl TypeChecker<'_> {
    fn capability_macro(&self, annotation: &Annotation) -> Option<CapabilityMacro> {
        if crate::is_std_macro_annotation(self.analysis, annotation, "Inject") {
            Some(CapabilityMacro::Inject)
        } else if crate::is_std_macro_annotation(self.analysis, annotation, "Provide") {
            Some(CapabilityMacro::Provide)
        } else {
            None
        }
    }

    pub(crate) fn is_capability_annotation(&self, annotation: &Annotation, name: &str) -> bool {
        crate::is_std_macro_annotation(self.analysis, annotation, name)
    }

    /// Returns the `effect` declaration symbol when `ty` is an instantiated
    /// control-flow effect type.
    pub(crate) fn effect_symbol_of_type(&self, ty: TypeId) -> Option<crate::SymbolId> {
        match self.arena().get(ty) {
            crate::ty::arena::Type::Nominal { symbol, .. }
                if self.world.registry.is_effect(*symbol) =>
            {
                Some(*symbol)
            }
            _ => None,
        }
    }

    /// Validates non-variable statement annotations. Variable declarations own
    /// their capability validation because `@Provide` depends on the binding
    /// type.
    /// `@Forward` is a parameter annotation; reject it anywhere a declaration
    /// or statement carries annotations.
    pub(crate) fn check_forward_placement(&mut self, annotations: &[Annotation]) {
        for annotation in annotations {
            if crate::is_std_macro_annotation(self.analysis, annotation, "Forward") {
                self.error(
                    "E4051",
                    "`@Forward` is only valid on a callable parameter",
                    annotation.span,
                );
            }
        }
    }

    pub(crate) fn check_capability_statement_annotations(&mut self, statement: &Statement) {
        if matches!(statement.kind, StmtKind::Variable(_)) {
            return;
        }
        self.check_forward_placement(&statement.annotations);
        for annotation in &statement.annotations {
            match self.capability_macro(annotation) {
                Some(CapabilityMacro::Provide) => {
                    self.error(
                        "E4050",
                        "`@Provide` is only valid on a `const`, `using`, or `await using` declaration with an initializer",
                        annotation.span,
                    );
                }
                Some(CapabilityMacro::Inject) => {
                    // Declaration-head forms are validated while their
                    // callable types are lowered. Other statements are not
                    // injectable declarations.
                    if !is_injectable_declaration(statement) {
                        self.error(
                            "E4051",
                            "`@Inject` is not valid on this statement",
                            annotation.span,
                        );
                    }
                }
                None => {}
            }
        }
    }

    /// Validates `@Inject` / `@Provide` on a variable statement and returns
    /// whether an uninitialized `@Inject` binding supplies the local value.
    pub(crate) fn check_variable_capability_annotations(
        &mut self,
        variable: &VariableStmt,
        declared: Option<TypeId>,
        annotations: &[Annotation],
    ) -> bool {
        self.check_forward_placement(annotations);
        let mut injected = false;
        let mut provided = false;
        for annotation in annotations {
            let Some(kind) = self.capability_macro(annotation) else {
                continue;
            };
            match kind {
                CapabilityMacro::Inject => {
                    if injected {
                        self.error(
                            "E4052",
                            "a binding may have only one `@Inject` annotation",
                            annotation.span,
                        );
                        continue;
                    }
                    injected = true;
                    if variable.kind != VariableKind::Const {
                        self.error(
                            "E4053",
                            "`@Inject` on a binding is only valid on `const`",
                            annotation.span,
                        );
                    }
                    if variable.default.is_some() {
                        self.error(
                            "E4054",
                            "an `@Inject const` binding must not have an initializer",
                            annotation.span,
                        );
                    }
                    if !matches!(variable.pattern, BindingPattern::Ident { .. }) {
                        self.error(
                            "E4055",
                            "an `@Inject` binding must bind a single identifier",
                            annotation.span,
                        );
                    }
                    if variable.ty.is_none() || declared.is_none() {
                        self.error(
                            "E4056",
                            "an `@Inject` binding must have an explicit type annotation",
                            annotation.span,
                        );
                    }
                    if let Some(tag) = self.capability_tag_argument(annotation, "Inject") {
                        if tag.is_some()
                            && declared.is_some_and(|ty| self.effect_symbol_of_type(ty).is_some())
                        {
                            self.error(
                                "E4064",
                                "string tags are not allowed for `effect` capabilities",
                                annotation.span,
                            );
                        }
                        self.result
                            .capability_annotations
                            .insert(annotation.span, CapabilityAnnotation::InjectBinding { tag });
                    }
                }
                CapabilityMacro::Provide => {
                    if provided {
                        self.error(
                            "E4057",
                            "a declaration may have only one `@Provide` annotation",
                            annotation.span,
                        );
                        continue;
                    }
                    provided = true;
                    if !matches!(variable.kind, VariableKind::Const | VariableKind::Using) {
                        self.error(
                            "E4050",
                            "`@Provide` is only valid on a `const`, `using`, or `await using` declaration",
                            annotation.span,
                        );
                    }
                    if !matches!(variable.pattern, BindingPattern::Ident { .. }) {
                        self.error(
                            "E4058",
                            "a `@Provide` declaration must bind a single identifier",
                            annotation.span,
                        );
                    }
                    if variable.default.is_none() {
                        self.error(
                            "E4059",
                            "a `@Provide` declaration must have an initializer",
                            annotation.span,
                        );
                    }
                    if declared.is_some_and(|ty| self.effect_symbol_of_type(ty).is_some()) {
                        self.error(
                            "E4065",
                            "`@Provide` cannot export an `effect` type; handle effects with `try ... catch (Eff.op(...), resume)`",
                            annotation.span,
                        );
                    }
                }
            }
        }
        if injected && provided {
            if let Some(annotation) = annotations.iter().find(|annotation| {
                matches!(
                    self.capability_macro(annotation),
                    Some(CapabilityMacro::Provide)
                )
            }) {
                self.error(
                    "E4060",
                    "`@Inject` and `@Provide` cannot be combined on the same binding",
                    annotation.span,
                );
            }
        }
        injected
    }

    /// Resolves `@Provide` capability keys after the binding's initializer has
    /// been checked so inferred bindings (without an explicit `: Type`) work.
    pub(crate) fn finalize_provide_annotations(
        &mut self,
        variable: &VariableStmt,
        declared: Option<TypeId>,
        annotations: &[Annotation],
    ) {
        let inferred = match &variable.pattern {
            BindingPattern::Ident { name, .. } => self
                .analysis
                .span_refs
                .get(&name.span)
                .copied()
                .and_then(|symbol| self.result.binding_types.get(&symbol).copied()),
            _ => None,
        };
        let Some(binding) = declared
            .or(inferred)
            .filter(|ty| !matches!(*ty, TypeId::UNKNOWN | TypeId::ERROR))
        else {
            return;
        };
        let mut seen = false;
        for annotation in annotations {
            if !matches!(
                self.capability_macro(annotation),
                Some(CapabilityMacro::Provide)
            ) {
                continue;
            }
            if seen {
                continue;
            }
            seen = true;
            if self.effect_symbol_of_type(binding).is_some() {
                self.error(
                    "E4065",
                    "`@Provide` cannot export an `effect` type; handle effects with `try ... catch (Eff.op(...), resume)`",
                    annotation.span,
                );
                continue;
            }
            if let Some(keys) = self.capability_provide_keys(annotation, binding, "Provide") {
                self.result
                    .capability_annotations
                    .insert(annotation.span, CapabilityAnnotation::Provide { keys });
            }
        }
    }

    pub(crate) fn class_field_capability_macro(
        &mut self,
        annotations: &[Annotation],
        is_readonly: bool,
        has_static: bool,
        ty: Option<&TypeNode>,
        default: Option<&Expr>,
    ) -> bool {
        self.check_forward_placement(annotations);
        let field_is_effect = ty
            .map(|node| self.lower_type(node))
            .is_some_and(|lowered| self.effect_symbol_of_type(lowered).is_some());
        let mut injected = false;
        for annotation in annotations {
            match self.capability_macro(annotation) {
                Some(CapabilityMacro::Inject) => {
                    injected = true;
                    if field_is_effect {
                        self.error(
                            "E4066",
                            "`@Inject` is not allowed on a class field of `effect` type; declare a local `@Inject const` handle instead",
                            annotation.span,
                        );
                    }
                    if !is_readonly || has_static {
                        self.error(
                            "E4061",
                            "`@Inject` is only valid on a non-static `readonly` class field",
                            annotation.span,
                        );
                    }
                    if ty.is_none() {
                        self.error(
                            "E4062",
                            "an `@Inject` field must have an explicit type annotation",
                            annotation.span,
                        );
                    }
                    if default.is_some() {
                        self.error(
                            "E4063",
                            "an `@Inject` field must not have an initializer",
                            annotation.span,
                        );
                    }
                    if let Some(tag) = self.capability_tag_argument(annotation, "Inject") {
                        self.result
                            .capability_annotations
                            .insert(annotation.span, CapabilityAnnotation::InjectBinding { tag });
                    }
                }
                Some(CapabilityMacro::Provide) => {
                    self.error(
                        "E4050",
                        "`@Provide` is not valid on a class member",
                        annotation.span,
                    );
                }
                None => {}
            }
        }
        injected
    }

    /// Validates capability annotations on function, method, constructor,
    /// class, and interface declarations. `@Inject` is lowered into the
    /// declaration's callable type; this pass additionally rejects misplaced
    /// `@Provide` and validates class-level injection keys.
    pub(crate) fn check_declaration_capability_annotations(
        &mut self,
        annotations: &[Annotation],
        allow_inject: bool,
    ) {
        self.check_forward_placement(annotations);
        for annotation in annotations {
            match self.capability_macro(annotation) {
                Some(CapabilityMacro::Provide) => {
                    self.error(
                        "E4050",
                        "`@Provide` is only valid on a `const`, `using`, or `await using` declaration",
                        annotation.span,
                    );
                }
                Some(CapabilityMacro::Inject) if !allow_inject => {
                    self.error(
                        "E4051",
                        "`@Inject` is not valid on this declaration",
                        annotation.span,
                    );
                }
                _ => {}
            }
        }
    }

    fn capability_tag_argument(
        &mut self,
        annotation: &Annotation,
        name: &str,
    ) -> Option<Option<String>> {
        let Some(arguments) = annotation.arguments.as_deref() else {
            return Some(None);
        };
        if arguments.is_empty() {
            return Some(None);
        }
        if arguments.len() != 1 {
            self.error(
                "E4045",
                format!(
                    "`@{name}` on a binding accepts no arguments or one compile-time string tag"
                ),
                annotation.span,
            );
            return None;
        }
        let AnnotationArg::Expr(expr) = &arguments[0] else {
            self.error(
                "E4045",
                format!("`@{name}` on a binding accepts only a compile-time string tag"),
                arguments[0].span(),
            );
            return None;
        };
        match literal_tag(expr) {
            Some(tag) => Some(Some(tag)),
            None => {
                self.error(
                    "E4045",
                    format!("`@{name}` tag must be a compile-time string literal"),
                    arguments[0].span(),
                );
                None
            }
        }
    }

    fn capability_provide_keys(
        &mut self,
        annotation: &Annotation,
        binding: TypeId,
        name: &str,
    ) -> Option<Vec<CapabilityKey>> {
        let mut types = Vec::new();
        let mut tag = None;
        if let Some(arguments) = annotation.arguments.as_deref() {
            for argument in arguments {
                match argument {
                    AnnotationArg::Type(ty) => types.push(self.lower_type(ty)),
                    AnnotationArg::Spread(_) => {
                        self.error(
                            "E4043",
                            "spread arguments are not allowed in `@Provide`",
                            argument.span(),
                        );
                        return None;
                    }
                    AnnotationArg::Expr(expr) => {
                        if let Some(text) = literal_tag(expr) {
                            if tag.is_some() {
                                self.error(
                                    "E4041",
                                    "`@Provide` accepts at most one string tag per annotation",
                                    argument.span(),
                                );
                                return None;
                            }
                            tag = Some(text);
                        } else if let Some(reference) = crate::types::expr_as_type_reference(expr) {
                            let node = TypeNode {
                                id: expr.id,
                                span: expr.span,
                                kind: TypeKind::Reference(reference),
                            };
                            types.push(self.lower_type(&node));
                        } else {
                            self.error(
                                "E4044",
                                format!(
                                    "`@{name}` arguments must be capability types or a compile-time string literal tag"
                                ),
                                argument.span(),
                            );
                            return None;
                        }
                    }
                }
            }
        }
        let keys = if types.is_empty() {
            vec![CapabilityKey::new(binding, tag)]
        } else {
            if tag.is_some() && types.len() != 1 {
                self.error(
                    "E4042",
                    "`@Provide(...)` may not mix multiple capability types with a string tag",
                    annotation.span,
                );
                return None;
            }
            let mut keys = Vec::new();
            for exported in types {
                if !matches!(exported, TypeId::ERROR | TypeId::UNKNOWN)
                    && !matches!(binding, TypeId::ERROR | TypeId::UNKNOWN)
                    && !self.is_assignable(binding, exported)
                {
                    self.error(
                        "E4064",
                        format!(
                            "`@Provide` binding of type `{}` is not assignable to exported capability `{}`",
                            self.display(binding),
                            self.display(exported)
                        ),
                        annotation.span,
                    );
                    return None;
                }
                keys.push(CapabilityKey::new(exported, tag.clone()));
            }
            keys
        };
        let mut keys = keys;
        normalize_capabilities(&mut keys);
        Some(keys)
    }
}

fn literal_tag(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Literal(literal) => match &literal.kind {
            LiteralKind::String(raw) => Some(tsp_syntax::decode_string_literal(raw)),
            _ => None,
        },
        ExprKind::Paren(inner) => literal_tag(inner),
        _ => None,
    }
}

fn is_injectable_declaration(statement: &Statement) -> bool {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return false;
    };
    matches!(
        declaration.as_ref(),
        tsp_syntax::ast::Declaration::Function(_)
            | tsp_syntax::ast::Declaration::Class(_)
            | tsp_syntax::ast::Declaration::Interface(_)
    )
}
