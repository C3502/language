//! AST span collection used to build selection-range chains.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    ArrowBody, BlockStmt, ClassMember, Declaration, Expr, ExprKind, ForTarget, InterfaceMember,
    MatchArmBody, ModuleItem, NamespaceItem, SourceFile, Statement, StmtKind,
};

pub(super) fn collect_module_spans(ast: &SourceFile, out: &mut Vec<Span>) {
    out.push(ast.span);
    for item in &ast.items {
        match item {
            ModuleItem::Import(declaration) => out.push(declaration.span),
            ModuleItem::Export(declaration) => {
                out.push(declaration.span);
                match &declaration.kind {
                    tsp_syntax::ast::ExportKind::Named(specifiers, source) => {
                        for specifier in specifiers {
                            out.push(specifier.span);
                            out.push(specifier.name.span);
                            if let Some(alias) = &specifier.alias {
                                out.push(alias.span);
                            }
                        }
                        if source.is_some() {
                            out.push(declaration.span);
                        }
                    }
                    tsp_syntax::ast::ExportKind::All(alias, _) => {
                        if let Some(alias) = alias {
                            out.push(alias.span);
                        }
                    }
                }
            }
            ModuleItem::ExportDefault(default) => {
                out.push(default.span);
                collect_expr(&default.expr, out);
            }
            ModuleItem::Statement(statement) => collect_statement(statement, out),
        }
    }
}

fn collect_statement(statement: &Statement, out: &mut Vec<Span>) {
    out.push(statement.span);
    match &statement.kind {
        StmtKind::Block(block) => collect_block(block, out),
        StmtKind::Variable(variable) => {
            out.push(variable.span);
            if let Some(default) = &variable.default {
                collect_expr(default, out);
            }
        }
        StmtKind::TypeAlias(alias) => {
            out.push(alias.span);
            out.push(alias.name.span);
        }
        StmtKind::If(if_stmt) => {
            out.push(if_stmt.span);
            collect_expr(&if_stmt.condition, out);
            collect_statement(&if_stmt.then_branch, out);
            if let Some(else_branch) = &if_stmt.else_branch {
                collect_statement(else_branch, out);
            }
        }
        StmtKind::While(while_stmt) => {
            out.push(while_stmt.span);
            collect_expr(&while_stmt.condition, out);
            collect_statement(&while_stmt.body, out);
        }
        StmtKind::DoWhile(do_while) => {
            out.push(do_while.span);
            collect_statement(&do_while.body, out);
            collect_expr(&do_while.condition, out);
        }
        StmtKind::For(for_stmt) => {
            out.push(for_stmt.span);
            if let Some(condition) = &for_stmt.condition {
                collect_expr(condition, out);
            }
            if let Some(update) = &for_stmt.update {
                collect_expr(update, out);
            }
            collect_statement(&for_stmt.body, out);
        }
        StmtKind::ForIn(for_in) => {
            out.push(for_in.span);
            collect_for_target(&for_in.target, out);
            collect_expr(&for_in.iterable, out);
            collect_statement(&for_in.body, out);
        }
        StmtKind::ForOf(for_of) => {
            out.push(for_of.span);
            collect_for_target(&for_of.target, out);
            collect_expr(&for_of.iterable, out);
            collect_statement(&for_of.body, out);
        }
        StmtKind::Return(return_stmt) => {
            out.push(return_stmt.span);
            if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &return_stmt.value {
                collect_expr(expr, out);
            }
        }
        StmtKind::Break(_) | StmtKind::Continue(_) => {}
        StmtKind::Try(try_stmt) => {
            out.push(try_stmt.span);
            collect_block(&try_stmt.body, out);
            for catch in &try_stmt.catches {
                out.push(catch.span);
                if let Some(pattern) = &catch.pattern {
                    out.push(pattern.span);
                }
                if let Some(guard) = &catch.guard {
                    collect_expr(guard, out);
                }
                collect_block(&catch.body, out);
            }
            if let Some(finally) = &try_stmt.finally {
                collect_block(finally, out);
            }
        }
        StmtKind::Expr { expr, .. } => collect_expr(expr, out),
        StmtKind::Decl(declaration) => collect_declaration(declaration, out),
    }
}

fn collect_for_target(target: &ForTarget, out: &mut Vec<Span>) {
    match target {
        ForTarget::Variable(variable) => {
            out.push(variable.span);
            if let Some(default) = &variable.default {
                collect_expr(default, out);
            }
        }
        ForTarget::Expr(expr) => collect_expr(expr, out),
    }
}

fn collect_block(block: &BlockStmt, out: &mut Vec<Span>) {
    out.push(block.span);
    for statement in &block.statements {
        collect_statement(statement, out);
    }
}

fn collect_declaration(declaration: &Declaration, out: &mut Vec<Span>) {
    match declaration {
        Declaration::Class(class) => {
            out.push(class.span);
            if let Some(name) = &class.name {
                out.push(name.span);
            }
            for member in &class.members {
                collect_class_member(member, out);
            }
        }
        Declaration::Interface(interface) => {
            out.push(interface.span);
            out.push(interface.name.span);
            for member in &interface.members {
                collect_interface_member(member, out);
            }
        }
        Declaration::Enum(enumeration) => {
            out.push(enumeration.span);
            out.push(enumeration.name.span);
        }
        Declaration::TypeBlock(type_declaration) => {
            out.push(type_declaration.span);
            out.push(type_declaration.name.span);
            out.push(type_declaration.block.span);
        }
        Declaration::Function(function) => {
            out.push(function.span);
            if let Some(name) = &function.name {
                out.push(name.span);
            }
            for param in &function.params {
                out.push(param.span);
            }
            if let Some(body) = &function.body {
                collect_block(body, out);
            }
        }
        Declaration::Namespace(namespace) => {
            out.push(namespace.span);
            for part in &namespace.name.parts {
                out.push(part.span);
            }
            for item in &namespace.items {
                match item {
                    NamespaceItem::Statement(statement) => collect_statement(statement, out),
                    NamespaceItem::Import(declaration) => out.push(declaration.span),
                    NamespaceItem::Export(declaration) => out.push(declaration.span),
                }
            }
        }
        Declaration::Annotation(annotation) => {
            out.push(annotation.span);
            out.push(annotation.name.span);
        }
        Declaration::Macro(mac) => {
            out.push(mac.span);
            out.push(mac.name.span);
            for param in &mac.params {
                out.push(param.span);
            }
            if let Some(body) = &mac.body {
                collect_block(body, out);
            }
        }
        Declaration::DeclareGlobal(global) => {
            out.push(global.span);
            for statement in &global.statements {
                collect_statement(statement, out);
            }
        }
    }
}

fn collect_class_member(member: &ClassMember, out: &mut Vec<Span>) {
    match member {
        ClassMember::Field {
            span,
            name,
            default,
            ..
        } => {
            out.push(*span);
            out.push(name.span);
            if let Some(default) = default {
                collect_expr(default, out);
            }
        }
        ClassMember::Method {
            span,
            name,
            params,
            body,
            ..
        } => {
            out.push(*span);
            out.push(name.span);
            for param in params {
                out.push(param.span);
            }
            if let Some(body) = body {
                collect_block(body, out);
            }
        }
        ClassMember::Getter {
            span, name, body, ..
        } => {
            out.push(*span);
            out.push(name.span);
            if let Some(body) = body {
                collect_block(body, out);
            }
        }
        ClassMember::Setter {
            span,
            name,
            param,
            body,
            ..
        } => {
            out.push(*span);
            out.push(name.span);
            out.push(param.span);
            if let Some(body) = body {
                collect_block(body, out);
            }
        }
        ClassMember::Constructor {
            span, params, body, ..
        } => {
            out.push(*span);
            for param in params {
                out.push(param.span);
            }
            if let Some(body) = body {
                collect_block(body, out);
            }
        }
        ClassMember::StaticBlock { span, body } => {
            out.push(*span);
            collect_block(body, out);
        }
    }
}

fn collect_interface_member(member: &InterfaceMember, out: &mut Vec<Span>) {
    match member {
        InterfaceMember::Field { name, span, .. } => {
            out.push(*span);
            out.push(name.span);
        }
        InterfaceMember::Method {
            span,
            name,
            params,
            body,
            ..
        } => {
            out.push(*span);
            out.push(name.span);
            for param in params {
                out.push(param.span);
            }
            if let Some(body) = body {
                collect_block(body, out);
            }
        }
        InterfaceMember::Getter {
            span, name, body, ..
        } => {
            out.push(*span);
            out.push(name.span);
            if let Some(body) = body {
                collect_block(body, out);
            }
        }
        InterfaceMember::Setter {
            span,
            name,
            param,
            body,
            ..
        } => {
            out.push(*span);
            out.push(name.span);
            out.push(param.span);
            if let Some(body) = body {
                collect_block(body, out);
            }
        }
        InterfaceMember::CallSignature { span, params, .. }
        | InterfaceMember::ConstructSignature { span, params, .. } => {
            out.push(*span);
            for param in params {
                out.push(param.span);
            }
        }
    }
}

fn collect_expr(expr: &Expr, out: &mut Vec<Span>) {
    out.push(expr.span);
    match &expr.kind {
        ExprKind::Literal(_) | ExprKind::This | ExprKind::Super | ExprKind::Import(_) => {}
        ExprKind::Ident(_) => {}
        ExprKind::Paren(inner) | ExprKind::Await(inner) => collect_expr(inner, out),
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                collect_expr(&element.expr, out);
            }
        }
        ExprKind::Template(template) => {
            if let Some(tag) = &template.tag {
                collect_expr(tag, out);
            }
            for part in &template.parts {
                if let tsp_syntax::ast::TemplatePart::Interpolation(interpolation) = part {
                    collect_expr(&interpolation.expr, out);
                }
            }
        }
        ExprKind::Unary { operand, .. } | ExprKind::Update { operand, .. } => {
            collect_expr(operand, out);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            collect_expr(left, out);
            collect_expr(right, out);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_expr(condition, out);
            collect_expr(then_branch, out);
            collect_expr(else_branch, out);
        }
        ExprKind::InstanceOf { expr: inner, .. } | ExprKind::As { expr: inner, .. } => {
            collect_expr(inner, out);
        }
        ExprKind::Yield { value, .. } => match value {
            Some(tsp_syntax::ast::YieldValue::Expr(inner)) => collect_expr(inner, out),
            Some(tsp_syntax::ast::YieldValue::Type(_)) | None => {}
        },
        ExprKind::Member {
            object, property, ..
        } => {
            out.push(property.span);
            collect_expr(object, out);
        }
        ExprKind::Index { object, index, .. } => {
            collect_expr(object, out);
            collect_expr(index, out);
        }
        ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } => {
            collect_expr(callee, out);
            for argument in args {
                out.push(argument.span);
                collect_expr(&argument.expr, out);
            }
            if let Some(closure) = trailing_closure {
                collect_block(closure, out);
            }
        }
        ExprKind::ArrowFunction(arrow) => match &arrow.body {
            ArrowBody::Block(block) => collect_block(block, out),
            ArrowBody::Expr(inner) => collect_expr(inner, out),
        },
        ExprKind::GeneratorFunction(generator) => collect_block(&generator.body, out),
        ExprKind::Match(match_expr) => {
            collect_expr(&match_expr.scrutinee, out);
            for arm in &match_expr.arms {
                out.push(arm.span);
                if let Some(guard) = &arm.guard {
                    collect_expr(guard, out);
                }
                match &arm.body {
                    MatchArmBody::Block(block) => collect_block(block, out),
                    MatchArmBody::Expr(inner) => collect_expr(inner, out),
                }
            }
        }
        ExprKind::Quote(quote) => {
            for part in &quote.parts {
                if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                    collect_expr(&interpolation.expr, out);
                }
            }
        }
    }
}
