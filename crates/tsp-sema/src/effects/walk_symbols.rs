//! Symbol and call-node collection helpers shared by expression walking.

use tsp_syntax::ast::{ArrowBody, BlockStmt, Expr, ExprKind, Statement, StmtKind};

use crate::symbol::SymbolId;

pub(super) fn binding_symbol(
    analysis: &crate::NameAnalysis,
    pattern: &tsp_syntax::ast::BindingPattern,
) -> Option<SymbolId> {
    match pattern {
        tsp_syntax::ast::BindingPattern::Ident { name, .. } => {
            analysis.span_refs.get(&name.span).copied()
        }
        tsp_syntax::ast::BindingPattern::Array { .. } => None,
    }
}

/// Collects every call expression nested in `expr` together with whether the
/// call is directly awaited (`await call(...)`).
pub(super) fn collect_call_nodes(
    expr: &Expr,
    awaited: bool,
    out: &mut Vec<(tsp_syntax::ast::NodeId, bool)>,
) {
    match &expr.kind {
        ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } => {
            out.push((expr.id, awaited));
            // Awaiting a Promise combinator or chain consumes the promises
            // supplied to it as well as the outer call's result. This is the
            // same rule the `Scoped Promise` pass applies when tracking taint.
            let consumes_inputs = awaited && is_promise_chain_call(callee);
            collect_call_nodes(callee, consumes_inputs, out);
            for argument in args {
                collect_call_nodes(&argument.expr, consumes_inputs, out);
            }
            if let Some(block) = trailing_closure {
                for statement in &block.statements {
                    collect_statement_call_nodes(statement, out);
                }
            }
        }
        ExprKind::Await(inner) => collect_call_nodes(inner, true, out),
        ExprKind::Paren(inner)
        | ExprKind::Unary { operand: inner, .. }
        | ExprKind::Update { operand: inner, .. }
        | ExprKind::As { expr: inner, .. }
        | ExprKind::InstanceOf { expr: inner, .. } => collect_call_nodes(inner, awaited, out),
        ExprKind::Member { object: inner, .. } => collect_call_nodes(inner, awaited, out),
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            collect_call_nodes(left, awaited, out);
            collect_call_nodes(right, awaited, out);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_call_nodes(condition, awaited, out);
            collect_call_nodes(then_branch, awaited, out);
            collect_call_nodes(else_branch, awaited, out);
        }
        ExprKind::Index { object, index, .. } => {
            collect_call_nodes(object, awaited, out);
            collect_call_nodes(index, awaited, out);
        }
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                collect_call_nodes(&element.expr, awaited, out);
            }
        }
        ExprKind::ArrowFunction(arrow) => match &arrow.body {
            ArrowBody::Expr(body) => collect_call_nodes(body, awaited, out),
            ArrowBody::Block(block) => {
                for statement in &block.statements {
                    collect_statement_call_nodes(statement, out);
                }
            }
        },
        ExprKind::Template(template) => {
            for part in &template.parts {
                if let tsp_syntax::ast::TemplatePart::Interpolation(part) = part {
                    collect_call_nodes(&part.expr, awaited, out);
                }
            }
        }
        ExprKind::Try(try_expr) => {
            for statement in &try_expr.body.statements {
                collect_statement_call_nodes(statement, out);
            }
            for catch in &try_expr.catches {
                if let Some(guard) = &catch.guard {
                    collect_call_nodes(guard, false, out);
                }
                for statement in &catch.body.statements {
                    collect_statement_call_nodes(statement, out);
                }
            }
            if let Some(finally) = &try_expr.finally {
                for statement in &finally.statements {
                    collect_statement_call_nodes(statement, out);
                }
            }
        }
        ExprKind::Literal(_)
        | ExprKind::Ident(_)
        | ExprKind::This
        | ExprKind::Super
        | ExprKind::GeneratorFunction(_)
        | ExprKind::Match(_)
        | ExprKind::Yield { .. }
        | ExprKind::Import(_)
        | ExprKind::Quote(_) => {}
    }
}

fn is_promise_chain_call(callee: &Expr) -> bool {
    let ExprKind::Member { property, .. } = &callee.kind else {
        return false;
    };
    matches!(
        property.name.as_str(),
        "all" | "race" | "any" | "allSettled" | "then" | "catch" | "finally"
    )
}

pub(super) fn collect_statement_call_nodes(
    statement: &Statement,
    out: &mut Vec<(tsp_syntax::ast::NodeId, bool)>,
) {
    match &statement.kind {
        StmtKind::Block(block) => {
            for statement in &block.statements {
                collect_statement_call_nodes(statement, out);
            }
        }
        StmtKind::Variable(variable) => {
            if let Some(default) = &variable.default {
                collect_call_nodes(default, false, out);
            }
        }
        StmtKind::Expr { expr, .. } => collect_call_nodes(expr, false, out),
        StmtKind::Return(item) => {
            if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                collect_call_nodes(expr, false, out);
            }
        }
        StmtKind::If(item) => {
            collect_call_nodes(&item.condition, false, out);
            collect_statement_call_nodes(&item.then_branch, out);
            if let Some(branch) = &item.else_branch {
                collect_statement_call_nodes(branch, out);
            }
        }
        _ => {}
    }
}

/// Collects every symbol referenced inside a closure nested in `expr`.
pub(super) fn collect_closure_symbols(
    analysis: &crate::NameAnalysis,
    module: crate::ModuleId,
    expr: &Expr,
    out: &mut Vec<SymbolId>,
) {
    match &expr.kind {
        ExprKind::ArrowFunction(arrow) => match &arrow.body {
            ArrowBody::Expr(body) => collect_expr_symbols(analysis, module, body, out),
            ArrowBody::Block(block) => collect_block_symbols(analysis, module, block, out),
        },
        ExprKind::GeneratorFunction(generator) => {
            collect_block_symbols(analysis, module, &generator.body, out);
        }
        ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } => {
            collect_closure_symbols(analysis, module, callee, out);
            for argument in args {
                collect_closure_symbols(analysis, module, &argument.expr, out);
            }
            if let Some(block) = trailing_closure {
                collect_block_symbols(analysis, module, block, out);
            }
        }
        ExprKind::Paren(inner)
        | ExprKind::Await(inner)
        | ExprKind::Unary { operand: inner, .. }
        | ExprKind::Update { operand: inner, .. }
        | ExprKind::As { expr: inner, .. }
        | ExprKind::InstanceOf { expr: inner, .. }
        | ExprKind::Member { object: inner, .. } => {
            collect_closure_symbols(analysis, module, inner, out);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            collect_closure_symbols(analysis, module, left, out);
            collect_closure_symbols(analysis, module, right, out);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_closure_symbols(analysis, module, condition, out);
            collect_closure_symbols(analysis, module, then_branch, out);
            collect_closure_symbols(analysis, module, else_branch, out);
        }
        ExprKind::Index { object, index, .. } => {
            collect_closure_symbols(analysis, module, object, out);
            collect_closure_symbols(analysis, module, index, out);
        }
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                collect_closure_symbols(analysis, module, &element.expr, out);
            }
        }
        _ => {}
    }
}

pub(super) fn collect_expr_symbols(
    analysis: &crate::NameAnalysis,
    module: crate::ModuleId,
    expr: &Expr,
    out: &mut Vec<SymbolId>,
) {
    match &expr.kind {
        ExprKind::Ident(ident) => {
            if let Some(symbol) = analysis.value_refs.get(&(module, expr.id)) {
                out.push(*symbol);
            } else if let Some(symbol) = analysis.span_refs.get(&ident.span) {
                out.push(*symbol);
            }
        }
        ExprKind::Paren(inner)
        | ExprKind::Await(inner)
        | ExprKind::Unary { operand: inner, .. }
        | ExprKind::Update { operand: inner, .. }
        | ExprKind::As { expr: inner, .. }
        | ExprKind::InstanceOf { expr: inner, .. }
        | ExprKind::Member { object: inner, .. } => {
            collect_expr_symbols(analysis, module, inner, out);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            collect_expr_symbols(analysis, module, left, out);
            collect_expr_symbols(analysis, module, right, out);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_expr_symbols(analysis, module, condition, out);
            collect_expr_symbols(analysis, module, then_branch, out);
            collect_expr_symbols(analysis, module, else_branch, out);
        }
        ExprKind::Index { object, index, .. } => {
            collect_expr_symbols(analysis, module, object, out);
            collect_expr_symbols(analysis, module, index, out);
        }
        ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } => {
            collect_expr_symbols(analysis, module, callee, out);
            for argument in args {
                collect_expr_symbols(analysis, module, &argument.expr, out);
            }
            if let Some(block) = trailing_closure {
                collect_block_symbols(analysis, module, block, out);
            }
        }
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                collect_expr_symbols(analysis, module, &element.expr, out);
            }
        }
        ExprKind::ArrowFunction(arrow) => match &arrow.body {
            ArrowBody::Expr(body) => collect_expr_symbols(analysis, module, body, out),
            ArrowBody::Block(block) => collect_block_symbols(analysis, module, block, out),
        },
        ExprKind::GeneratorFunction(generator) => {
            collect_block_symbols(analysis, module, &generator.body, out);
        }
        ExprKind::Match(matched) => {
            collect_expr_symbols(analysis, module, &matched.scrutinee, out);
            for arm in &matched.arms {
                match &arm.body {
                    tsp_syntax::ast::MatchArmBody::Expr(expr) => {
                        collect_expr_symbols(analysis, module, expr, out);
                    }
                    tsp_syntax::ast::MatchArmBody::Block(block) => {
                        collect_block_symbols(analysis, module, block, out);
                    }
                }
            }
        }
        ExprKind::Yield { value, .. } => {
            if let Some(tsp_syntax::ast::YieldValue::Expr(expr)) = value {
                collect_expr_symbols(analysis, module, expr, out);
            }
        }
        ExprKind::Template(template) => {
            if let Some(tag) = &template.tag {
                collect_expr_symbols(analysis, module, tag, out);
            }
            for part in &template.parts {
                if let tsp_syntax::ast::TemplatePart::Interpolation(part) = part {
                    collect_expr_symbols(analysis, module, &part.expr, out);
                }
            }
        }
        ExprKind::Try(try_expr) => {
            collect_block_symbols(analysis, module, &try_expr.body, out);
            for catch in &try_expr.catches {
                if let Some(guard) = &catch.guard {
                    collect_expr_symbols(analysis, module, guard, out);
                }
                collect_block_symbols(analysis, module, &catch.body, out);
            }
            if let Some(finally) = &try_expr.finally {
                collect_block_symbols(analysis, module, finally, out);
            }
        }
        ExprKind::Literal(_)
        | ExprKind::This
        | ExprKind::Super
        | ExprKind::Import(_)
        | ExprKind::Quote(_) => {}
    }
}

pub(super) fn collect_block_symbols(
    analysis: &crate::NameAnalysis,
    module: crate::ModuleId,
    block: &BlockStmt,
    out: &mut Vec<SymbolId>,
) {
    for statement in &block.statements {
        match &statement.kind {
            StmtKind::Block(block) => collect_block_symbols(analysis, module, block, out),
            StmtKind::Variable(variable) => {
                if let Some(default) = &variable.default {
                    collect_expr_symbols(analysis, module, default, out);
                }
            }
            StmtKind::If(item) => {
                collect_expr_symbols(analysis, module, &item.condition, out);
                collect_statement_symbols(analysis, module, &item.then_branch, out);
                if let Some(branch) = &item.else_branch {
                    collect_statement_symbols(analysis, module, branch, out);
                }
            }
            StmtKind::While(item) => {
                collect_expr_symbols(analysis, module, &item.condition, out);
                collect_statement_symbols(analysis, module, &item.body, out);
            }
            StmtKind::DoWhile(item) => {
                collect_statement_symbols(analysis, module, &item.body, out);
                collect_expr_symbols(analysis, module, &item.condition, out);
            }
            StmtKind::For(item) => {
                if let Some(condition) = &item.condition {
                    collect_expr_symbols(analysis, module, condition, out);
                }
                if let Some(update) = &item.update {
                    collect_expr_symbols(analysis, module, update, out);
                }
                collect_statement_symbols(analysis, module, &item.body, out);
            }
            StmtKind::ForIn(item) => {
                collect_expr_symbols(analysis, module, &item.iterable, out);
                collect_statement_symbols(analysis, module, &item.body, out);
            }
            StmtKind::ForOf(item) => {
                collect_expr_symbols(analysis, module, &item.iterable, out);
                collect_statement_symbols(analysis, module, &item.body, out);
            }
            StmtKind::Return(item) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                    collect_expr_symbols(analysis, module, expr, out);
                }
            }
            StmtKind::Throw(item) => collect_expr_symbols(analysis, module, &item.value, out),
            StmtKind::Try(item) => {
                collect_block_symbols(analysis, module, &item.body, out);
                for catch in &item.catches {
                    collect_block_symbols(analysis, module, &catch.body, out);
                }
                if let Some(finally) = &item.finally {
                    collect_block_symbols(analysis, module, finally, out);
                }
            }
            StmtKind::Expr { expr, .. } => collect_expr_symbols(analysis, module, expr, out),
            _ => {}
        }
    }
}

pub(super) fn collect_statement_symbols(
    analysis: &crate::NameAnalysis,
    module: crate::ModuleId,
    statement: &Statement,
    out: &mut Vec<SymbolId>,
) {
    match &statement.kind {
        StmtKind::Block(block) => collect_block_symbols(analysis, module, block, out),
        StmtKind::Expr { expr, .. } => collect_expr_symbols(analysis, module, expr, out),
        StmtKind::Return(item) => {
            if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                collect_expr_symbols(analysis, module, expr, out);
            }
        }
        _ => {}
    }
}
