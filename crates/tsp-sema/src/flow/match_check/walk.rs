//! Statement and expression traversal for match checking.
//!
//! Inputs are user-module statements and expressions; every nested match
//! expression is forwarded to [`super::coverage::check_match`]. Declaration
//! and type traversal lives in [`super::types`].

use tsp_diagnostics::DiagnosticBag;
use tsp_syntax::ast::{
    ArrowBody, ArrowFnExpr, ArrowFnParams, BlockStmt, Expr, ExprKind, ForTarget, GeneratorFnExpr,
    MatchArmBody, ModuleItem, Statement, StmtKind,
};

use super::super::FlowContext;
use super::coverage::check_match;
use super::types::{visit_declaration, visit_params, visit_pattern, visit_type, visit_type_param};

pub(super) fn visit_module_items(
    context: &FlowContext<'_>,
    items: &[ModuleItem],
    diagnostics: &mut DiagnosticBag,
) {
    for item in items {
        match item {
            ModuleItem::Import(_) | ModuleItem::Export(_) => {}
            ModuleItem::ExportDefault(default) => visit_expr(context, &default.expr, diagnostics),
            ModuleItem::Statement(statement) => visit_statement(context, statement, diagnostics),
        }
    }
}

pub(super) fn visit_block(
    context: &FlowContext<'_>,
    block: &BlockStmt,
    diagnostics: &mut DiagnosticBag,
) {
    for statement in &block.statements {
        visit_statement(context, statement, diagnostics);
    }
}

pub(super) fn visit_statement(
    context: &FlowContext<'_>,
    statement: &Statement,
    diagnostics: &mut DiagnosticBag,
) {
    match &statement.kind {
        StmtKind::Block(block) => visit_block(context, block, diagnostics),
        StmtKind::Throw(throw_stmt) => visit_expr(context, &throw_stmt.value, diagnostics),
        StmtKind::Variable(variable) => {
            if let Some(default) = &variable.default {
                visit_expr(context, default, diagnostics);
            }
        }
        StmtKind::TypeAlias(alias) => {
            for param in &alias.type_params {
                visit_type_param(context, param, diagnostics);
            }
            visit_type(context, &alias.ty, diagnostics);
        }
        StmtKind::If(if_stmt) => {
            visit_expr(context, &if_stmt.condition, diagnostics);
            visit_statement(context, &if_stmt.then_branch, diagnostics);
            if let Some(else_branch) = &if_stmt.else_branch {
                visit_statement(context, else_branch, diagnostics);
            }
        }
        StmtKind::While(while_stmt) => {
            visit_expr(context, &while_stmt.condition, diagnostics);
            visit_statement(context, &while_stmt.body, diagnostics);
        }
        StmtKind::DoWhile(do_while) => {
            visit_statement(context, &do_while.body, diagnostics);
            visit_expr(context, &do_while.condition, diagnostics);
        }
        StmtKind::For(for_stmt) => {
            if let Some(init) = &for_stmt.init {
                visit_for_target(context, init, diagnostics);
            }
            if let Some(condition) = &for_stmt.condition {
                visit_expr(context, condition, diagnostics);
            }
            if let Some(update) = &for_stmt.update {
                visit_expr(context, update, diagnostics);
            }
            visit_statement(context, &for_stmt.body, diagnostics);
        }
        StmtKind::ForIn(for_in) => {
            visit_for_target(context, &for_in.target, diagnostics);
            visit_expr(context, &for_in.iterable, diagnostics);
            visit_statement(context, &for_in.body, diagnostics);
        }
        StmtKind::ForOf(for_of) => {
            visit_for_target(context, &for_of.target, diagnostics);
            visit_expr(context, &for_of.iterable, diagnostics);
            visit_statement(context, &for_of.body, diagnostics);
        }
        StmtKind::Return(return_stmt) => match &return_stmt.value {
            Some(tsp_syntax::ast::ReturnValue::Expr(expr)) => {
                visit_expr(context, expr, diagnostics)
            }
            Some(tsp_syntax::ast::ReturnValue::Type(ty)) => visit_type(context, ty, diagnostics),
            None => {}
        },
        StmtKind::Break(_) | StmtKind::Continue(_) => {}
        StmtKind::Try(try_stmt) => {
            visit_block(context, &try_stmt.body, diagnostics);
            for catch in &try_stmt.catches {
                visit_catch_binding(context, catch, diagnostics);
                if let Some(guard) = &catch.guard {
                    visit_expr(context, guard, diagnostics);
                }
                visit_block(context, &catch.body, diagnostics);
            }
            if let Some(finally) = &try_stmt.finally {
                visit_block(context, finally, diagnostics);
            }
        }
        StmtKind::Expr { expr, .. } => visit_expr(context, expr, diagnostics),
        StmtKind::Decl(declaration) => visit_declaration(context, declaration, diagnostics),
    }
}

fn visit_for_target(
    context: &FlowContext<'_>,
    target: &ForTarget,
    diagnostics: &mut DiagnosticBag,
) {
    match target {
        ForTarget::Variable(variable) => {
            if let Some(ty) = &variable.ty {
                visit_type(context, ty, diagnostics);
            }
            if let Some(default) = &variable.default {
                visit_expr(context, default, diagnostics);
            }
        }
        ForTarget::Expr(expr) => visit_expr(context, expr, diagnostics),
    }
}

pub(super) fn visit_expr(context: &FlowContext<'_>, expr: &Expr, diagnostics: &mut DiagnosticBag) {
    match &expr.kind {
        ExprKind::Literal(_) | ExprKind::Ident(_) | ExprKind::This | ExprKind::Super => {}
        ExprKind::Paren(inner) => visit_expr(context, inner, diagnostics),
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                visit_expr(context, &element.expr, diagnostics);
            }
        }
        ExprKind::Template(template) => {
            if let Some(tag) = &template.tag {
                visit_expr(context, tag, diagnostics);
            }
            for argument in &template.type_args {
                visit_type(context, argument, diagnostics);
            }
            for part in &template.parts {
                if let tsp_syntax::ast::TemplatePart::Interpolation(interpolation) = part {
                    visit_expr(context, &interpolation.expr, diagnostics);
                }
            }
        }
        ExprKind::Unary { operand, .. } | ExprKind::Update { operand, .. } => {
            visit_expr(context, operand, diagnostics)
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            visit_expr(context, left, diagnostics);
            visit_expr(context, right, diagnostics);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            visit_expr(context, condition, diagnostics);
            visit_expr(context, then_branch, diagnostics);
            visit_expr(context, else_branch, diagnostics);
        }
        ExprKind::InstanceOf { expr: inner, ty } | ExprKind::As { expr: inner, ty } => {
            visit_expr(context, inner, diagnostics);
            visit_type(context, ty, diagnostics);
        }
        ExprKind::Await(inner) => visit_expr(context, inner, diagnostics),
        ExprKind::Yield { value, .. } => match value {
            Some(tsp_syntax::ast::YieldValue::Expr(inner)) => {
                visit_expr(context, inner, diagnostics)
            }
            Some(tsp_syntax::ast::YieldValue::Type(ty)) => visit_type(context, ty, diagnostics),
            None => {}
        },
        ExprKind::Member { object, .. } => visit_expr(context, object, diagnostics),
        ExprKind::Index { object, index, .. } => {
            visit_expr(context, object, diagnostics);
            visit_expr(context, index, diagnostics);
        }
        ExprKind::Call {
            callee,
            type_args,
            args,
            trailing_closure,
            ..
        } => {
            visit_expr(context, callee, diagnostics);
            for type_arg in type_args {
                visit_type(context, type_arg, diagnostics);
            }
            for argument in args {
                visit_expr(context, &argument.expr, diagnostics);
            }
            if let Some(closure) = trailing_closure {
                visit_block(context, closure, diagnostics);
            }
        }
        ExprKind::ArrowFunction(arrow) => visit_arrow(context, arrow, diagnostics),
        ExprKind::GeneratorFunction(generator) => visit_generator(context, generator, diagnostics),
        ExprKind::Match(match_expr) => {
            check_match(context, match_expr, diagnostics);
            visit_expr(context, &match_expr.scrutinee, diagnostics);
            for arm in &match_expr.arms {
                visit_pattern(context, &arm.pattern, diagnostics);
                if let Some(guard) = &arm.guard {
                    visit_expr(context, guard, diagnostics);
                }
                match &arm.body {
                    MatchArmBody::Block(block) => visit_block(context, block, diagnostics),
                    MatchArmBody::Expr(body) => visit_expr(context, body, diagnostics),
                }
            }
        }
        ExprKind::Import(_) => {}
        ExprKind::Quote(quote) => {
            for part in &quote.parts {
                if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                    visit_expr(context, &interpolation.expr, diagnostics);
                }
            }
        }
        ExprKind::Try(try_expr) => {
            visit_block(context, &try_expr.body, diagnostics);
            for catch in &try_expr.catches {
                visit_catch_binding(context, catch, diagnostics);
                if let Some(guard) = &catch.guard {
                    visit_expr(context, guard, diagnostics);
                }
                visit_block(context, &catch.body, diagnostics);
            }
            if let Some(finally) = &try_expr.finally {
                visit_block(context, finally, diagnostics);
            }
        }
    }
}

fn visit_catch_binding(
    context: &FlowContext<'_>,
    catch: &tsp_syntax::ast::CatchClause,
    diagnostics: &mut DiagnosticBag,
) {
    match &catch.binding {
        Some(tsp_syntax::ast::CatchBinding::Pattern(pattern)) => {
            visit_pattern(context, pattern, diagnostics);
        }
        Some(tsp_syntax::ast::CatchBinding::Effect(effect)) => {
            for arg in &effect.effect_type.type_args {
                visit_type(context, arg, diagnostics);
            }
            for arg in &effect.args {
                visit_pattern(context, arg, diagnostics);
            }
        }
        None => {}
    }
}

fn visit_arrow(context: &FlowContext<'_>, arrow: &ArrowFnExpr, diagnostics: &mut DiagnosticBag) {
    if let ArrowFnParams::List {
        type_params,
        params,
    } = &arrow.params
    {
        for param in type_params {
            visit_type_param(context, param, diagnostics);
        }
        visit_params(context, params, diagnostics);
    }
    if let Some(ty) = &arrow.return_type {
        visit_type(context, ty, diagnostics);
    }
    match &arrow.body {
        ArrowBody::Block(block) => visit_block(context, block, diagnostics),
        ArrowBody::Expr(expr) => visit_expr(context, expr, diagnostics),
    }
}

fn visit_generator(
    context: &FlowContext<'_>,
    generator: &GeneratorFnExpr,
    diagnostics: &mut DiagnosticBag,
) {
    for param in &generator.type_params {
        visit_type_param(context, param, diagnostics);
    }
    visit_params(context, &generator.params, diagnostics);
    if let Some(ty) = &generator.return_type {
        visit_type(context, ty, diagnostics);
    }
    visit_block(context, &generator.body, diagnostics);
}
