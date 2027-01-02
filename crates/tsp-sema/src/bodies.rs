//! Pass 2: declaration bodies, callable signatures, and member scopes.
//!
//! Resolves type parameters, parameters, return types, and bodies for
//! functions, macros, classes, interfaces, enums, and annotations. Each
//! callable gets fresh loop context so jumps cannot cross function boundaries.

use tsp_syntax::ast::{
    Annotation, AnnotationDeclaration, BlockStmt, ClassDeclaration, ClassMember, EffectDeclaration,
    EnumBody, EnumDeclaration, FunctionDeclaration, Ident, InterfaceDeclaration, InterfaceMember,
    MacroDeclaration, Parameter, TypeNode, TypeParameter,
};

use crate::bindings::{declare_binding_pattern, BindingDecl};
use crate::resolve::Resolver;
use crate::symbol::{ScopeId, ScopeKind, SymbolId, SymbolKind};

impl Resolver<'_> {
    pub(crate) fn resolve_type_params(
        &mut self,
        params: &[TypeParameter],
        parent: ScopeId,
    ) -> ScopeId {
        if params.is_empty() {
            return parent;
        }
        let scope = self.symbols.add_scope(Some(parent), ScopeKind::TypeParams);
        for param in params {
            let name = &param.name;
            let is_new = !name.name.is_empty()
                && self
                    .symbols
                    .lookup_type_in_scope(scope, &name.name)
                    .is_none();
            if is_new {
                self.bind_type_parameter(scope, name);
            }
        }
        for param in params {
            for ty in param.constraint.iter().chain(param.default.iter()) {
                self.resolve_type(ty, scope);
            }
        }
        scope
    }

    pub(crate) fn bind_type_parameter(&mut self, scope: ScopeId, name: &Ident) -> SymbolId {
        let symbol = self.symbols.add_symbol(
            name.name.clone(),
            SymbolKind::TypeParameter,
            self.module,
            name.span,
            None,
            false,
        );
        self.symbols.bind_type(scope, name.name.clone(), symbol);
        self.span_refs.insert(name.span, symbol);
        symbol
    }

    fn declare_parameters(&mut self, params: &[Parameter], scope: ScopeId) {
        for param in params {
            declare_binding_pattern(
                self.symbols,
                self.diagnostics,
                &mut self.span_refs,
                scope,
                &param.pattern,
                BindingDecl {
                    module: self.module,
                    kind: SymbolKind::Parameter,
                    decl_node: None,
                    is_exported: false,
                },
            );
        }
    }

    pub(crate) fn resolve_parameters(
        &mut self,
        params: &[Parameter],
        function_scope: ScopeId,
        type_scope: ScopeId,
    ) {
        self.declare_parameters(params, function_scope);
        for param in params {
            self.resolve_annotations(&param.annotations, type_scope);
            if let Some(ty) = &param.ty {
                self.resolve_type(ty, type_scope);
            }
            if let Some(default) = &param.default {
                self.resolve_expr(default, function_scope);
            }
        }
    }

    pub(crate) fn resolve_callable(
        &mut self,
        parent: ScopeId,
        type_params: &[TypeParameter],
        params: &[Parameter],
        return_type: Option<&TypeNode>,
        with_effects: &[TypeNode],
        body: Option<&BlockStmt>,
    ) {
        let saved_loops = std::mem::take(&mut self.loop_stack);
        // Generic names are visible from the function body, parameters, and
        // return type.  Keep the type-parameter scope outside the value scope
        // so the latter can resolve its enclosing type names.
        let type_scope = self.resolve_type_params(type_params, parent);
        let function_scope = self
            .symbols
            .add_scope(Some(type_scope), ScopeKind::Function);
        self.resolve_parameters(params, function_scope, type_scope);
        if let Some(return_type) = return_type {
            self.resolve_type(return_type, type_scope);
        }
        for effect in with_effects {
            self.resolve_type(effect, type_scope);
        }
        if let Some(body) = body {
            self.resolve_block(body, function_scope);
        }
        self.loop_stack = saved_loops;
    }

    pub(crate) fn resolve_isolated_block(
        &mut self,
        block: &BlockStmt,
        parent: ScopeId,
        kind: ScopeKind,
    ) {
        let saved_loops = std::mem::take(&mut self.loop_stack);
        let scope = self.symbols.add_scope(Some(parent), kind);
        self.resolve_block(block, scope);
        self.loop_stack = saved_loops;
    }

    pub(crate) fn resolve_function(&mut self, function: &FunctionDeclaration, scope: ScopeId) {
        self.resolve_callable_annotations(&function.annotations, scope, &function.params);
        self.resolve_callable(
            scope,
            &function.type_params,
            &function.params,
            function.return_type.as_ref(),
            &function.with_effects,
            function.body.as_ref(),
        );
    }

    pub(crate) fn resolve_macro(&mut self, macro_declaration: &MacroDeclaration, scope: ScopeId) {
        self.resolve_annotations(&macro_declaration.annotations, scope);
        self.resolve_callable(
            scope,
            &macro_declaration.type_params,
            &macro_declaration.params,
            macro_declaration.return_type.as_ref(),
            &[],
            macro_declaration.body.as_ref(),
        );
    }

    pub(crate) fn resolve_class(&mut self, class: &ClassDeclaration, scope: ScopeId) {
        self.resolve_annotations(&class.annotations, scope);
        let class_scope = self.symbols.add_scope(Some(scope), ScopeKind::Class);
        let type_scope = self.resolve_type_params(&class.type_params, class_scope);
        if let Some(extends) = &class.extends {
            self.resolve_type_reference(extends, type_scope, None);
        }
        for implements in &class.implements {
            self.resolve_type(implements, type_scope);
        }
        for member in &class.members {
            self.resolve_class_member(member, type_scope);
        }
    }

    fn resolve_class_member(&mut self, member: &ClassMember, scope: ScopeId) {
        match member {
            ClassMember::Field {
                annotations,
                ty,
                default,
                ..
            } => {
                self.resolve_annotations(annotations, scope);
                if let Some(ty) = ty {
                    self.resolve_type(ty, scope);
                }
                if let Some(default) = default {
                    self.resolve_expr(default, scope);
                }
            }
            ClassMember::Method {
                annotations,
                type_params,
                params,
                return_type,
                with_effects,
                body,
                ..
            } => self.resolve_member_callable(
                annotations,
                type_params,
                params,
                return_type.as_ref(),
                with_effects,
                body.as_ref(),
                scope,
            ),
            ClassMember::Getter {
                annotations,
                return_type,
                body,
                ..
            } => self.resolve_member_callable(
                annotations,
                &[],
                &[],
                return_type.as_ref(),
                &[],
                body.as_ref(),
                scope,
            ),
            ClassMember::Setter {
                annotations,
                param,
                body,
                ..
            } => self.resolve_member_callable(
                annotations,
                &[],
                std::slice::from_ref(param),
                None,
                &[],
                body.as_ref(),
                scope,
            ),
            ClassMember::Constructor {
                annotations,
                type_params,
                params,
                body,
                ..
            } => self.resolve_member_callable(
                annotations,
                type_params,
                params,
                None,
                &[],
                body.as_ref(),
                scope,
            ),
            ClassMember::StaticBlock { body, .. } => {
                self.resolve_isolated_block(body, scope, ScopeKind::Function);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_member_callable(
        &mut self,
        annotations: &[Annotation],
        type_params: &[TypeParameter],
        params: &[Parameter],
        return_type: Option<&TypeNode>,
        with_effects: &[TypeNode],
        body: Option<&BlockStmt>,
        scope: ScopeId,
    ) {
        self.resolve_callable_annotations(annotations, scope, params);
        self.resolve_callable(scope, type_params, params, return_type, with_effects, body);
    }

    pub(crate) fn resolve_interface(&mut self, interface: &InterfaceDeclaration, scope: ScopeId) {
        if interface
            .members
            .iter()
            .any(|member| matches!(member, InterfaceMember::CallSignature { .. }))
        {
            let params: Vec<_> = interface
                .members
                .iter()
                .filter_map(|member| match member {
                    InterfaceMember::CallSignature { params, .. } => Some(params.as_slice()),
                    _ => None,
                })
                .flatten()
                .cloned()
                .collect();
            self.resolve_callable_annotations(&interface.annotations, scope, &params);
        } else {
            self.resolve_annotations(&interface.annotations, scope);
        }
        let interface_scope = self.symbols.add_scope(Some(scope), ScopeKind::Interface);
        let type_scope = self.resolve_type_params(&interface.type_params, interface_scope);
        for extends in &interface.extends {
            self.resolve_type(extends, type_scope);
        }
        for member in &interface.members {
            self.resolve_interface_member(member, type_scope);
        }
    }

    fn resolve_interface_member(&mut self, member: &InterfaceMember, scope: ScopeId) {
        match member {
            InterfaceMember::Field {
                annotations, ty, ..
            } => {
                self.resolve_annotations(annotations, scope);
                self.resolve_type(ty, scope);
            }
            InterfaceMember::Method {
                annotations,
                type_params,
                params,
                return_type,
                with_effects,
                body,
                ..
            } => self.resolve_member_callable(
                annotations,
                type_params,
                params,
                return_type.as_ref(),
                with_effects,
                body.as_ref(),
                scope,
            ),
            InterfaceMember::Getter {
                annotations,
                return_type,
                body,
                ..
            } => self.resolve_member_callable(
                annotations,
                &[],
                &[],
                return_type.as_ref(),
                &[],
                body.as_ref(),
                scope,
            ),
            InterfaceMember::Setter {
                annotations,
                param,
                body,
                ..
            } => self.resolve_member_callable(
                annotations,
                &[],
                std::slice::from_ref(param),
                None,
                &[],
                body.as_ref(),
                scope,
            ),
            InterfaceMember::CallSignature {
                annotations,
                type_params,
                params,
                return_type,
                with_effects,
                ..
            } => self.resolve_member_callable(
                annotations,
                type_params,
                params,
                return_type.as_ref(),
                with_effects,
                None,
                scope,
            ),
            InterfaceMember::ConstructSignature {
                annotations,
                type_params,
                params,
                return_type,
                ..
            } => self.resolve_member_callable(
                annotations,
                type_params,
                params,
                return_type.as_ref(),
                &[],
                None,
                scope,
            ),
        }
    }

    pub(crate) fn resolve_effect(&mut self, effect: &EffectDeclaration, scope: ScopeId) {
        self.resolve_annotations(&effect.annotations, scope);
        let effect_scope = self.symbols.add_scope(Some(scope), ScopeKind::Interface);
        let type_scope = self.resolve_type_params(&effect.type_params, effect_scope);
        for extends in &effect.extends {
            self.resolve_type_reference(extends, type_scope, None);
        }
        for operation in &effect.operations {
            self.resolve_member_callable(
                &operation.annotations,
                &operation.type_params,
                &operation.params,
                Some(&operation.return_type),
                &[],
                None,
                type_scope,
            );
        }
    }

    pub(crate) fn resolve_enum(&mut self, enumeration: &EnumDeclaration, scope: ScopeId) {
        self.resolve_annotations(&enumeration.annotations, scope);
        let type_scope = self.resolve_type_params(&enumeration.type_params, scope);
        if let EnumBody::Tagged(members) = &enumeration.body {
            for member in members {
                self.resolve_callable(type_scope, &[], &member.params, None, &[], None);
            }
        }
    }

    pub(crate) fn resolve_annotation_decl(
        &mut self,
        annotation: &AnnotationDeclaration,
        scope: ScopeId,
    ) {
        self.resolve_annotations(&annotation.annotations, scope);
        if let Some(params) = &annotation.constructor_params {
            let saved_loops = std::mem::take(&mut self.loop_stack);
            let function_scope = self.symbols.add_scope(Some(scope), ScopeKind::Function);
            self.resolve_parameters(params, function_scope, function_scope);
            self.loop_stack = saved_loops;
        }
    }
}
