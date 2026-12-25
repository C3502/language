//! Expression traversal for the generic AST walker.
//!
//! Walks expression trees, arrow functions, and generator expressions after
//! invoking the [`super::AstVisitor`] expression hook. Child blocks and
//! signatures recurse through the shared walker helpers.

use tsp_syntax::ast::{
    ArrowBody, ArrowFnExpr, ArrowFnParams, Expr, ExprKind, GeneratorFnExpr, MatchArmBody,
};

use super::types::{walk_pattern, walk_type};
use super::{walk_block, walk_params, walk_type_param, AstVisitor};

pub(crate) fn walk_expr<V: AstVisitor>(visitor: &mut V, expr: &Expr) {
    visitor.expr(expr);
    match &expr.kind {
        ExprKind::Literal(_) | ExprKind::Ident(_) | ExprKind::This | ExprKind::Super => {}
        ExprKind::Paren(inner) => walk_expr(visitor, inner),
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                walk_expr(visitor, &element.expr);
            }
        }
        ExprKind::Template(template) => {
            if let Some(tag) = &template.tag {
                walk_expr(visitor, tag);
            }
            for argument in &template.type_args {
                walk_type(visitor, argument);
            }
            for part in &template.parts {
                if let tsp_syntax::ast::TemplatePart::Interpolation(interpolation) = part {
                    walk_expr(visitor, &interpolation.expr);
                }
            }
        }
        ExprKind::Unary { operand, .. } | ExprKind::Update { operand, .. } => {
            walk_expr(visitor, operand)
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            walk_expr(visitor, left);
            walk_expr(visitor, right);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            walk_expr(visitor, condition);
            walk_expr(visitor, then_branch);
            walk_expr(visitor, else_branch);
        }
        ExprKind::InstanceOf { expr: inner, ty } | ExprKind::As { expr: inner, ty } => {
            walk_expr(visitor, inner);
            walk_type(visitor, ty);
        }
        ExprKind::Await(inner) => walk_expr(visitor, inner),
        ExprKind::Yield { value, .. } => match value {
            Some(tsp_syntax::ast::YieldValue::Expr(inner)) => walk_expr(visitor, inner),
            Some(tsp_syntax::ast::YieldValue::Type(ty)) => walk_type(visitor, ty),
            None => {}
        },
        ExprKind::Member { object, .. } => walk_expr(visitor, object),
        ExprKind::Index { object, index, .. } => {
            walk_expr(visitor, object);
            walk_expr(visitor, index);
        }
        ExprKind::Call {
            callee,
            type_args,
            args,
            trailing_closure,
            ..
        } => {
            walk_expr(visitor, callee);
            for type_arg in type_args {
                walk_type(visitor, type_arg);
            }
            for argument in args {
                walk_expr(visitor, &argument.expr);
            }
            if let Some(closure) = trailing_closure {
                walk_block(visitor, closure);
            }
        }
        ExprKind::ArrowFunction(arrow) => walk_arrow(visitor, arrow),
        ExprKind::GeneratorFunction(generator) => walk_generator(visitor, generator),
        ExprKind::Match(match_expr) => {
            walk_expr(visitor, &match_expr.scrutinee);
            for arm in &match_expr.arms {
                walk_pattern(visitor, &arm.pattern);
                if let Some(guard) = &arm.guard {
                    walk_expr(visitor, guard);
                }
                match &arm.body {
                    MatchArmBody::Block(block) => walk_block(visitor, block),
                    MatchArmBody::Expr(body) => walk_expr(visitor, body),
                }
            }
        }
        ExprKind::Import(source) => visitor.module_request(source, expr.span),
        ExprKind::Quote(quote) => {
            for part in &quote.parts {
                if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                    walk_expr(visitor, &interpolation.expr);
                }
            }
        }
    }
}

pub(crate) fn walk_arrow<V: AstVisitor>(visitor: &mut V, arrow: &ArrowFnExpr) {
    if let ArrowFnParams::List {
        type_params,
        params,
    } = &arrow.params
    {
        for param in type_params {
            walk_type_param(visitor, param);
        }
        walk_params(visitor, params);
    }
    if let Some(ty) = &arrow.return_type {
        walk_type(visitor, ty);
    }
    match &arrow.body {
        ArrowBody::Block(block) => walk_block(visitor, block),
        ArrowBody::Expr(expr) => walk_expr(visitor, expr),
    }
}

pub(crate) fn walk_generator<V: AstVisitor>(visitor: &mut V, generator: &GeneratorFnExpr) {
    for param in &generator.type_params {
        walk_type_param(visitor, param);
    }
    walk_params(visitor, &generator.params);
    if let Some(ty) = &generator.return_type {
        walk_type(visitor, ty);
    }
    walk_block(visitor, &generator.body);
}
