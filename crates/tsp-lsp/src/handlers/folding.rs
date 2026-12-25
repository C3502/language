//! `textDocument/foldingRange` for blocks, declarations, imports, and comments.
//!
//! Folding ranges are derived from the parsed module AST (declarations and
//! statement blocks), contiguous import runs, and raw source scanning for
//! multi-line `/* ... */` comments that the lexer intentionally drops.

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::ast::{
    ArrowBody, BlockStmt, ClassMember, Declaration, Expr, ExprKind, MatchArmBody, ModuleItem,
    NamespaceItem, SourceFile, Statement, StmtKind,
};

use crate::handlers::uri_param;
use crate::position::LineIndex;
use crate::workspace::Workspace;

/// One fold candidate in source byte spans with an optional LSP kind.
#[derive(Clone, Copy)]
struct FoldCandidate {
    span: Span,
    kind: Option<&'static str>,
}

/// Handles `textDocument/foldingRange`.
pub fn folding_range(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return json!([]);
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return json!([]);
    };
    let text = workspace.text_arc(uri).unwrap_or_else(|| Arc::from(""));
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));

    let mut ast = None;
    if let Some(model) = workspace.analysis(uri) {
        if let Some(module) = model.modules().iter().find(|module| module.path == path) {
            ast = Some(Arc::clone(&module.ast));
        }
    }

    let mut candidates = Vec::new();
    if let Some(ast) = &ast {
        collect_module_candidates(ast, &mut candidates);
    }
    for (start, end) in multi_line_comments(&text) {
        candidates.push(FoldCandidate {
            span: Span::new(SourceId(0), start, end),
            kind: Some("comment"),
        });
    }

    let mut ranges: Vec<(u32, u32, Option<&'static str>)> = Vec::new();
    for candidate in candidates {
        if let Some((start_line, end_line)) = fold_lines(&line_index, &text, candidate.span) {
            ranges.push((start_line, end_line, candidate.kind));
        }
    }
    ranges.sort_by(|left, right| (left.0, left.1, left.2).cmp(&(right.0, right.1, right.2)));
    ranges.dedup();

    let values: Vec<Value> = ranges
        .into_iter()
        .map(|(start_line, end_line, kind)| match kind {
            Some(kind) => json!({
                "startLine": start_line,
                "endLine": end_line,
                "kind": kind,
            }),
            None => json!({
                "startLine": start_line,
                "endLine": end_line,
            }),
        })
        .collect();
    Value::Array(values)
}

fn fold_lines(line_index: &LineIndex, text: &str, span: Span) -> Option<(u32, u32)> {
    let start = line_index.position(text, span.start).line;
    let end_position = line_index.position(text, span.end);
    let mut end = end_position.line;
    if end_position.character == 0 && end > start {
        end -= 1;
    }
    (end > start).then_some((start, end))
}

fn collect_module_candidates(ast: &SourceFile, out: &mut Vec<FoldCandidate>) {
    let mut import_run: Option<Span> = None;
    for item in &ast.items {
        match item {
            ModuleItem::Import(declaration) => {
                out.push(FoldCandidate {
                    span: declaration.span,
                    kind: Some("imports"),
                });
                import_run = Some(match import_run {
                    Some(run) => Span::new(run.source, run.start, declaration.span.end),
                    None => declaration.span,
                });
            }
            _ => {
                if let Some(run) = import_run.take() {
                    out.push(FoldCandidate {
                        span: run,
                        kind: Some("imports"),
                    });
                }
                match item {
                    ModuleItem::Export(declaration) => {
                        // `export ... from "..."` can span multiple lines too.
                        out.push(FoldCandidate {
                            span: declaration.span,
                            kind: Some("imports"),
                        });
                    }
                    ModuleItem::ExportDefault(default) => {
                        collect_expr(&default.expr, out);
                    }
                    ModuleItem::Statement(statement) => collect_statement(statement, out),
                    ModuleItem::Import(_) => {}
                }
            }
        }
    }
    if let Some(run) = import_run {
        out.push(FoldCandidate {
            span: run,
            kind: Some("imports"),
        });
    }
}

fn collect_statement(statement: &Statement, out: &mut Vec<FoldCandidate>) {
    match &statement.kind {
        StmtKind::Block(block) => collect_block(block, out),
        StmtKind::Variable(variable) => {
            if let Some(default) = &variable.default {
                collect_expr(default, out);
            }
        }
        StmtKind::If(if_stmt) => {
            collect_expr(&if_stmt.condition, out);
            collect_statement(&if_stmt.then_branch, out);
            if let Some(else_branch) = &if_stmt.else_branch {
                collect_statement(else_branch, out);
            }
        }
        StmtKind::While(while_stmt) => {
            collect_expr(&while_stmt.condition, out);
            collect_statement(&while_stmt.body, out);
        }
        StmtKind::DoWhile(do_while) => {
            collect_statement(&do_while.body, out);
            collect_expr(&do_while.condition, out);
        }
        StmtKind::For(for_stmt) => {
            if let Some(condition) = &for_stmt.condition {
                collect_expr(condition, out);
            }
            if let Some(update) = &for_stmt.update {
                collect_expr(update, out);
            }
            collect_statement(&for_stmt.body, out);
        }
        StmtKind::ForIn(for_in) => {
            collect_expr(&for_in.iterable, out);
            collect_statement(&for_in.body, out);
        }
        StmtKind::ForOf(for_of) => {
            collect_expr(&for_of.iterable, out);
            collect_statement(&for_of.body, out);
        }
        StmtKind::Return(return_stmt) => {
            if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &return_stmt.value {
                collect_expr(expr, out);
            }
        }
        StmtKind::Try(try_stmt) => {
            collect_block(&try_stmt.body, out);
            for catch in &try_stmt.catches {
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
        StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
    }
}

fn collect_block(block: &BlockStmt, out: &mut Vec<FoldCandidate>) {
    out.push(FoldCandidate {
        span: block.span,
        kind: None,
    });
    for statement in &block.statements {
        collect_statement(statement, out);
    }
}

fn collect_declaration(declaration: &Declaration, out: &mut Vec<FoldCandidate>) {
    match declaration {
        Declaration::Class(class) => {
            out.push(FoldCandidate {
                span: class.span,
                kind: None,
            });
            for member in &class.members {
                collect_class_member(member, out);
            }
        }
        Declaration::Interface(interface) => {
            out.push(FoldCandidate {
                span: interface.span,
                kind: None,
            });
            for member in &interface.members {
                match member {
                    tsp_syntax::ast::InterfaceMember::Method {
                        body: Some(body), ..
                    }
                    | tsp_syntax::ast::InterfaceMember::Getter {
                        body: Some(body), ..
                    }
                    | tsp_syntax::ast::InterfaceMember::Setter {
                        body: Some(body), ..
                    } => collect_block(body, out),
                    _ => {}
                }
            }
        }
        Declaration::Enum(enumeration) => out.push(FoldCandidate {
            span: enumeration.span,
            kind: None,
        }),
        Declaration::TypeBlock(type_declaration) => {
            out.push(FoldCandidate {
                span: type_declaration.span,
                kind: None,
            });
            out.push(FoldCandidate {
                span: type_declaration.block.span,
                kind: None,
            });
            for item in &type_declaration.block.items {
                match item {
                    tsp_syntax::ast::TypeBlockItem::TypeAlias(alias) => out.push(FoldCandidate {
                        span: alias.span,
                        kind: None,
                    }),
                    tsp_syntax::ast::TypeBlockItem::Return(ret) => out.push(FoldCandidate {
                        span: ret.span,
                        kind: None,
                    }),
                    tsp_syntax::ast::TypeBlockItem::Match(match_expr) => {
                        collect_type_match(match_expr, out)
                    }
                }
            }
        }
        Declaration::Function(function) => {
            out.push(FoldCandidate {
                span: function.span,
                kind: None,
            });
            if let Some(body) = &function.body {
                collect_block(body, out);
            }
        }
        Declaration::Namespace(namespace) => {
            out.push(FoldCandidate {
                span: namespace.span,
                kind: None,
            });
            for item in &namespace.items {
                match item {
                    NamespaceItem::Statement(statement) => collect_statement(statement, out),
                    NamespaceItem::Import(declaration) => out.push(FoldCandidate {
                        span: declaration.span,
                        kind: Some("imports"),
                    }),
                    NamespaceItem::Export(_) => {}
                }
            }
        }
        Declaration::Annotation(annotation) => out.push(FoldCandidate {
            span: annotation.span,
            kind: None,
        }),
        Declaration::Macro(mac) => {
            out.push(FoldCandidate {
                span: mac.span,
                kind: None,
            });
            if let Some(body) = &mac.body {
                collect_block(body, out);
            }
        }
        Declaration::DeclareGlobal(global) => {
            out.push(FoldCandidate {
                span: global.span,
                kind: None,
            });
            for statement in &global.statements {
                collect_statement(statement, out);
            }
        }
    }
}

fn collect_class_member(member: &ClassMember, out: &mut Vec<FoldCandidate>) {
    match member {
        ClassMember::Field {
            span,
            default: Some(default),
            ..
        } => {
            out.push(FoldCandidate {
                span: *span,
                kind: None,
            });
            collect_expr(default, out);
        }
        ClassMember::Field { span, .. } => out.push(FoldCandidate {
            span: *span,
            kind: None,
        }),
        ClassMember::Method { span, body, .. }
        | ClassMember::Getter { span, body, .. }
        | ClassMember::Setter { span, body, .. }
        | ClassMember::Constructor { span, body, .. } => {
            out.push(FoldCandidate {
                span: *span,
                kind: None,
            });
            if let Some(body) = body {
                collect_block(body, out);
            }
        }
        ClassMember::StaticBlock { span, body } => {
            out.push(FoldCandidate {
                span: *span,
                kind: None,
            });
            collect_block(body, out);
        }
    }
}

fn collect_expr(expr: &Expr, out: &mut Vec<FoldCandidate>) {
    match &expr.kind {
        ExprKind::Literal(_)
        | ExprKind::Ident(_)
        | ExprKind::This
        | ExprKind::Super
        | ExprKind::Import(_) => {}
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
        ExprKind::Unary { operand, .. }
        | ExprKind::Update { operand, .. }
        | ExprKind::Yield {
            value: Some(tsp_syntax::ast::YieldValue::Expr(operand)),
            ..
        } => {
            collect_expr(operand, out);
        }
        ExprKind::Yield { value: None, .. }
        | ExprKind::Yield {
            value: Some(tsp_syntax::ast::YieldValue::Type(_)),
            ..
        } => {}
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
        ExprKind::Member { object, .. } => collect_expr(object, out),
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

fn collect_type_match(match_expr: &tsp_syntax::ast::TypeMatch, out: &mut Vec<FoldCandidate>) {
    out.push(FoldCandidate {
        span: match_expr.span,
        kind: None,
    });
    for arm in &match_expr.arms {
        out.push(FoldCandidate {
            span: arm.span,
            kind: None,
        });
        if let tsp_syntax::ast::TypeMatchArmBody::Block(block) = &arm.body {
            out.push(FoldCandidate {
                span: block.span,
                kind: None,
            });
            for item in &block.items {
                match item {
                    tsp_syntax::ast::TypeMatchBlockItem::TypeAlias(alias) => {
                        out.push(FoldCandidate {
                            span: alias.span,
                            kind: None,
                        })
                    }
                    tsp_syntax::ast::TypeMatchBlockItem::Return(ret) => out.push(FoldCandidate {
                        span: ret.span,
                        kind: None,
                    }),
                    tsp_syntax::ast::TypeMatchBlockItem::Match(inner) => {
                        collect_type_match(inner, out)
                    }
                    tsp_syntax::ast::TypeMatchBlockItem::Yield { span, .. } => {
                        out.push(FoldCandidate {
                            span: *span,
                            kind: None,
                        })
                    }
                }
            }
        }
    }
}

/// Scans raw source for multi-line `/* ... */` comments, skipping strings and
/// line comments so markers inside them are ignored.
fn multi_line_comments(text: &str) -> Vec<(u32, u32)> {
    let bytes = text.as_bytes();
    let mut comments = Vec::new();
    let mut index = 0usize;
    let mut string_quote: Option<u8> = None;
    let mut block_start: Option<usize> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(start) = block_start {
            if byte == b'*' && bytes.get(index + 1) == Some(&b'/') {
                let end = index + 2;
                if text
                    .get(start..end)
                    .is_some_and(|comment| comment.contains('\n'))
                {
                    comments.push((start as u32, end as u32));
                }
                block_start = None;
                index = end;
                continue;
            }
            index += 1;
            continue;
        }
        if let Some(quote) = string_quote {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == quote {
                string_quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' | b'`' => string_quote = Some(byte),
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                continue;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                block_start = Some(index);
                index += 2;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    comments
}
