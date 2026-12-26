//! Declaration traversal for the generic AST walker.
//!
//! Visits classes, interfaces, enums, functions, namespaces, macros, and
//! declarative blocks, recursing into signatures, bodies, and nested
//! declarations through the shared [`super::AstVisitor`] hooks.

use tsp_syntax::ast::{
    ClassDeclaration, ClassMember, Declaration, EnumBody, FunctionDeclaration,
    InterfaceDeclaration, InterfaceMember, NamespaceItem,
};

use super::expr::walk_expr;
use super::types::{walk_type, walk_type_block, walk_type_reference};
use super::{
    walk_annotations, walk_block, walk_export_declaration, walk_params, walk_statement,
    walk_type_param, AstVisitor,
};

pub(crate) fn walk_declaration<V: AstVisitor>(visitor: &mut V, declaration: &Declaration) {
    match declaration {
        Declaration::Class(class) => walk_class(visitor, class),
        Declaration::Interface(interface) => walk_interface(visitor, interface),
        Declaration::Enum(enumeration) => {
            walk_annotations(visitor, &enumeration.annotations);
            for param in &enumeration.type_params {
                walk_type_param(visitor, param);
            }
            if let EnumBody::Tagged(variants) = &enumeration.body {
                for variant in variants {
                    walk_params(visitor, &variant.params);
                }
            }
        }
        Declaration::TypeBlock(block) => {
            walk_annotations(visitor, &block.annotations);
            for param in &block.type_params {
                walk_type_param(visitor, param);
            }
            if let Some(ty) = &block.ty {
                walk_type(visitor, ty);
            }
            walk_type_block(visitor, &block.block);
        }
        Declaration::Function(function) => walk_function(visitor, function),
        Declaration::Namespace(namespace) => {
            walk_annotations(visitor, &namespace.annotations);
            for item in &namespace.items {
                match item {
                    NamespaceItem::Statement(statement) => walk_statement(visitor, statement),
                    NamespaceItem::Import(import) => {
                        visitor.module_request(&import.source, import.span);
                        walk_annotations(visitor, &import.annotations);
                    }
                    NamespaceItem::Export(export) => walk_export_declaration(visitor, export),
                }
            }
        }
        Declaration::Annotation(annotation) => {
            walk_annotations(visitor, &annotation.annotations);
            if let Some(params) = &annotation.constructor_params {
                walk_params(visitor, params);
            }
        }
        Declaration::Macro(macro_decl) => {
            walk_annotations(visitor, &macro_decl.annotations);
            for param in &macro_decl.type_params {
                walk_type_param(visitor, param);
            }
            walk_params(visitor, &macro_decl.params);
            if let Some(ty) = &macro_decl.return_type {
                walk_type(visitor, ty);
            }
            if let Some(body) = &macro_decl.body {
                walk_block(visitor, body);
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                walk_statement(visitor, statement);
            }
        }
    }
}

pub(super) fn walk_class<V: AstVisitor>(visitor: &mut V, class: &ClassDeclaration) {
    walk_annotations(visitor, &class.annotations);
    for param in &class.type_params {
        walk_type_param(visitor, param);
    }
    if let Some(extends) = &class.extends {
        walk_type_reference(visitor, extends);
    }
    for implements in &class.implements {
        walk_type(visitor, implements);
    }
    for member in &class.members {
        match member {
            ClassMember::Field {
                annotations,
                ty,
                default,
                ..
            } => {
                walk_annotations(visitor, annotations);
                if let Some(ty) = ty {
                    walk_type(visitor, ty);
                }
                if let Some(default) = default {
                    walk_expr(visitor, default);
                }
            }
            ClassMember::Method {
                annotations,
                type_params,
                params,
                return_type,
                body,
                ..
            } => {
                walk_annotations(visitor, annotations);
                for param in type_params {
                    walk_type_param(visitor, param);
                }
                walk_params(visitor, params);
                if let Some(ty) = return_type {
                    walk_type(visitor, ty);
                }
                if let Some(body) = body {
                    walk_block(visitor, body);
                }
            }
            ClassMember::Getter {
                annotations,
                return_type,
                body,
                ..
            } => {
                walk_annotations(visitor, annotations);
                if let Some(ty) = return_type {
                    walk_type(visitor, ty);
                }
                if let Some(body) = body {
                    walk_block(visitor, body);
                }
            }
            ClassMember::Setter {
                annotations,
                param,
                body,
                ..
            } => {
                walk_annotations(visitor, annotations);
                walk_params(visitor, std::slice::from_ref(param.as_ref()));
                if let Some(body) = body {
                    walk_block(visitor, body);
                }
            }
            ClassMember::Constructor {
                annotations,
                type_params,
                params,
                body,
                ..
            } => {
                walk_annotations(visitor, annotations);
                for param in type_params {
                    walk_type_param(visitor, param);
                }
                walk_params(visitor, params);
                if let Some(body) = body {
                    walk_block(visitor, body);
                }
            }
            ClassMember::StaticBlock { body, .. } => walk_block(visitor, body),
        }
    }
}

pub(super) fn walk_interface<V: AstVisitor>(visitor: &mut V, interface: &InterfaceDeclaration) {
    walk_annotations(visitor, &interface.annotations);
    for param in &interface.type_params {
        walk_type_param(visitor, param);
    }
    for extends in &interface.extends {
        walk_type(visitor, extends);
    }
    for member in &interface.members {
        match member {
            InterfaceMember::Field {
                annotations, ty, ..
            } => {
                walk_annotations(visitor, annotations);
                walk_type(visitor, ty);
            }
            InterfaceMember::Method {
                annotations,
                type_params,
                params,
                return_type,
                body,
                ..
            } => {
                walk_annotations(visitor, annotations);
                for param in type_params {
                    walk_type_param(visitor, param);
                }
                walk_params(visitor, params);
                if let Some(ty) = return_type {
                    walk_type(visitor, ty);
                }
                if let Some(body) = body {
                    walk_block(visitor, body);
                }
            }
            InterfaceMember::Getter {
                annotations,
                return_type,
                body,
                ..
            } => {
                walk_annotations(visitor, annotations);
                if let Some(ty) = return_type {
                    walk_type(visitor, ty);
                }
                if let Some(body) = body {
                    walk_block(visitor, body);
                }
            }
            InterfaceMember::Setter {
                annotations,
                param,
                body,
                ..
            } => {
                walk_annotations(visitor, annotations);
                walk_params(visitor, std::slice::from_ref(param.as_ref()));
                if let Some(body) = body {
                    walk_block(visitor, body);
                }
            }
            InterfaceMember::CallSignature {
                annotations,
                type_params,
                params,
                return_type,
                ..
            }
            | InterfaceMember::ConstructSignature {
                annotations,
                type_params,
                params,
                return_type,
                ..
            } => {
                walk_annotations(visitor, annotations);
                for param in type_params {
                    walk_type_param(visitor, param);
                }
                walk_params(visitor, params);
                if let Some(ty) = return_type {
                    walk_type(visitor, ty);
                }
            }
        }
    }
}

pub(super) fn walk_function<V: AstVisitor>(visitor: &mut V, function: &FunctionDeclaration) {
    walk_annotations(visitor, &function.annotations);
    for param in &function.type_params {
        walk_type_param(visitor, param);
    }
    walk_params(visitor, &function.params);
    if let Some(ty) = &function.return_type {
        walk_type(visitor, ty);
    }
    if let Some(body) = &function.body {
        walk_block(visitor, body);
    }
}
