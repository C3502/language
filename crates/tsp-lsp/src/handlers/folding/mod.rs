//! `textDocument/foldingRange` for blocks, declarations, imports, and comments.
//!
//! Folding ranges are derived from the parsed module AST (declarations and
//! statement blocks), contiguous import runs, and raw source scanning for
//! multi-line `/* ... */` comments that the lexer intentionally drops.

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::ast::{BlockStmt, Declaration, ModuleItem, SourceFile, Statement};
use tsp_syntax::visit::Visitor;

use crate::handlers::uri_param;
use crate::position::LineIndex;

mod comments;
use crate::workspace::Workspace;
use comments::multi_line_comments;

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
    let mut visitor = FoldingVisitor { out };
    visitor.visit_source_file(ast);
}

struct FoldingVisitor<'a> {
    out: &'a mut Vec<FoldCandidate>,
}

impl<'a> tsp_syntax::visit::Visitor<'a> for FoldingVisitor<'a> {
    fn visit_source_file(&mut self, file: &'a SourceFile) {
        let mut import_run: Option<Span> = None;
        for item in &file.items {
            match item {
                ModuleItem::Import(declaration) => {
                    self.out.push(FoldCandidate {
                        span: declaration.span,
                        kind: Some("imports"),
                    });
                    import_run = Some(match import_run {
                        Some(run) => Span::new(run.source, run.start, declaration.span.end),
                        None => declaration.span,
                    });
                    self.visit_module_item(item);
                }
                ModuleItem::Export(declaration) => {
                    if let Some(run) = import_run.take() {
                        self.out.push(FoldCandidate {
                            span: run,
                            kind: Some("imports"),
                        });
                    }
                    self.out.push(FoldCandidate {
                        span: declaration.span,
                        kind: Some("imports"),
                    });
                    self.visit_module_item(item);
                }
                ModuleItem::ExportDefault(_) | ModuleItem::Statement(_) => {
                    if let Some(run) = import_run.take() {
                        self.out.push(FoldCandidate {
                            span: run,
                            kind: Some("imports"),
                        });
                    }
                    self.visit_module_item(item);
                }
            }
        }
        if let Some(run) = import_run {
            self.out.push(FoldCandidate {
                span: run,
                kind: Some("imports"),
            });
        }
    }

    fn visit_block(&mut self, block: &'a BlockStmt) {
        self.out.push(FoldCandidate {
            span: block.span,
            kind: None,
        });
        tsp_syntax::visit::walk_block(self, block);
    }

    fn visit_declaration(&mut self, declaration: &'a Declaration) {
        let span = match declaration {
            Declaration::Class(item) => item.span,
            Declaration::Interface(item) => item.span,
            Declaration::Effect(item) => item.span,
            Declaration::Enum(item) => item.span,
            Declaration::TypeBlock(item) => item.span,
            Declaration::Function(item) => item.span,
            Declaration::Namespace(item) => item.span,
            Declaration::Annotation(item) => item.span,
            Declaration::Macro(item) => item.span,
            Declaration::DeclareGlobal(item) => item.span,
        };
        self.out.push(FoldCandidate { span, kind: None });
        tsp_syntax::visit::walk_declaration(self, declaration);
    }

    fn visit_class_member(&mut self, member: &'a tsp_syntax::ast::ClassMember) {
        let span = match member {
            tsp_syntax::ast::ClassMember::Field { span, .. }
            | tsp_syntax::ast::ClassMember::Method { span, .. }
            | tsp_syntax::ast::ClassMember::Getter { span, .. }
            | tsp_syntax::ast::ClassMember::Setter { span, .. }
            | tsp_syntax::ast::ClassMember::Constructor { span, .. }
            | tsp_syntax::ast::ClassMember::StaticBlock { span, .. } => *span,
        };
        self.out.push(FoldCandidate { span, kind: None });
        tsp_syntax::visit::walk_class_member(self, member);
    }

    fn visit_interface_member(&mut self, member: &'a tsp_syntax::ast::InterfaceMember) {
        tsp_syntax::visit::walk_interface_member(self, member);
    }

    fn visit_type_block_member(&mut self, member: &'a tsp_syntax::ast::TypeBlockItem) {
        match member {
            tsp_syntax::ast::TypeBlockItem::TypeAlias(item) => self.out.push(FoldCandidate {
                span: item.span,
                kind: None,
            }),
            tsp_syntax::ast::TypeBlockItem::Return(item) => self.out.push(FoldCandidate {
                span: item.span,
                kind: None,
            }),
            tsp_syntax::ast::TypeBlockItem::Match(_) => {}
        }
        tsp_syntax::visit::walk_type_block_member(self, member);
    }

    fn visit_type_node(&mut self, node: &'a tsp_syntax::ast::TypeNode) {
        if let tsp_syntax::ast::TypeKind::Match(match_expr) = &node.kind {
            self.collect_type_match(match_expr);
        }
        tsp_syntax::visit::walk_type_node(self, node);
    }

    fn visit_expr(&mut self, expr: &'a tsp_syntax::ast::Expr) {
        tsp_syntax::visit::walk_expr(self, expr);
    }

    fn visit_statement(&mut self, statement: &'a Statement) {
        tsp_syntax::visit::walk_statement(self, statement);
    }

    fn visit_module_item(&mut self, item: &'a ModuleItem) {
        tsp_syntax::visit::walk_module_item(self, item);
    }
}

impl FoldingVisitor<'_> {
    fn collect_type_match(&mut self, match_expr: &tsp_syntax::ast::TypeMatch) {
        self.out.push(FoldCandidate {
            span: match_expr.span,
            kind: None,
        });
        for arm in &match_expr.arms {
            self.out.push(FoldCandidate {
                span: arm.span,
                kind: None,
            });
            if let tsp_syntax::ast::TypeMatchArmBody::Block(block) = &arm.body {
                self.out.push(FoldCandidate {
                    span: block.span,
                    kind: None,
                });
                for item in &block.items {
                    match item {
                        tsp_syntax::ast::TypeMatchBlockItem::TypeAlias(alias) => {
                            self.out.push(FoldCandidate {
                                span: alias.span,
                                kind: None,
                            })
                        }
                        tsp_syntax::ast::TypeMatchBlockItem::Return(ret) => {
                            self.out.push(FoldCandidate {
                                span: ret.span,
                                kind: None,
                            })
                        }
                        tsp_syntax::ast::TypeMatchBlockItem::Match(inner) => {
                            self.collect_type_match(inner)
                        }
                        tsp_syntax::ast::TypeMatchBlockItem::Yield { span, .. } => {
                            self.out.push(FoldCandidate {
                                span: *span,
                                kind: None,
                            })
                        }
                    }
                }
            }
        }
    }
}
