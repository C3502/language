//! Declaration walking for classes, interfaces, and enums.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    ClassDeclaration, ClassMember, Declaration, EffectDeclaration, EffectOperation, EnumBody,
    EnumDeclaration, Ident, InterfaceDeclaration, InterfaceMember, NodeId,
};

use super::walker::Walker;
use super::{type_parameter_display, DeclEntry, DeclKind, EnumMemberRef, OwnerInfo};

impl<'a> Walker<'a> {
    pub(super) fn declaration(
        &mut self,
        declaration: &'a Declaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        match declaration {
            Declaration::Class(class) => self.class(class, node, owner),
            Declaration::Interface(interface) => self.interface(interface, node, owner),
            Declaration::Effect(effect) => self.effect(effect, node, owner),
            Declaration::Enum(enumeration) => self.enumeration(enumeration, node, owner),
            Declaration::TypeBlock(type_decl) => self.type_block(type_decl, node, owner),
            Declaration::Function(function) => self.function(function, node, owner),
            Declaration::Namespace(namespace) => self.namespace(namespace, node),
            Declaration::Annotation(annotation) => self.annotation(annotation, node, owner),
            Declaration::Macro(macro_decl) => self.macro_declaration(macro_decl, node, owner),
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.statement(statement, &OwnerInfo::none(), false);
                }
            }
        }
    }

    pub(super) fn class(
        &mut self,
        class: &'a ClassDeclaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(class.span, &class.type_params);
        let Some(name) = &class.name else {
            return;
        };
        self.decls.push(DeclEntry {
            name: name.name.clone(),
            name_span: name.span,
            full_span: class.span,
            node,
            owner: owner.clone(),
            kind: DeclKind::Class(class),
        });
        let display = type_parameter_display(&name.name, &class.type_params);
        for param in &class.type_params {
            self.record_type_parameter(param, &display);
        }
        if let Some(extends) = &class.extends {
            for arg in &extends.type_args {
                self.ty(arg);
            }
            for arg in &extends.effect_args {
                self.ty(arg);
            }
        }
        for implements in &class.implements {
            self.ty(implements);
        }
        let class_owner = OwnerInfo::class(name.name.clone());
        for member in &class.members {
            self.class_member(member, class, &class_owner);
        }
    }

    pub(super) fn class_member(
        &mut self,
        member: &'a ClassMember,
        class: &'a ClassDeclaration,
        owner: &OwnerInfo,
    ) {
        match member {
            ClassMember::Field {
                name,
                ty,
                default,
                span,
                ..
            } => {
                self.push_member(
                    name,
                    *span,
                    owner,
                    DeclKind::ClassMember {
                        owner: class,
                        member,
                    },
                );
                if let Some(ty) = ty {
                    self.ty(ty);
                }
                if let Some(default) = default {
                    self.expr(default);
                }
            }
            ClassMember::Method {
                name,
                is_optional: _,
                type_params,
                params,
                return_type,
                with_effects,
                body,
                span,
                ..
            } => {
                self.record_type_parameter_scope(*span, type_params);
                self.push_member(
                    name,
                    *span,
                    owner,
                    DeclKind::ClassMember {
                        owner: class,
                        member,
                    },
                );
                let display = format!("{}.{}", owner.name, name.name);
                for param in type_params {
                    self.record_type_parameter(param, &display);
                }
                for param in params {
                    self.parameter(param);
                }
                if let Some(return_type) = return_type {
                    self.ty(return_type);
                }
                for ty in with_effects {
                    self.ty(ty);
                }
                if let Some(body) = body {
                    self.block(body);
                }
            }
            ClassMember::Getter {
                name,
                return_type,
                body,
                span,
                ..
            } => {
                self.push_member(
                    name,
                    *span,
                    owner,
                    DeclKind::ClassMember {
                        owner: class,
                        member,
                    },
                );
                if let Some(return_type) = return_type {
                    self.ty(return_type);
                }
                if let Some(body) = body {
                    self.block(body);
                }
            }
            ClassMember::Setter {
                name,
                param,
                body,
                span,
                ..
            } => {
                self.push_member(
                    name,
                    *span,
                    owner,
                    DeclKind::ClassMember {
                        owner: class,
                        member,
                    },
                );
                self.parameter(param);
                if let Some(body) = body {
                    self.block(body);
                }
            }
            ClassMember::Constructor {
                type_params,
                params,
                body,
                span,
                ..
            } => {
                self.record_type_parameter_scope(*span, type_params);
                for param in params {
                    self.parameter(param);
                }
                if let Some(body) = body {
                    self.block(body);
                }
            }
            ClassMember::StaticBlock { body, .. } => self.block(body),
        }
    }

    pub(super) fn interface(
        &mut self,
        interface: &'a InterfaceDeclaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(interface.span, &interface.type_params);
        self.decls.push(DeclEntry {
            name: interface.name.name.clone(),
            name_span: interface.name.span,
            full_span: interface.span,
            node,
            owner: owner.clone(),
            kind: DeclKind::Interface(interface),
        });
        let display = type_parameter_display(&interface.name.name, &interface.type_params);
        for param in &interface.type_params {
            self.record_type_parameter(param, &display);
        }
        for extends in &interface.extends {
            self.ty(extends);
        }
        let interface_owner = OwnerInfo::interface(interface.name.name.clone());
        for member in &interface.members {
            self.interface_member(member, interface, &interface_owner);
        }
    }

    pub(super) fn effect(
        &mut self,
        effect: &'a EffectDeclaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(effect.span, &effect.type_params);
        self.decls.push(DeclEntry {
            name: effect.name.name.clone(),
            name_span: effect.name.span,
            full_span: effect.span,
            node,
            owner: owner.clone(),
            kind: DeclKind::Effect(effect),
        });
        let display = type_parameter_display(&effect.name.name, &effect.type_params);
        for param in &effect.type_params {
            self.record_type_parameter(param, &display);
        }
        for extends in &effect.extends {
            for arg in &extends.type_args {
                self.ty(arg);
            }
            for arg in &extends.effect_args {
                self.ty(arg);
            }
        }
        let effect_owner = OwnerInfo::interface(effect.name.name.clone());
        for operation in &effect.operations {
            self.effect_operation(operation, effect, &effect_owner);
        }
    }

    pub(super) fn effect_operation(
        &mut self,
        operation: &'a EffectOperation,
        effect: &'a EffectDeclaration,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(operation.span, &operation.type_params);
        self.push_member(
            &operation.name,
            operation.span,
            owner,
            DeclKind::EffectOperation {
                owner: effect,
                operation,
            },
        );
        let display = format!("{}.{}", owner.name, operation.name.name);
        for param in &operation.type_params {
            self.record_type_parameter(param, &display);
        }
        for param in &operation.params {
            self.parameter(param);
        }
        self.ty(&operation.return_type);
    }

    pub(super) fn interface_member(
        &mut self,
        member: &'a InterfaceMember,
        interface: &'a InterfaceDeclaration,
        owner: &OwnerInfo,
    ) {
        match member {
            InterfaceMember::Field { name, ty, span, .. } => {
                self.push_member(
                    name,
                    *span,
                    owner,
                    DeclKind::InterfaceMember {
                        owner: interface,
                        member,
                    },
                );
                self.ty(ty);
            }
            InterfaceMember::Method {
                name,
                type_params,
                params,
                return_type,
                with_effects,
                body,
                span,
                ..
            } => {
                self.record_type_parameter_scope(*span, type_params);
                self.push_member(
                    name,
                    *span,
                    owner,
                    DeclKind::InterfaceMember {
                        owner: interface,
                        member,
                    },
                );
                let display = format!("{}.{}", owner.name, name.name);
                for param in type_params {
                    self.record_type_parameter(param, &display);
                }
                for param in params {
                    self.parameter(param);
                }
                if let Some(return_type) = return_type {
                    self.ty(return_type);
                }
                for ty in with_effects {
                    self.ty(ty);
                }
                if let Some(body) = body {
                    self.block(body);
                }
            }
            InterfaceMember::Getter {
                name,
                return_type,
                body,
                span,
                ..
            } => {
                self.push_member(
                    name,
                    *span,
                    owner,
                    DeclKind::InterfaceMember {
                        owner: interface,
                        member,
                    },
                );
                if let Some(return_type) = return_type {
                    self.ty(return_type);
                }
                if let Some(body) = body {
                    self.block(body);
                }
            }
            InterfaceMember::Setter {
                name,
                param,
                body,
                span,
                ..
            } => {
                self.push_member(
                    name,
                    *span,
                    owner,
                    DeclKind::InterfaceMember {
                        owner: interface,
                        member,
                    },
                );
                self.parameter(param);
                if let Some(body) = body {
                    self.block(body);
                }
            }
            InterfaceMember::CallSignature {
                type_params,
                params,
                return_type,
                with_effects,
                span,
                ..
            } => {
                self.record_type_parameter_scope(*span, type_params);
                for param in type_params {
                    self.record_type_parameter(param, &owner.name);
                }
                for param in params {
                    self.parameter(param);
                }
                if let Some(return_type) = return_type {
                    self.ty(return_type);
                }
                for ty in with_effects {
                    self.ty(ty);
                }
            }
            InterfaceMember::ConstructSignature {
                type_params,
                params,
                return_type,
                span,
                ..
            } => {
                self.record_type_parameter_scope(*span, type_params);
                for param in type_params {
                    self.record_type_parameter(param, &owner.name);
                }
                for param in params {
                    self.parameter(param);
                }
                if let Some(return_type) = return_type {
                    self.ty(return_type);
                }
            }
        }
    }

    pub(super) fn push_member(
        &mut self,
        name: &'a Ident,
        span: Span,
        owner: &OwnerInfo,
        kind: DeclKind<'a>,
    ) {
        self.decls.push(DeclEntry {
            name: name.name.clone(),
            name_span: name.span,
            full_span: span,
            node: None,
            owner: owner.clone(),
            kind,
        });
    }

    pub(super) fn enumeration(
        &mut self,
        enumeration: &'a EnumDeclaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(enumeration.span, &enumeration.type_params);
        self.decls.push(DeclEntry {
            name: enumeration.name.name.clone(),
            name_span: enumeration.name.span,
            full_span: enumeration.span,
            node,
            owner: owner.clone(),
            kind: DeclKind::Enum(enumeration),
        });
        let display = type_parameter_display(&enumeration.name.name, &enumeration.type_params);
        for param in &enumeration.type_params {
            self.record_type_parameter(param, &display);
        }
        let enum_owner = OwnerInfo::enumeration(enumeration.name.name.clone());
        match &enumeration.body {
            EnumBody::Constant(members) => {
                for member in members {
                    self.decls.push(DeclEntry {
                        name: member.name.name.clone(),
                        name_span: member.name.span,
                        full_span: member.span,
                        node: None,
                        owner: enum_owner.clone(),
                        kind: DeclKind::EnumMember {
                            owner: enumeration,
                            member: EnumMemberRef::Constant(member),
                        },
                    });
                }
            }
            EnumBody::Tagged(members) => {
                for member in members {
                    self.decls.push(DeclEntry {
                        name: member.name.name.clone(),
                        name_span: member.name.span,
                        full_span: member.span,
                        node: None,
                        owner: enum_owner.clone(),
                        kind: DeclKind::EnumMember {
                            owner: enumeration,
                            member: EnumMemberRef::Tagged(member),
                        },
                    });
                    for param in &member.params {
                        self.parameter(param);
                    }
                }
            }
        }
    }
}
