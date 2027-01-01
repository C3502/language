//! Collects body-bearing declarations that may infer `@Inject(fn)` metadata.

use std::collections::HashMap;

use tsp_syntax::ast::{
    ClassMember, Declaration, InterfaceMember, ModuleItem, NamespaceItem, Statement, StmtKind,
};

use crate::NameAnalysis;

use super::{DeclarationInfo, ModuleId, Target};

pub(super) fn collect_declarations(analysis: &NameAnalysis) -> Vec<DeclarationInfo<'_>> {
    let mut out = Vec::new();
    for module in analysis.modules.iter() {
        if module.is_declaration_file {
            continue;
        }
        for item in &module.ast.items {
            match item {
                ModuleItem::Statement(statement) => {
                    collect_statement(analysis, module.id, statement, &mut out)
                }
                ModuleItem::Import(_) | ModuleItem::Export(_) | ModuleItem::ExportDefault(_) => {}
            }
        }
    }
    out
}

fn collect_statement<'a>(
    analysis: &'a NameAnalysis,
    module: ModuleId,
    statement: &'a Statement,
    out: &mut Vec<DeclarationInfo<'a>>,
) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    collect_declaration(analysis, module, statement.id, declaration, out);
}

fn collect_declaration<'a>(
    analysis: &'a NameAnalysis,
    module: ModuleId,
    node: tsp_syntax::ast::NodeId,
    declaration: &'a Declaration,
    out: &mut Vec<DeclarationInfo<'a>>,
) {
    match declaration {
        Declaration::Function(function) => {
            if let Some(body) = &function.body {
                let symbol = function
                    .name
                    .as_ref()
                    .and_then(|name| analysis.span_refs.get(&name.span).copied());
                if let Some(symbol) = symbol {
                    let overload_index = analysis
                        .symbols
                        .symbol(symbol)
                        .overloads
                        .iter()
                        .position(|candidate| *candidate == node)
                        .unwrap_or(0);
                    out.push(DeclarationInfo {
                        module,
                        annotations: &function.annotations,
                        params: &function.params,
                        body,
                        target: Target::Function {
                            symbol,
                            overload_index,
                        },
                    });
                }
            }
        }
        Declaration::Class(class) => {
            let Some(owner) = class
                .name
                .as_ref()
                .and_then(|name| analysis.span_refs.get(&name.span).copied())
            else {
                return;
            };
            let mut methods = HashMap::<String, usize>::new();
            let mut constructors = 0usize;
            for member in &class.members {
                match member {
                    ClassMember::Method {
                        name,
                        params,
                        body,
                        annotations,
                        ..
                    } => {
                        let index = methods.entry(name.name.clone()).or_default();
                        if let Some(body) = body {
                            out.push(DeclarationInfo {
                                module,
                                annotations,
                                params,
                                body,
                                target: Target::Method {
                                    owner,
                                    name: name.name.clone(),
                                    overload_index: *index,
                                },
                            });
                        }
                        *index += 1;
                    }
                    ClassMember::Constructor {
                        params,
                        body,
                        annotations,
                        ..
                    } => {
                        if let Some(body) = body {
                            out.push(DeclarationInfo {
                                module,
                                annotations,
                                params,
                                body,
                                target: Target::Constructor {
                                    owner,
                                    overload_index: constructors,
                                },
                            });
                        }
                        constructors += 1;
                    }
                    _ => {}
                }
            }
        }
        Declaration::Interface(interface) => {
            let owner = analysis.span_refs.get(&interface.name.span).copied();
            let Some(owner) = owner else {
                return;
            };
            let mut methods = HashMap::<String, usize>::new();
            for member in &interface.members {
                if let InterfaceMember::Method {
                    name,
                    params,
                    body,
                    annotations,
                    ..
                } = member
                {
                    let index = methods.entry(name.name.clone()).or_default();
                    if let Some(body) = body {
                        out.push(DeclarationInfo {
                            module,
                            annotations,
                            params,
                            body,
                            target: Target::Method {
                                owner,
                                name: name.name.clone(),
                                overload_index: *index,
                            },
                        });
                    }
                    *index += 1;
                }
            }
        }
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                if let NamespaceItem::Statement(statement) = item {
                    collect_statement(analysis, module, statement, out);
                }
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                collect_statement(analysis, module, statement, out);
            }
        }
        Declaration::Effect(_)
        | Declaration::Enum(_)
        | Declaration::TypeBlock(_)
        | Declaration::Annotation(_)
        | Declaration::Macro(_) => {}
    }
}
