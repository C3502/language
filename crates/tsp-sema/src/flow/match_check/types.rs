//! Declaration, type, and pattern traversal for match checking.
//!
//! Inputs are module declarations and type annotations. Bodies and defaults
//! are handed back to [`super::walk`] so nested match expressions are checked
//! exactly once, in source order.

use tsp_diagnostics::DiagnosticBag;
use tsp_syntax::ast::{
    ClassMember, Declaration, EnumBody, EnumDeclaration, InterfaceMember, NamespaceItem, Parameter,
    Pattern, PatternKind, TypeNode,
};

use super::super::FlowContext;
use super::walk::{visit_block, visit_expr, visit_statement};

pub(super) fn visit_declaration(
    context: &FlowContext<'_>,
    declaration: &Declaration,
    diagnostics: &mut DiagnosticBag,
) {
    match declaration {
        Declaration::Class(class) => {
            for param in &class.type_params {
                visit_type_param(context, param, diagnostics);
            }
            for member in &class.members {
                match member {
                    ClassMember::Field { ty, default, .. } => {
                        if let Some(ty) = ty {
                            visit_type(context, ty, diagnostics);
                        }
                        if let Some(default) = default {
                            visit_expr(context, default, diagnostics);
                        }
                    }
                    ClassMember::Method {
                        type_params,
                        params,
                        return_type,
                        body,
                        ..
                    } => {
                        for param in type_params {
                            visit_type_param(context, param, diagnostics);
                        }
                        visit_params(context, params, diagnostics);
                        if let Some(ty) = return_type {
                            visit_type(context, ty, diagnostics);
                        }
                        if let Some(body) = body {
                            visit_block(context, body, diagnostics);
                        }
                    }
                    ClassMember::Getter {
                        return_type, body, ..
                    } => {
                        if let Some(ty) = return_type {
                            visit_type(context, ty, diagnostics);
                        }
                        if let Some(body) = body {
                            visit_block(context, body, diagnostics);
                        }
                    }
                    ClassMember::Setter { param, body, .. } => {
                        visit_params(context, std::slice::from_ref(param.as_ref()), diagnostics);
                        if let Some(body) = body {
                            visit_block(context, body, diagnostics);
                        }
                    }
                    ClassMember::Constructor { params, body, .. } => {
                        visit_params(context, params, diagnostics);
                        if let Some(body) = body {
                            visit_block(context, body, diagnostics);
                        }
                    }
                    ClassMember::StaticBlock { body, .. } => {
                        visit_block(context, body, diagnostics)
                    }
                }
            }
        }
        Declaration::Interface(interface) => {
            for param in &interface.type_params {
                visit_type_param(context, param, diagnostics);
            }
            for extends in &interface.extends {
                visit_type(context, extends, diagnostics);
            }
            for member in &interface.members {
                match member {
                    InterfaceMember::Field { ty, .. } => visit_type(context, ty, diagnostics),
                    InterfaceMember::Method {
                        type_params,
                        params,
                        return_type,
                        body,
                        ..
                    } => {
                        for param in type_params {
                            visit_type_param(context, param, diagnostics);
                        }
                        visit_params(context, params, diagnostics);
                        if let Some(ty) = return_type {
                            visit_type(context, ty, diagnostics);
                        }
                        if let Some(body) = body {
                            visit_block(context, body, diagnostics);
                        }
                    }
                    InterfaceMember::Getter {
                        return_type, body, ..
                    } => {
                        if let Some(ty) = return_type {
                            visit_type(context, ty, diagnostics);
                        }
                        if let Some(body) = body {
                            visit_block(context, body, diagnostics);
                        }
                    }
                    InterfaceMember::Setter { param, body, .. } => {
                        visit_params(context, std::slice::from_ref(param.as_ref()), diagnostics);
                        if let Some(body) = body {
                            visit_block(context, body, diagnostics);
                        }
                    }
                    InterfaceMember::CallSignature {
                        type_params,
                        params,
                        return_type,
                        ..
                    }
                    | InterfaceMember::ConstructSignature {
                        type_params,
                        params,
                        return_type,
                        ..
                    } => {
                        for param in type_params {
                            visit_type_param(context, param, diagnostics);
                        }
                        visit_params(context, params, diagnostics);
                        if let Some(ty) = return_type {
                            visit_type(context, ty, diagnostics);
                        }
                    }
                }
            }
        }
        Declaration::Effect(effect) => {
            for param in &effect.type_params {
                visit_type_param(context, param, diagnostics);
            }
            for extends in &effect.extends {
                for arg in &extends.type_args {
                    visit_type(context, arg, diagnostics);
                }
            }
            for operation in &effect.operations {
                for param in &operation.type_params {
                    visit_type_param(context, param, diagnostics);
                }
                visit_params(context, &operation.params, diagnostics);
                visit_type(context, &operation.return_type, diagnostics);
            }
        }
        Declaration::Enum(enumeration) => visit_enum(context, enumeration, diagnostics),
        Declaration::TypeBlock(block) => {
            for param in &block.type_params {
                visit_type_param(context, param, diagnostics);
            }
            if let Some(ty) = &block.ty {
                visit_type(context, ty, diagnostics);
            }
            visit_type_block(context, &block.block, diagnostics);
        }
        Declaration::Function(function) => {
            for param in &function.type_params {
                visit_type_param(context, param, diagnostics);
            }
            visit_params(context, &function.params, diagnostics);
            if let Some(ty) = &function.return_type {
                visit_type(context, ty, diagnostics);
            }
            if let Some(body) = &function.body {
                visit_block(context, body, diagnostics);
            }
        }
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                if let NamespaceItem::Statement(statement) = item {
                    visit_statement(context, statement, diagnostics);
                }
            }
        }
        Declaration::Annotation(annotation) => {
            if let Some(params) = &annotation.constructor_params {
                visit_params(context, params, diagnostics);
            }
        }
        Declaration::Macro(macro_decl) => {
            for param in &macro_decl.type_params {
                visit_type_param(context, param, diagnostics);
            }
            visit_params(context, &macro_decl.params, diagnostics);
            if let Some(ty) = &macro_decl.return_type {
                visit_type(context, ty, diagnostics);
            }
            if let Some(body) = &macro_decl.body {
                visit_block(context, body, diagnostics);
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                visit_statement(context, statement, diagnostics);
            }
        }
    }
}

fn visit_enum(
    context: &FlowContext<'_>,
    enumeration: &EnumDeclaration,
    diagnostics: &mut DiagnosticBag,
) {
    for param in &enumeration.type_params {
        visit_type_param(context, param, diagnostics);
    }
    if let EnumBody::Tagged(variants) = &enumeration.body {
        for variant in variants {
            visit_params(context, &variant.params, diagnostics);
        }
    }
}

pub(super) fn visit_type_param(
    context: &FlowContext<'_>,
    param: &tsp_syntax::ast::TypeParameter,
    diagnostics: &mut DiagnosticBag,
) {
    if let Some(constraint) = &param.constraint {
        visit_type(context, constraint, diagnostics);
    }
    if let Some(default) = &param.default {
        visit_type(context, default, diagnostics);
    }
}

pub(super) fn visit_params(
    context: &FlowContext<'_>,
    params: &[Parameter],
    diagnostics: &mut DiagnosticBag,
) {
    for param in params {
        if let Some(ty) = &param.ty {
            visit_type(context, ty, diagnostics);
        }
        if let Some(default) = &param.default {
            visit_expr(context, default, diagnostics);
        }
    }
}

pub(super) fn visit_type(
    context: &FlowContext<'_>,
    ty: &TypeNode,
    diagnostics: &mut DiagnosticBag,
) {
    use tsp_syntax::ast::TypeKind;
    match &ty.kind {
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => {
            visit_type(context, check, diagnostics);
            visit_type(context, extends, diagnostics);
            visit_type(context, true_type, diagnostics);
            visit_type(context, false_type, diagnostics);
        }
        TypeKind::Union(items) | TypeKind::Intersection(items) => {
            for item in items {
                visit_type(context, item, diagnostics);
            }
        }
        TypeKind::Tuple(elements) => {
            for element in elements {
                visit_type(context, &element.ty, diagnostics);
            }
        }
        TypeKind::Readonly(inner) | TypeKind::Array(inner) | TypeKind::Paren(inner) => {
            visit_type(context, inner, diagnostics)
        }
        TypeKind::IndexedAccess { object, index } => {
            visit_type(context, object, diagnostics);
            visit_type(context, index, diagnostics);
        }
        TypeKind::Reference(reference) => {
            for argument in &reference.type_args {
                visit_type(context, argument, diagnostics);
            }
        }
        TypeKind::Literal(_) | TypeKind::Keyword(_) => {}
        TypeKind::TypeQuery(_) => {}
        TypeKind::Infer { constraint, .. } => {
            if let Some(constraint) = constraint {
                visit_type(context, constraint, diagnostics);
            }
        }
        TypeKind::Match(type_match) => visit_type_match(context, type_match, diagnostics),
        TypeKind::Function(function) => {
            for param in &function.type_params {
                visit_type_param(context, param, diagnostics);
            }
            visit_params(context, &function.params, diagnostics);
            visit_type(context, &function.return_type, diagnostics);
        }
    }
}

fn visit_type_match(
    context: &FlowContext<'_>,
    type_match: &tsp_syntax::ast::TypeMatch,
    diagnostics: &mut DiagnosticBag,
) {
    use tsp_syntax::ast::{TypeMatchArmBody, TypeMatchPattern};
    visit_type(context, &type_match.scrutinee, diagnostics);
    for arm in &type_match.arms {
        if let TypeMatchPattern::Type(pattern) = &arm.pattern {
            visit_type(context, pattern, diagnostics);
        }
        match &arm.body {
            TypeMatchArmBody::Type(body) => visit_type(context, body, diagnostics),
            TypeMatchArmBody::Block(block) => {
                visit_type_match_block(context, block, diagnostics);
            }
        }
    }
}

fn visit_type_match_block(
    context: &FlowContext<'_>,
    block: &tsp_syntax::ast::TypeMatchBlock,
    diagnostics: &mut DiagnosticBag,
) {
    use tsp_syntax::ast::TypeMatchBlockItem;
    for item in &block.items {
        match item {
            TypeMatchBlockItem::TypeAlias(alias) => {
                visit_type(context, &alias.ty, diagnostics);
            }
            TypeMatchBlockItem::Return(return_stmt) => {
                if let Some(tsp_syntax::ast::ReturnValue::Type(ty)) = &return_stmt.value {
                    visit_type(context, ty, diagnostics);
                }
            }
            TypeMatchBlockItem::Match(nested) => visit_type_match(context, nested, diagnostics),
            TypeMatchBlockItem::Yield { ty, .. } => visit_type(context, ty, diagnostics),
        }
    }
    if let Some(tail) = &block.tail {
        visit_type(context, tail, diagnostics);
    }
}

fn visit_type_block(
    context: &FlowContext<'_>,
    block: &tsp_syntax::ast::TypeBlock,
    diagnostics: &mut DiagnosticBag,
) {
    use tsp_syntax::ast::TypeBlockItem;
    for item in &block.items {
        match item {
            TypeBlockItem::TypeAlias(alias) => {
                visit_type(context, &alias.ty, diagnostics);
            }
            TypeBlockItem::Return(return_stmt) => {
                if let Some(tsp_syntax::ast::ReturnValue::Type(ty)) = &return_stmt.value {
                    visit_type(context, ty, diagnostics);
                }
            }
            TypeBlockItem::Match(type_match) => visit_type_match(context, type_match, diagnostics),
        }
    }
}

pub(super) fn visit_pattern(
    context: &FlowContext<'_>,
    pattern: &Pattern,
    diagnostics: &mut DiagnosticBag,
) {
    match &pattern.kind {
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                visit_pattern(context, alternative, diagnostics);
            }
        }
        PatternKind::Type { ty, .. } => visit_type(context, ty, diagnostics),
        PatternKind::Array { elements, rest } => {
            for element in elements.iter().flatten() {
                visit_pattern(context, element, diagnostics);
            }
            if let Some(rest) = rest {
                visit_pattern(context, rest, diagnostics);
            }
        }
        PatternKind::Enum { args, .. } => {
            if let Some(args) = args {
                for arg in args {
                    visit_pattern(context, arg, diagnostics);
                }
            }
        }
        PatternKind::Ident { .. }
        | PatternKind::Wildcard
        | PatternKind::Literal(_)
        | PatternKind::FloatConstant(_) => {}
    }
}
