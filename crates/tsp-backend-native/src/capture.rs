//! Free-variable analysis for closure capture lowering.
//!
//! Identifies which outer local variables are referenced inside nested arrow
//! functions and function expressions so the native backend can heap-box those
//! variables (preserving shared mutable capture semantics) and pass their cells
//! in closure environments.

use std::collections::BTreeSet;
use tsp::ast;

/// Collects every outer variable (from `available_outer`) that is captured by
/// `arrow` or any closure nested inside it.
pub(crate) fn free_vars_in_arrow(
    arrow: &ast::ArrowFunctionExpression,
    available_outer: &BTreeSet<String>,
) -> Vec<String> {
    let mut bound = BTreeSet::new();
    collect_param_names(&arrow.parameters, &mut bound);
    let mut free = BTreeSet::new();
    for param in &arrow.parameters {
        if let Some(default) = &param.default_value {
            visit_expr(default, &bound, available_outer, &mut free);
        }
    }
    match &arrow.body {
        ast::ArrowFunctionBody::Expression(expr) => {
            visit_expr(expr, &bound, available_outer, &mut free);
        }
        ast::ArrowFunctionBody::Block(block) => {
            visit_block(&block.statements, &bound, available_outer, &mut free);
        }
    }
    free.into_iter().collect()
}

/// Collects every outer variable (from `available_outer`) that is captured by
/// `function` or any closure nested inside it.
pub(crate) fn free_vars_in_function_expr(
    function: &ast::FunctionExpression,
    available_outer: &BTreeSet<String>,
) -> Vec<String> {
    let mut bound = BTreeSet::new();
    collect_param_names(&function.parameters, &mut bound);
    let mut free = BTreeSet::new();
    for param in &function.parameters {
        if let Some(default) = &param.default_value {
            visit_expr(default, &bound, available_outer, &mut free);
        }
    }
    visit_block(
        &function.body.statements,
        &bound,
        available_outer,
        &mut free,
    );
    free.into_iter().collect()
}

/// Scans `statements` for any nested arrow functions or function expressions
/// and returns all variable names declared in this scope (or outer scopes)
/// that are captured by at least one nested closure.
pub(crate) fn captured_in_statements(
    statements: &[ast::Statement],
    outer_vars: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut visible = outer_vars.clone();
    collect_statement_decls(statements, &mut visible);
    let mut captured = BTreeSet::new();
    scan_statements_for_closures(statements, &visible, &mut captured);
    captured
}

fn collect_param_names(params: &[ast::Parameter], out: &mut BTreeSet<String>) {
    for param in params {
        collect_binding_pattern(&param.pattern, out);
    }
}

fn collect_binding_pattern(pattern: &ast::BindingPattern, out: &mut BTreeSet<String>) {
    match pattern {
        ast::BindingPattern::Identifier(id) => {
            out.insert(id.name.clone());
        }
        ast::BindingPattern::Array(arr) => {
            for elem in &arr.elements {
                match elem {
                    ast::ArrayBindingElement::Binding { pattern, .. } => {
                        collect_binding_pattern(pattern, out);
                    }
                    ast::ArrayBindingElement::Rest(rest) => {
                        collect_binding_pattern(&rest.pattern, out);
                    }
                    ast::ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }
}

fn collect_pattern_bindings(pattern: &ast::Pattern, out: &mut BTreeSet<String>) {
    match &pattern.kind {
        ast::PatternKind::Binding(id) => {
            out.insert(id.name.clone());
        }
        ast::PatternKind::Type {
            binding: Some(id), ..
        } => {
            out.insert(id.name.clone());
        }
        ast::PatternKind::Or(alts) => {
            for alt in alts {
                collect_pattern_bindings(alt, out);
            }
        }
        ast::PatternKind::Array(arr) => {
            for elem in &arr.elements {
                collect_pattern_bindings(elem, out);
            }
        }
        ast::PatternKind::Enum {
            payload: Some(pats),
            ..
        } => {
            for pat in pats {
                collect_pattern_bindings(pat, out);
            }
        }
        ast::PatternKind::Rest(inner) => collect_pattern_bindings(inner, out),
        _ => {}
    }
}

fn collect_statement_decls(statements: &[ast::Statement], out: &mut BTreeSet<String>) {
    for stmt in statements {
        match &stmt.kind {
            ast::StatementKind::Variable(var) => {
                for decl in &var.declarations {
                    collect_binding_pattern(&decl.pattern, out);
                }
            }
            ast::StatementKind::Using(using_stmt) => {
                for decl in &using_stmt.declarations {
                    out.insert(decl.name.name.clone());
                }
            }
            ast::StatementKind::Block(block) => {
                collect_statement_decls(&block.statements, out);
            }
            ast::StatementKind::If(stmt) => {
                collect_statement_decls(std::slice::from_ref(&stmt.then_branch), out);
                if let Some(else_branch) = &stmt.else_branch {
                    collect_statement_decls(std::slice::from_ref(else_branch), out);
                }
            }
            ast::StatementKind::While(stmt) => {
                collect_statement_decls(std::slice::from_ref(&stmt.body), out);
            }
            ast::StatementKind::DoWhile(stmt) => {
                collect_statement_decls(std::slice::from_ref(&stmt.body), out);
            }
            ast::StatementKind::For(stmt) => {
                if let Some(ast::ForInitializer::Variable(var)) = &stmt.initializer {
                    for decl in &var.declarations {
                        collect_binding_pattern(&decl.pattern, out);
                    }
                }
                collect_statement_decls(std::slice::from_ref(&stmt.body), out);
            }
            ast::StatementKind::ForOf(stmt) => {
                if let ast::ForEachBinding::Variable(var) = &stmt.binding {
                    for decl in &var.declarations {
                        collect_binding_pattern(&decl.pattern, out);
                    }
                }
                collect_statement_decls(std::slice::from_ref(&stmt.body), out);
            }
            ast::StatementKind::ForIn(stmt) => {
                if let ast::ForEachBinding::Variable(var) = &stmt.binding {
                    for decl in &var.declarations {
                        collect_binding_pattern(&decl.pattern, out);
                    }
                }
                collect_statement_decls(std::slice::from_ref(&stmt.body), out);
            }
            ast::StatementKind::Try(stmt) => {
                collect_statement_decls(&stmt.body.statements, out);
                for clause in &stmt.catch_clauses {
                    if let Some(param) = &clause.parameter {
                        out.insert(param.name.name.clone());
                    }
                    collect_statement_decls(&clause.body.statements, out);
                }
                if let Some(finally_body) = &stmt.finally_body {
                    collect_statement_decls(&finally_body.statements, out);
                }
            }
            _ => {}
        }
    }
}

fn scan_statements_for_closures(
    statements: &[ast::Statement],
    visible: &BTreeSet<String>,
    captured: &mut BTreeSet<String>,
) {
    for stmt in statements {
        match &stmt.kind {
            ast::StatementKind::Variable(var) => {
                for decl in &var.declarations {
                    if let Some(init) = &decl.initializer {
                        scan_expr_for_closures(init, visible, captured);
                    }
                }
            }
            ast::StatementKind::Using(using_stmt) => {
                for decl in &using_stmt.declarations {
                    scan_expr_for_closures(&decl.initializer, visible, captured);
                }
            }
            ast::StatementKind::Expression(expr_stmt) => {
                scan_expr_for_closures(&expr_stmt.expression, visible, captured);
            }
            ast::StatementKind::Return(ret) => {
                if let Some(arg) = &ret.argument {
                    scan_expr_for_closures(arg, visible, captured);
                }
            }
            ast::StatementKind::Block(block) => {
                scan_statements_for_closures(&block.statements, visible, captured);
            }
            ast::StatementKind::If(stmt) => {
                scan_expr_for_closures(&stmt.condition, visible, captured);
                scan_statements_for_closures(
                    std::slice::from_ref(&stmt.then_branch),
                    visible,
                    captured,
                );
                if let Some(else_branch) = &stmt.else_branch {
                    scan_statements_for_closures(
                        std::slice::from_ref(else_branch),
                        visible,
                        captured,
                    );
                }
            }
            ast::StatementKind::While(stmt) => {
                scan_expr_for_closures(&stmt.condition, visible, captured);
                scan_statements_for_closures(std::slice::from_ref(&stmt.body), visible, captured);
            }
            ast::StatementKind::DoWhile(stmt) => {
                scan_statements_for_closures(std::slice::from_ref(&stmt.body), visible, captured);
                scan_expr_for_closures(&stmt.condition, visible, captured);
            }
            ast::StatementKind::For(stmt) => {
                if let Some(init) = &stmt.initializer {
                    match init {
                        ast::ForInitializer::Variable(var) => {
                            for decl in &var.declarations {
                                if let Some(init) = &decl.initializer {
                                    scan_expr_for_closures(init, visible, captured);
                                }
                            }
                        }
                        ast::ForInitializer::Expression(expr) => {
                            scan_expr_for_closures(expr, visible, captured);
                        }
                    }
                }
                if let Some(cond) = &stmt.condition {
                    scan_expr_for_closures(cond, visible, captured);
                }
                if let Some(update) = &stmt.update {
                    scan_expr_for_closures(update, visible, captured);
                }
                scan_statements_for_closures(std::slice::from_ref(&stmt.body), visible, captured);
            }
            ast::StatementKind::ForOf(stmt) => {
                scan_expr_for_closures(&stmt.expression, visible, captured);
                scan_statements_for_closures(std::slice::from_ref(&stmt.body), visible, captured);
            }
            ast::StatementKind::ForIn(stmt) => {
                scan_expr_for_closures(&stmt.expression, visible, captured);
                scan_statements_for_closures(std::slice::from_ref(&stmt.body), visible, captured);
            }
            ast::StatementKind::Try(stmt) => {
                scan_statements_for_closures(&stmt.body.statements, visible, captured);
                for clause in &stmt.catch_clauses {
                    scan_statements_for_closures(&clause.body.statements, visible, captured);
                }
                if let Some(finally_body) = &stmt.finally_body {
                    scan_statements_for_closures(&finally_body.statements, visible, captured);
                }
            }
            ast::StatementKind::Export(exp) => match &exp.kind {
                ast::ExportKind::Declaration(inner)
                | ast::ExportKind::DefaultDeclaration(inner) => {
                    scan_statements_for_closures(std::slice::from_ref(inner), visible, captured);
                }
                ast::ExportKind::DefaultExpression(expr) => {
                    scan_expr_for_closures(expr, visible, captured);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn scan_expr_for_closures(
    expr: &ast::Expression,
    visible: &BTreeSet<String>,
    captured: &mut BTreeSet<String>,
) {
    match &expr.kind {
        ast::ExpressionKind::Arrow(arrow) => {
            for name in free_vars_in_arrow(arrow, visible) {
                captured.insert(name);
            }
        }
        ast::ExpressionKind::Function(func) => {
            for name in free_vars_in_function_expr(func, visible) {
                captured.insert(name);
            }
        }
        ast::ExpressionKind::Parenthesized(inner)
        | ast::ExpressionKind::Await(inner)
        | ast::ExpressionKind::As {
            expression: inner, ..
        } => {
            scan_expr_for_closures(inner, visible, captured);
        }
        ast::ExpressionKind::Yield(y) => {
            if let Some(arg) = &y.argument {
                scan_expr_for_closures(arg, visible, captured);
            }
        }
        ast::ExpressionKind::Unary { operand, .. }
        | ast::ExpressionKind::Update { operand, .. } => {
            scan_expr_for_closures(operand, visible, captured);
        }
        ast::ExpressionKind::Binary { left, right, .. } => {
            scan_expr_for_closures(left, visible, captured);
            scan_expr_for_closures(right, visible, captured);
        }
        ast::ExpressionKind::InstanceOf { value, .. } => {
            scan_expr_for_closures(value, visible, captured);
        }
        ast::ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            scan_expr_for_closures(condition, visible, captured);
            scan_expr_for_closures(when_true, visible, captured);
            scan_expr_for_closures(when_false, visible, captured);
        }
        ast::ExpressionKind::Assignment { target, value, .. } => {
            scan_expr_for_closures(target, visible, captured);
            scan_expr_for_closures(value, visible, captured);
        }
        ast::ExpressionKind::Call {
            callee,
            arguments,
            trailing_closure,
            ..
        } => {
            scan_expr_for_closures(callee, visible, captured);
            for arg in arguments {
                match arg {
                    ast::CallArgument::Expression(e) => {
                        scan_expr_for_closures(e, visible, captured)
                    }
                    ast::CallArgument::Spread(s) => {
                        scan_expr_for_closures(&s.argument, visible, captured)
                    }
                }
            }
            if let Some(closure) = trailing_closure {
                for name in free_vars_in_arrow(closure, visible) {
                    captured.insert(name);
                }
            }
        }
        ast::ExpressionKind::New {
            callee, arguments, ..
        } => {
            scan_expr_for_closures(callee, visible, captured);
            for arg in arguments {
                match arg {
                    ast::CallArgument::Expression(e) => {
                        scan_expr_for_closures(e, visible, captured)
                    }
                    ast::CallArgument::Spread(s) => {
                        scan_expr_for_closures(&s.argument, visible, captured)
                    }
                }
            }
        }
        ast::ExpressionKind::Member { object, .. } => {
            scan_expr_for_closures(object, visible, captured);
        }
        ast::ExpressionKind::Index { object, index, .. } => {
            scan_expr_for_closures(object, visible, captured);
            scan_expr_for_closures(index, visible, captured);
        }
        ast::ExpressionKind::ArrayLiteral(elems) => {
            for elem in elems {
                match elem {
                    ast::ArrayElement::Expression(e) => {
                        scan_expr_for_closures(e, visible, captured)
                    }
                    ast::ArrayElement::Spread(s) => {
                        scan_expr_for_closures(&s.argument, visible, captured)
                    }
                    ast::ArrayElement::Hole => {}
                }
            }
        }
        ast::ExpressionKind::Template(tpl) => {
            for e in &tpl.expressions {
                scan_expr_for_closures(e, visible, captured);
            }
        }
        ast::ExpressionKind::Match(m) => {
            scan_expr_for_closures(&m.subject, visible, captured);
            for arm in &m.arms {
                let mut arm_visible = visible.clone();
                collect_pattern_bindings(&arm.pattern, &mut arm_visible);
                if let Some(guard) = &arm.guard {
                    scan_expr_for_closures(guard, &arm_visible, captured);
                }
                match &arm.body {
                    ast::MatchArmBody::Expression(e) => {
                        scan_expr_for_closures(e, &arm_visible, captured)
                    }
                    ast::MatchArmBody::Block(block) => {
                        collect_statement_decls(&block.statements, &mut arm_visible);
                        scan_statements_for_closures(&block.statements, &arm_visible, captured);
                    }
                }
            }
        }
        _ => {}
    }
}

fn visit_block(
    statements: &[ast::Statement],
    outer_bound: &BTreeSet<String>,
    available_outer: &BTreeSet<String>,
    free: &mut BTreeSet<String>,
) {
    let mut bound = outer_bound.clone();
    for stmt in statements {
        visit_stmt(stmt, &mut bound, available_outer, free);
    }
}

fn visit_stmt(
    stmt: &ast::Statement,
    bound: &mut BTreeSet<String>,
    available_outer: &BTreeSet<String>,
    free: &mut BTreeSet<String>,
) {
    match &stmt.kind {
        ast::StatementKind::Variable(var) => {
            for decl in &var.declarations {
                if let Some(init) = &decl.initializer {
                    visit_expr(init, bound, available_outer, free);
                }
                collect_binding_pattern(&decl.pattern, bound);
            }
        }
        ast::StatementKind::Using(using_stmt) => {
            for decl in &using_stmt.declarations {
                visit_expr(&decl.initializer, bound, available_outer, free);
                bound.insert(decl.name.name.clone());
            }
        }
        ast::StatementKind::Function(func) => {
            bound.insert(func.name.name.clone());
            let mut inner_bound = bound.clone();
            collect_param_names(&func.parameters, &mut inner_bound);
            for param in &func.parameters {
                if let Some(default) = &param.default_value {
                    visit_expr(default, &inner_bound, available_outer, free);
                }
            }
            visit_block(&func.body.statements, &inner_bound, available_outer, free);
        }
        ast::StatementKind::Expression(expr_stmt) => {
            visit_expr(&expr_stmt.expression, bound, available_outer, free);
        }
        ast::StatementKind::Return(ret) => {
            if let Some(arg) = &ret.argument {
                visit_expr(arg, bound, available_outer, free);
            }
        }
        ast::StatementKind::Block(block) => {
            visit_block(&block.statements, bound, available_outer, free);
        }
        ast::StatementKind::If(stmt) => {
            visit_expr(&stmt.condition, bound, available_outer, free);
            let mut then_bound = bound.clone();
            visit_stmt(&stmt.then_branch, &mut then_bound, available_outer, free);
            if let Some(else_branch) = &stmt.else_branch {
                let mut else_bound = bound.clone();
                visit_stmt(else_branch, &mut else_bound, available_outer, free);
            }
        }
        ast::StatementKind::While(stmt) => {
            visit_expr(&stmt.condition, bound, available_outer, free);
            let mut body_bound = bound.clone();
            visit_stmt(&stmt.body, &mut body_bound, available_outer, free);
        }
        ast::StatementKind::DoWhile(stmt) => {
            let mut body_bound = bound.clone();
            visit_stmt(&stmt.body, &mut body_bound, available_outer, free);
            visit_expr(&stmt.condition, bound, available_outer, free);
        }
        ast::StatementKind::For(stmt) => {
            let mut loop_bound = bound.clone();
            if let Some(init) = &stmt.initializer {
                match init {
                    ast::ForInitializer::Variable(var) => {
                        for decl in &var.declarations {
                            if let Some(init) = &decl.initializer {
                                visit_expr(init, &loop_bound, available_outer, free);
                            }
                            collect_binding_pattern(&decl.pattern, &mut loop_bound);
                        }
                    }
                    ast::ForInitializer::Expression(expr) => {
                        visit_expr(expr, &loop_bound, available_outer, free);
                    }
                }
            }
            if let Some(cond) = &stmt.condition {
                visit_expr(cond, &loop_bound, available_outer, free);
            }
            if let Some(update) = &stmt.update {
                visit_expr(update, &loop_bound, available_outer, free);
            }
            visit_stmt(&stmt.body, &mut loop_bound, available_outer, free);
        }
        ast::StatementKind::ForOf(stmt) => {
            visit_expr(&stmt.expression, bound, available_outer, free);
            let mut loop_bound = bound.clone();
            if let ast::ForEachBinding::Variable(var) = &stmt.binding {
                for decl in &var.declarations {
                    collect_binding_pattern(&decl.pattern, &mut loop_bound);
                }
            }
            visit_stmt(&stmt.body, &mut loop_bound, available_outer, free);
        }
        ast::StatementKind::ForIn(stmt) => {
            visit_expr(&stmt.expression, bound, available_outer, free);
            let mut loop_bound = bound.clone();
            if let ast::ForEachBinding::Variable(var) = &stmt.binding {
                for decl in &var.declarations {
                    collect_binding_pattern(&decl.pattern, &mut loop_bound);
                }
            }
            visit_stmt(&stmt.body, &mut loop_bound, available_outer, free);
        }
        ast::StatementKind::Try(stmt) => {
            visit_block(&stmt.body.statements, bound, available_outer, free);
            for clause in &stmt.catch_clauses {
                let mut catch_bound = bound.clone();
                if let Some(param) = &clause.parameter {
                    catch_bound.insert(param.name.name.clone());
                }
                visit_block(&clause.body.statements, &catch_bound, available_outer, free);
            }
            if let Some(finally_body) = &stmt.finally_body {
                visit_block(&finally_body.statements, bound, available_outer, free);
            }
        }
        _ => {}
    }
}

fn visit_expr(
    expr: &ast::Expression,
    bound: &BTreeSet<String>,
    available_outer: &BTreeSet<String>,
    free: &mut BTreeSet<String>,
) {
    match &expr.kind {
        ast::ExpressionKind::Identifier(id) => {
            if !bound.contains(&id.name) && available_outer.contains(&id.name) {
                free.insert(id.name.clone());
            }
        }
        ast::ExpressionKind::Parenthesized(inner)
        | ast::ExpressionKind::Await(inner)
        | ast::ExpressionKind::As {
            expression: inner, ..
        } => {
            visit_expr(inner, bound, available_outer, free);
        }
        ast::ExpressionKind::Yield(y) => {
            if let Some(arg) = &y.argument {
                visit_expr(arg, bound, available_outer, free);
            }
        }
        ast::ExpressionKind::Unary { operand, .. }
        | ast::ExpressionKind::Update { operand, .. } => {
            visit_expr(operand, bound, available_outer, free);
        }
        ast::ExpressionKind::Binary { left, right, .. } => {
            visit_expr(left, bound, available_outer, free);
            visit_expr(right, bound, available_outer, free);
        }
        ast::ExpressionKind::InstanceOf { value, .. } => {
            visit_expr(value, bound, available_outer, free);
        }
        ast::ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            visit_expr(condition, bound, available_outer, free);
            visit_expr(when_true, bound, available_outer, free);
            visit_expr(when_false, bound, available_outer, free);
        }
        ast::ExpressionKind::Assignment { target, value, .. } => {
            visit_expr(target, bound, available_outer, free);
            visit_expr(value, bound, available_outer, free);
        }
        ast::ExpressionKind::Call {
            callee,
            arguments,
            trailing_closure,
            ..
        } => {
            visit_expr(callee, bound, available_outer, free);
            for arg in arguments {
                match arg {
                    ast::CallArgument::Expression(e) => visit_expr(e, bound, available_outer, free),
                    ast::CallArgument::Spread(s) => {
                        visit_expr(&s.argument, bound, available_outer, free)
                    }
                }
            }
            if let Some(closure) = trailing_closure {
                let mut inner_bound = bound.clone();
                collect_param_names(&closure.parameters, &mut inner_bound);
                for param in &closure.parameters {
                    if let Some(default) = &param.default_value {
                        visit_expr(default, &inner_bound, available_outer, free);
                    }
                }
                match &closure.body {
                    ast::ArrowFunctionBody::Expression(e) => {
                        visit_expr(e, &inner_bound, available_outer, free)
                    }
                    ast::ArrowFunctionBody::Block(block) => {
                        visit_block(&block.statements, &inner_bound, available_outer, free)
                    }
                }
            }
        }
        ast::ExpressionKind::New {
            callee, arguments, ..
        } => {
            visit_expr(callee, bound, available_outer, free);
            for arg in arguments {
                match arg {
                    ast::CallArgument::Expression(e) => visit_expr(e, bound, available_outer, free),
                    ast::CallArgument::Spread(s) => {
                        visit_expr(&s.argument, bound, available_outer, free)
                    }
                }
            }
        }
        ast::ExpressionKind::Member { object, .. } => {
            visit_expr(object, bound, available_outer, free);
        }
        ast::ExpressionKind::Index { object, index, .. } => {
            visit_expr(object, bound, available_outer, free);
            visit_expr(index, bound, available_outer, free);
        }
        ast::ExpressionKind::ArrayLiteral(elems) => {
            for elem in elems {
                match elem {
                    ast::ArrayElement::Expression(e) => visit_expr(e, bound, available_outer, free),
                    ast::ArrayElement::Spread(s) => {
                        visit_expr(&s.argument, bound, available_outer, free)
                    }
                    ast::ArrayElement::Hole => {}
                }
            }
        }
        ast::ExpressionKind::Template(tpl) => {
            for e in &tpl.expressions {
                visit_expr(e, bound, available_outer, free);
            }
        }
        ast::ExpressionKind::Arrow(arrow) => {
            let mut inner_bound = bound.clone();
            collect_param_names(&arrow.parameters, &mut inner_bound);
            for param in &arrow.parameters {
                if let Some(default) = &param.default_value {
                    visit_expr(default, &inner_bound, available_outer, free);
                }
            }
            match &arrow.body {
                ast::ArrowFunctionBody::Expression(e) => {
                    visit_expr(e, &inner_bound, available_outer, free)
                }
                ast::ArrowFunctionBody::Block(block) => {
                    visit_block(&block.statements, &inner_bound, available_outer, free)
                }
            }
        }
        ast::ExpressionKind::Function(func) => {
            let mut inner_bound = bound.clone();
            collect_param_names(&func.parameters, &mut inner_bound);
            for param in &func.parameters {
                if let Some(default) = &param.default_value {
                    visit_expr(default, &inner_bound, available_outer, free);
                }
            }
            visit_block(&func.body.statements, &inner_bound, available_outer, free);
        }
        ast::ExpressionKind::Match(m) => {
            visit_expr(&m.subject, bound, available_outer, free);
            for arm in &m.arms {
                let mut arm_bound = bound.clone();
                collect_pattern_bindings(&arm.pattern, &mut arm_bound);
                if let Some(guard) = &arm.guard {
                    visit_expr(guard, &arm_bound, available_outer, free);
                }
                match &arm.body {
                    ast::MatchArmBody::Expression(e) => {
                        visit_expr(e, &arm_bound, available_outer, free)
                    }
                    ast::MatchArmBody::Block(block) => {
                        visit_block(&block.statements, &arm_bound, available_outer, free)
                    }
                }
            }
        }
        _ => {}
    }
}
