//! Declaration and closure target collection for `@Throws` inference.

use std::collections::HashMap;

use tsp_diagnostics::Span;
use tsp_syntax::ast::NodeId;
use tsp_syntax::ast::{
    Annotation, ClassMember, Declaration, InterfaceMember, ModuleItem, NamespaceItem, Statement,
    StmtKind,
};

use crate::check::TypeCheckResult;
use crate::is_std_macro_annotation;
use crate::symbol::SymbolId;
use crate::ty::{Type, TypeWorld};
use crate::NameAnalysis;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThrowsTarget {
    Function {
        symbol: SymbolId,
        overload_index: usize,
    },
    Method {
        owner: SymbolId,
        name: String,
        overload_index: usize,
    },
    Constructor {
        owner: SymbolId,
        overload_index: usize,
    },
    Getter {
        owner: SymbolId,
        name: String,
    },
    Setter {
        owner: SymbolId,
        name: String,
    },
    Closure {
        span: Span,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct ThrowsTargetInfo {
    pub span: Span,
    pub target: ThrowsTarget,
    pub infer: bool,
    /// For constructors this also lists instance field initializer spans,
    /// whose synchronous throws are part of every construction path.
    pub extra_body_spans: Vec<Span>,
}

/// Collects declaration and closure targets that may participate in throws
/// inference. Bodyless declarations and `.d.tsp` modules are intentionally
/// excluded: omitting `@Throws` there continues to mean `never`.
pub(crate) fn collect_targets(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> Vec<ThrowsTargetInfo> {
    let mut out = Vec::new();
    for module in analysis.modules.iter() {
        if module.is_declaration_file {
            continue;
        }
        for item in &module.ast.items {
            if let ModuleItem::Statement(statement) = item {
                collect_statement(analysis, statement, &mut out);
            }
        }
    }
    // Every anonymous arrow / generator / trailing closure recorded by the
    // checker is an independent inferred callable contract.
    for (&span, &ty) in checked.closure_types.iter() {
        if matches!(
            world.arena.get(ty),
            Type::Callable(callable) if callable.is_async
        ) {
            continue;
        }
        if !out.iter().any(|target| target.span == span) {
            out.push(ThrowsTargetInfo {
                span,
                target: ThrowsTarget::Closure { span },
                infer: true,
                extra_body_spans: Vec::new(),
            });
        }
    }
    out
}

fn collect_statement(
    analysis: &NameAnalysis,
    statement: &Statement,
    out: &mut Vec<ThrowsTargetInfo>,
) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    collect_declaration(analysis, statement.id, declaration, out);
}

fn collect_declaration(
    analysis: &NameAnalysis,
    node: NodeId,
    declaration: &Declaration,
    out: &mut Vec<ThrowsTargetInfo>,
) {
    match declaration {
        Declaration::Function(function) => {
            if function.is_async {
                return;
            }
            let Some(_body) = &function.body else {
                return;
            };
            let Some(symbol) = function
                .name
                .as_ref()
                .and_then(|name| analysis.span_refs.get(&name.span).copied())
            else {
                return;
            };
            let overload_index = analysis
                .symbols
                .symbol(symbol)
                .overloads
                .iter()
                .position(|candidate| *candidate == node)
                .unwrap_or(0);
            out.push(ThrowsTargetInfo {
                span: function.span,
                target: ThrowsTarget::Function {
                    symbol,
                    overload_index,
                },
                infer: !has_throws_annotation(analysis, &function.annotations),
                extra_body_spans: Vec::new(),
            });
        }
        Declaration::Class(class) => {
            let Some(owner) = class
                .name
                .as_ref()
                .and_then(|name| analysis.span_refs.get(&name.span).copied())
            else {
                return;
            };
            let field_initializer_spans: Vec<Span> = class
                .members
                .iter()
                .filter_map(|member| match member {
                    ClassMember::Field {
                        default: Some(default),
                        is_static: false,
                        ..
                    } => Some(default.span),
                    _ => None,
                })
                .collect();
            let mut methods = HashMap::<String, usize>::new();
            let mut constructors = 0usize;
            for member in &class.members {
                match member {
                    ClassMember::Method {
                        name,
                        body,
                        annotations,
                        is_async,
                        span,
                        ..
                    } => {
                        let index = methods.entry(name.name.clone()).or_default();
                        if let Some(_body) = body {
                            if !*is_async {
                                out.push(ThrowsTargetInfo {
                                    span: *span,
                                    target: ThrowsTarget::Method {
                                        owner,
                                        name: name.name.clone(),
                                        overload_index: *index,
                                    },
                                    infer: !has_throws_annotation(analysis, annotations),
                                    extra_body_spans: Vec::new(),
                                });
                            }
                        }
                        *index += 1;
                    }
                    ClassMember::Constructor {
                        annotations,
                        body,
                        span,
                        ..
                    } => {
                        if body.is_some() {
                            out.push(ThrowsTargetInfo {
                                span: *span,
                                target: ThrowsTarget::Constructor {
                                    owner,
                                    overload_index: constructors,
                                },
                                infer: !has_throws_annotation(analysis, annotations),
                                extra_body_spans: field_initializer_spans.clone(),
                            });
                        }
                        constructors += 1;
                    }
                    ClassMember::Getter {
                        name,
                        annotations,
                        body: Some(_),
                        span,
                        ..
                    } => {
                        out.push(ThrowsTargetInfo {
                            span: *span,
                            target: ThrowsTarget::Getter {
                                owner,
                                name: name.name.clone(),
                            },
                            infer: !has_throws_annotation(analysis, annotations),
                            extra_body_spans: Vec::new(),
                        });
                    }
                    ClassMember::Setter {
                        name,
                        annotations,
                        body: Some(_),
                        span,
                        ..
                    } => {
                        out.push(ThrowsTargetInfo {
                            span: *span,
                            target: ThrowsTarget::Setter {
                                owner,
                                name: name.name.clone(),
                            },
                            infer: !has_throws_annotation(analysis, annotations),
                            extra_body_spans: Vec::new(),
                        });
                    }
                    _ => {}
                }
            }
            // A class without an explicit constructor still has an implicit
            // default constructor in the registry. Instance field
            // initializers run on that construction path too.
            if constructors == 0 && !field_initializer_spans.is_empty() {
                out.push(ThrowsTargetInfo {
                    span: class.span,
                    target: ThrowsTarget::Constructor {
                        owner,
                        overload_index: 0,
                    },
                    infer: true,
                    extra_body_spans: field_initializer_spans,
                });
            }
        }
        Declaration::Interface(interface) => {
            let Some(owner) = analysis.span_refs.get(&interface.name.span).copied() else {
                return;
            };
            let mut methods = HashMap::<String, usize>::new();
            for member in &interface.members {
                match member {
                    InterfaceMember::Method {
                        name,
                        body,
                        annotations,
                        span,
                        ..
                    } => {
                        let index = methods.entry(name.name.clone()).or_default();
                        if body.is_some() {
                            out.push(ThrowsTargetInfo {
                                span: *span,
                                target: ThrowsTarget::Method {
                                    owner,
                                    name: name.name.clone(),
                                    overload_index: *index,
                                },
                                infer: !has_throws_annotation(analysis, annotations),
                                extra_body_spans: Vec::new(),
                            });
                        }
                        *index += 1;
                    }
                    InterfaceMember::Getter {
                        name,
                        annotations,
                        body: Some(_),
                        span,
                        ..
                    } => {
                        out.push(ThrowsTargetInfo {
                            span: *span,
                            target: ThrowsTarget::Getter {
                                owner,
                                name: name.name.clone(),
                            },
                            infer: !has_throws_annotation(analysis, annotations),
                            extra_body_spans: Vec::new(),
                        });
                    }
                    InterfaceMember::Setter {
                        name,
                        annotations,
                        body: Some(_),
                        span,
                        ..
                    } => {
                        out.push(ThrowsTargetInfo {
                            span: *span,
                            target: ThrowsTarget::Setter {
                                owner,
                                name: name.name.clone(),
                            },
                            infer: !has_throws_annotation(analysis, annotations),
                            extra_body_spans: Vec::new(),
                        });
                    }
                    _ => {}
                }
            }
        }
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                if let NamespaceItem::Statement(statement) = item {
                    collect_statement(analysis, statement, out);
                }
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                collect_statement(analysis, statement, out);
            }
        }
        _ => {}
    }
}

/// Whether the declaration head spells out an explicit standard-library
/// `@Throws(...)` contract.
pub(crate) fn has_throws_annotation(analysis: &NameAnalysis, annotations: &[Annotation]) -> bool {
    annotations
        .iter()
        .any(|annotation| is_std_macro_annotation(analysis, annotation, "Throws"))
}
