//! AST traversal entry point and module-level walking.

use std::collections::HashSet;

use tsp_syntax::ast::ModuleItem;

use super::{Analyzer, EffectNode, LexicalEnv};
use crate::symbol::SymbolId;

pub(super) fn analyze(
    analysis: &crate::NameAnalysis,
    world: &crate::ty::TypeWorld,
    checked: &crate::check::TypeCheckResult,
) -> super::EffectsResult {
    let mut analyzer = Analyzer::new(analysis, world, checked);
    for module in analysis.modules.iter() {
        if module.is_stdlib {
            continue;
        }
        let env = LexicalEnv::default();
        let mut locals = HashSet::new();
        analyzer.walk_module_items(&module.ast.items, module.id, &env, &mut locals);
    }
    analyzer.finish()
}

impl Analyzer<'_> {
    pub(super) fn walk_module_items(
        &mut self,
        items: &[ModuleItem],
        module: crate::ModuleId,
        env: &LexicalEnv,
        top_locals: &mut HashSet<SymbolId>,
    ) {
        let mut env = env.clone();
        let owner = EffectNode::Module(module);
        for item in items {
            match item {
                ModuleItem::Statement(statement) => {
                    self.walk_statement(
                        statement,
                        module,
                        &mut env,
                        top_locals,
                        Some(&owner),
                        false,
                        0,
                    );
                }
                ModuleItem::ExportDefault(default) => {
                    self.walk_expr(&default.expr, module, &env, Some(&owner), false, 0);
                }
                ModuleItem::Import(_) | ModuleItem::Export(_) => {}
            }
        }
    }
}
