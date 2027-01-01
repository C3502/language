//! Declaration indexing for call resolution and contract checking.

use crate::{module_graph::ModuleId, NameAnalysis};
use std::collections::HashMap;
use tsp_syntax::ast::{
    BlockStmt, ClassDeclaration, Declaration, FunctionDeclaration, InterfaceDeclaration,
    MacroDeclaration, ModuleItem, NamespaceItem, Statement, StmtKind,
};

/// Indexed declaration references used when resolving calls and contracts.
#[derive(Copy, Clone, Debug)]
pub(crate) enum DeclRef<'a> {
    Function(&'a FunctionDeclaration),
    Macro(&'a MacroDeclaration),
    Class(&'a ClassDeclaration),
    Interface(&'a InterfaceDeclaration),
    Effect(&'a tsp_syntax::ast::EffectDeclaration),
}

pub(super) fn build_decl_index(
    analysis: &NameAnalysis,
) -> HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'_>> {
    let mut out = HashMap::new();
    for module in analysis.modules.iter() {
        for item in &module.ast.items {
            if let ModuleItem::Statement(statement) = item {
                index_statement(statement, module.id, &mut out);
            }
        }
    }
    out
}

fn index_statement<'a>(
    statement: &'a Statement,
    module: ModuleId,
    out: &mut HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'a>>,
) {
    match &statement.kind {
        StmtKind::Block(block) => index_block(block, module, out),
        StmtKind::If(if_stmt) => {
            index_statement(&if_stmt.then_branch, module, out);
            if let Some(branch) = &if_stmt.else_branch {
                index_statement(branch, module, out);
            }
        }
        StmtKind::While(while_stmt) => index_statement(&while_stmt.body, module, out),
        StmtKind::DoWhile(do_while) => index_statement(&do_while.body, module, out),
        StmtKind::For(for_stmt) => index_statement(&for_stmt.body, module, out),
        StmtKind::ForIn(for_in) => index_statement(&for_in.body, module, out),
        StmtKind::ForOf(for_of) => index_statement(&for_of.body, module, out),
        StmtKind::Try(try_stmt) => {
            index_block(&try_stmt.body, module, out);
            for catch in &try_stmt.catches {
                index_block(&catch.body, module, out);
            }
            if let Some(finally) = &try_stmt.finally {
                index_block(finally, module, out);
            }
        }
        StmtKind::Decl(declaration) => index_declaration(declaration, statement.id, module, out),
        _ => {}
    }
}

fn index_block<'a>(
    block: &'a BlockStmt,
    module: ModuleId,
    out: &mut HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'a>>,
) {
    for statement in &block.statements {
        index_statement(statement, module, out);
    }
}

fn index_declaration<'a>(
    declaration: &'a Declaration,
    node: tsp_syntax::ast::NodeId,
    module: ModuleId,
    out: &mut HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'a>>,
) {
    match declaration {
        Declaration::Function(function) => {
            out.insert((module, node), DeclRef::Function(function));
            if let Some(body) = &function.body {
                index_block(body, module, out);
            }
        }
        Declaration::Class(class) => {
            out.insert((module, node), DeclRef::Class(class));
        }
        Declaration::Interface(interface) => {
            out.insert((module, node), DeclRef::Interface(interface));
        }
        Declaration::Effect(effect) => {
            out.insert((module, node), DeclRef::Effect(effect));
        }
        Declaration::Macro(macro_declaration) => {
            out.insert((module, node), DeclRef::Macro(macro_declaration));
        }
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                if let NamespaceItem::Statement(statement) = item {
                    index_statement(statement, module, out);
                }
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                index_statement(statement, module, out);
            }
        }
        Declaration::Enum(_) | Declaration::TypeBlock(_) | Declaration::Annotation(_) => {}
    }
}
