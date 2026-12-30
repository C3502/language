//! Layer-2 declaration-file symbol mapping.
//!
//! `.d.tsp` modules are contracts only and are deliberately absent from
//! [`CoreProgram::modules`]. Consumers still reference declaration symbols
//! after type checking, so lowering translates those references to the
//! implementation symbols recorded in [`SemanticModel::implementation_links`].

use super::prelude::*;
use super::Lowerer;

impl Lowerer<'_> {
    pub(crate) fn index_implementation_links(&mut self) {
        let mut overload_spans: HashMap<(ModuleId, Span), usize> = HashMap::new();
        for module in self.model.modules().iter() {
            collect_function_overload_spans(
                module.id,
                &module.ast.items,
                &self.node_overloads,
                &mut overload_spans,
            );
        }

        for link in self.model.implementation_links() {
            self.implementation_symbols
                .entry(link.decl_symbol)
                .or_insert(link.target_symbol);
            let declaration_overload = overload_spans
                .get(&(link.decl_module, link.decl_span))
                .copied()
                .unwrap_or(0);
            let target_overload = overload_spans
                .get(&(link.target_module, link.target_span))
                .copied()
                .unwrap_or(declaration_overload);
            self.implementation_functions.insert(
                (link.decl_symbol, declaration_overload),
                (link.target_symbol, target_overload),
            );
        }

        let links: Vec<_> = self.model.implementation_links().to_vec();
        for link in links {
            let declaration = self.model.symbols().symbol(link.decl_symbol);
            let target = self.model.symbols().symbol(link.target_symbol);
            match (declaration.kind, target.kind) {
                (SymbolKind::Class, SymbolKind::Class) => {
                    self.index_member_methods(link.decl_symbol, link.target_symbol);
                }
                (SymbolKind::Interface, SymbolKind::Interface) => {
                    self.index_member_methods(link.decl_symbol, link.target_symbol);
                }
                _ => {}
            }
        }
    }

    /// Builds method-slot mappings from the nominal member signatures. Method
    /// overload indices are local to `(name, is_static)`, matching
    /// [`MethodKey`]. Signature rendering also handles differently named type
    /// parameters in otherwise compatible generic methods.
    fn index_member_methods(&mut self, declaration: SymbolId, target: SymbolId) {
        let declaration_members = self
            .model
            .registry()
            .class(declaration)
            .map(|info| &info.members)
            .or_else(|| {
                self.model
                    .registry()
                    .interface(declaration)
                    .map(|info| &info.members)
            })
            .cloned()
            .unwrap_or_default();
        let target_members = self
            .model
            .registry()
            .class(target)
            .map(|info| &info.members)
            .or_else(|| {
                self.model
                    .registry()
                    .interface(target)
                    .map(|info| &info.members)
            })
            .cloned()
            .unwrap_or_default();

        for (name, member) in declaration_members {
            for is_static in [false, true] {
                let source: Vec<_> = member
                    .overloads
                    .iter()
                    .filter(|overload| overload.is_static == is_static)
                    .collect();
                if source.is_empty() {
                    continue;
                }
                let candidates: Vec<_> = target_members
                    .get(&name)
                    .map(|target| {
                        target
                            .overloads
                            .iter()
                            .filter(|overload| overload.is_static == is_static)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                for (source_index, source_sig) in source.iter().enumerate() {
                    let display = self.model.display_type(source_sig.ty);
                    let target_index = candidates
                        .iter()
                        .enumerate()
                        .find(|(_, candidate)| {
                            candidate.is_generator == source_sig.is_generator
                                && self.model.display_type(candidate.ty) == display
                        })
                        .map(|(index, _)| index)
                        .or_else(|| (source_index < candidates.len()).then_some(source_index))
                        .unwrap_or(source_index);
                    self.implementation_methods.insert(
                        MethodKey {
                            owner: declaration,
                            name: name.clone(),
                            is_static,
                            overload_index: source_index,
                        },
                        MethodKey {
                            owner: target,
                            name: name.clone(),
                            is_static,
                            overload_index: target_index,
                        },
                    );
                }
            }
        }
    }

    /// Returns the implementation symbol for a declaration-file symbol.
    pub(crate) fn implementation_symbol(&self, symbol: SymbolId) -> SymbolId {
        self.implementation_symbols
            .get(&symbol)
            .copied()
            .unwrap_or(symbol)
    }

    /// Resolves a free function overload to its exact implementation overload.
    pub(crate) fn implementation_function_target(
        &self,
        symbol: SymbolId,
        overload_index: usize,
    ) -> (SymbolId, usize) {
        self.implementation_functions
            .get(&(symbol, overload_index))
            .copied()
            .unwrap_or_else(|| (self.implementation_symbol(symbol), overload_index))
    }

    /// Resolves a class constructor overload while retaining the declaration's
    /// constructor ordinal when the implementation has no explicit mapping.
    pub(crate) fn implementation_constructor_target(
        &self,
        symbol: SymbolId,
        overload_index: usize,
    ) -> (SymbolId, usize) {
        (self.implementation_symbol(symbol), overload_index)
    }

    /// Translates a method slot to the method slot owned by the implementation.
    pub(crate) fn implementation_method_key(&self, key: &MethodKey) -> MethodKey {
        let owner = self.implementation_symbol(key.owner);
        if owner == key.owner {
            return key.clone();
        }
        self.implementation_methods
            .get(key)
            .cloned()
            .unwrap_or(MethodKey {
                owner,
                ..key.clone()
            })
    }
}

fn collect_function_overload_spans(
    module: ModuleId,
    items: &[ModuleItem],
    node_overloads: &HashMap<(ModuleId, NodeId), (SymbolId, usize)>,
    out: &mut HashMap<(ModuleId, Span), usize>,
) {
    for item in items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        collect_function_overload_span(module, statement, node_overloads, out);
    }
}

fn collect_function_overload_span(
    module: ModuleId,
    statement: &Statement,
    node_overloads: &HashMap<(ModuleId, NodeId), (SymbolId, usize)>,
    out: &mut HashMap<(ModuleId, Span), usize>,
) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    match declaration.as_ref() {
        AstDeclaration::Function(function) => {
            let Some((_, index)) = node_overloads.get(&(module, statement.id)) else {
                return;
            };
            out.insert((module, function.span), *index);
            if let Some(name) = &function.name {
                out.insert((module, name.span), *index);
            }
        }
        AstDeclaration::Namespace(namespace) => {
            for item in &namespace.items {
                if let NamespaceItem::Statement(inner) = item {
                    collect_function_overload_span(module, inner, node_overloads, out);
                }
            }
        }
        _ => {}
    }
}
