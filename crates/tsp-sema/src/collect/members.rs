//! Class, interface, and enum declaration collection.
//!
//! Member symbols live in the owning type's namespace scope so qualified
//! lookups and position queries can find both the declaration name and its
//! declaring type. Kept separate from `collect.rs` to keep each file small.

use tsp_syntax::ast::{
    ClassDeclaration, ClassMember, EffectDeclaration, EnumBody, EnumDeclaration, Ident,
    InterfaceMember, NodeId, VariableKind,
};

use crate::symbol::{
    ensure_namespace_scope, existing_symbols, ExportTarget, ScopeId, Slots, SymbolId, SymbolKind,
};

use super::{DeclareCtx, ModifierDecl};

impl DeclareCtx<'_> {
    pub(super) fn class(
        &mut self,
        scope: ScopeId,
        class: &ClassDeclaration,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        let decl = ModifierDecl {
            name: class.name.as_ref(),
            export: class.export,
            kind: SymbolKind::Class,
            slots: Slots::Both,
            decl_node,
            span: class.span,
        };
        let Some(symbol) = self.declare_with_modifier(scope, module_level, decl) else {
            return;
        };
        let member_scope = ensure_namespace_scope(self.symbols, symbol, scope);
        for member in &class.members {
            self.class_member(member_scope, member);
        }
    }

    /// Declares named interface members inside the interface's member scope.
    pub(super) fn interface_members(
        &mut self,
        scope: ScopeId,
        symbol: SymbolId,
        members: &[InterfaceMember],
    ) {
        let member_scope = ensure_namespace_scope(self.symbols, symbol, scope);
        for member in members {
            self.interface_member(member_scope, member);
        }
    }

    fn class_member(&mut self, scope: ScopeId, member: &ClassMember) {
        match member {
            ClassMember::Field { name, .. } => {
                self.member(scope, name, SymbolKind::Variable(VariableKind::Const));
            }
            ClassMember::Method { name, .. }
            | ClassMember::Getter { name, .. }
            | ClassMember::Setter { name, .. } => {
                self.member(scope, name, SymbolKind::Function);
            }
            ClassMember::Constructor { .. } | ClassMember::StaticBlock { .. } => {}
        }
    }

    fn interface_member(&mut self, scope: ScopeId, member: &InterfaceMember) {
        match member {
            InterfaceMember::Field { name, .. } => {
                self.member(scope, name, SymbolKind::Variable(VariableKind::Const));
            }
            InterfaceMember::Method { name, .. }
            | InterfaceMember::Getter { name, .. }
            | InterfaceMember::Setter { name, .. } => {
                self.member(scope, name, SymbolKind::Function);
            }
            InterfaceMember::CallSignature { .. } | InterfaceMember::ConstructSignature { .. } => {}
        }
    }

    fn member(&mut self, scope: ScopeId, name: &Ident, kind: SymbolKind) {
        if name.name.is_empty() {
            return;
        }
        if let Some(&existing) = existing_symbols(self.symbols, scope, &name.name).first() {
            self.span_refs.insert(name.span, existing);
            return;
        }
        let symbol = self.new_symbol(&name.name, kind, name.span, None, false);
        self.symbols.bind_value(scope, name.name.clone(), symbol);
        self.span_refs.insert(name.span, symbol);
    }

    /// Declares an `effect` in the type namespace and its operations in the
    /// effect's member scope so `Eff.op` references resolve to the signature.
    pub(super) fn effect(
        &mut self,
        scope: ScopeId,
        effect: &EffectDeclaration,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        let symbol = self.simple(
            scope,
            &effect.name,
            SymbolKind::Effect,
            Slots::Type,
            (module_level && effect.is_export).then_some(crate::collect::ExportShape::Type),
            decl_node,
        );
        let member_scope = ensure_namespace_scope(self.symbols, symbol, scope);
        for operation in &effect.operations {
            if operation.name.name.is_empty() {
                continue;
            }
            self.member(member_scope, &operation.name, SymbolKind::Function);
        }
    }

    pub(super) fn enum_decl(
        &mut self,
        scope: ScopeId,
        enumeration: &EnumDeclaration,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        let symbol = self.declare(
            scope,
            &enumeration.name,
            SymbolKind::Enum,
            Slots::Both,
            decl_node,
            enumeration.is_export,
        );
        let enum_scope = ensure_namespace_scope(self.symbols, symbol, scope);
        let names: Vec<&Ident> = match &enumeration.body {
            EnumBody::Constant(members) => members.iter().map(|member| &member.name).collect(),
            EnumBody::Tagged(members) => members.iter().map(|member| &member.name).collect(),
        };
        for name in names {
            self.declare(
                enum_scope,
                name,
                SymbolKind::EnumMember,
                Slots::Both,
                None,
                false,
            );
        }
        self.export_if(
            module_level && enumeration.is_export,
            &enumeration.name,
            ExportTarget::both(symbol, enumeration.name.span),
        );
    }
}
