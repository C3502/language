//! Type-node and pattern traversal for the generic AST walker.
//!
//! Visits reference types, type blocks, conditional type matches, type
//! queries, and binding patterns, invoking [`super::AstVisitor`] hooks before
//! descending into nested nodes.

use tsp_syntax::ast::{
    Pattern, PatternKind, TypeBlock, TypeBlockItem, TypeKind, TypeMatch, TypeMatchArmBody,
    TypeMatchBlock, TypeMatchBlockItem, TypeMatchPattern, TypeNode, TypeQuery, TypeReference,
};

use super::{walk_type_alias, AstVisitor};

pub(crate) fn walk_type_reference<V: AstVisitor>(visitor: &mut V, reference: &TypeReference) {
    for argument in &reference.type_args {
        walk_type(visitor, argument);
    }
}

pub(crate) fn walk_type_block<V: AstVisitor>(visitor: &mut V, block: &TypeBlock) {
    for item in &block.items {
        match item {
            TypeBlockItem::TypeAlias(alias) => walk_type_alias(visitor, alias),
            TypeBlockItem::Return(return_stmt) => {
                if let Some(tsp_syntax::ast::ReturnValue::Type(ty)) = &return_stmt.value {
                    walk_type(visitor, ty);
                }
            }
            TypeBlockItem::Match(type_match) => walk_type_match(visitor, type_match),
        }
    }
}

pub(crate) fn walk_type_match<V: AstVisitor>(visitor: &mut V, type_match: &TypeMatch) {
    walk_type(visitor, &type_match.scrutinee);
    for arm in &type_match.arms {
        if let TypeMatchPattern::Type(pattern) = &arm.pattern {
            walk_type(visitor, pattern);
        }
        match &arm.body {
            TypeMatchArmBody::Type(ty) => walk_type(visitor, ty),
            TypeMatchArmBody::Block(block) => walk_type_match_block(visitor, block),
        }
    }
}

pub(crate) fn walk_type_match_block<V: AstVisitor>(visitor: &mut V, block: &TypeMatchBlock) {
    for item in &block.items {
        match item {
            TypeMatchBlockItem::TypeAlias(alias) => walk_type_alias(visitor, alias),
            TypeMatchBlockItem::Return(return_stmt) => {
                if let Some(tsp_syntax::ast::ReturnValue::Type(ty)) = &return_stmt.value {
                    walk_type(visitor, ty);
                }
            }
            TypeMatchBlockItem::Match(type_match) => walk_type_match(visitor, type_match),
            TypeMatchBlockItem::Yield { ty, .. } => walk_type(visitor, ty),
        }
    }
    if let Some(tail) = &block.tail {
        walk_type(visitor, tail);
    }
}

pub(crate) fn walk_type<V: AstVisitor>(visitor: &mut V, ty: &TypeNode) {
    visitor.ty(ty);
    match &ty.kind {
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => {
            walk_type(visitor, check);
            walk_type(visitor, extends);
            walk_type(visitor, true_type);
            walk_type(visitor, false_type);
        }
        TypeKind::Union(items) | TypeKind::Intersection(items) => {
            for item in items {
                walk_type(visitor, item);
            }
        }
        TypeKind::Readonly(inner) | TypeKind::Array(inner) | TypeKind::Paren(inner) => {
            walk_type(visitor, inner)
        }
        TypeKind::IndexedAccess { object, index } => {
            walk_type(visitor, object);
            walk_type(visitor, index);
        }
        TypeKind::Reference(reference) => walk_type_reference(visitor, reference),
        TypeKind::Tuple(elements) => {
            for element in elements {
                walk_type(visitor, &element.ty);
            }
        }
        TypeKind::Literal(_) | TypeKind::Keyword(_) => {}
        TypeKind::TypeQuery(TypeQuery::Import(source)) => {
            visitor.module_request(source, ty.span);
        }
        TypeKind::TypeQuery(TypeQuery::QualifiedName(_)) => {}
        TypeKind::Infer { constraint, .. } => {
            if let Some(constraint) = constraint {
                walk_type(visitor, constraint);
            }
        }
        TypeKind::Match(type_match) => walk_type_match(visitor, type_match),
    }
}

pub(crate) fn walk_pattern<V: AstVisitor>(visitor: &mut V, pattern: &Pattern) {
    visitor.pattern(pattern);
    match &pattern.kind {
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                walk_pattern(visitor, alternative);
            }
        }
        PatternKind::Type { ty, .. } => walk_type(visitor, ty),
        PatternKind::Array { elements, rest } => {
            for element in elements.iter().flatten() {
                walk_pattern(visitor, element);
            }
            if let Some(rest) = rest {
                walk_pattern(visitor, rest);
            }
        }
        PatternKind::Enum { args, .. } => {
            if let Some(args) = args {
                for arg in args {
                    walk_pattern(visitor, arg);
                }
            }
        }
        PatternKind::Ident { .. }
        | PatternKind::Wildcard
        | PatternKind::Literal(_)
        | PatternKind::FloatConstant(_) => {}
    }
}
