//! Parser implementation: quote type environment, quote categories and quote-shape matching.

use super::*;

#[derive(Clone, Default)]
pub(super) struct QuoteTypeEnvironment {
    pub(super) aliases: HashMap<String, TypeNode>,
    pub(super) imported_types: HashMap<String, String>,
    pub(super) namespace_imports: HashSet<String>,
}

impl QuoteTypeEnvironment {
    pub(super) fn from_source_file(source_file: &SourceFile) -> Self {
        let mut environment = Self::default();
        environment.collect_statements(&source_file.statements, "");
        environment
    }

    pub(super) fn collect_statements(&mut self, statements: &[Statement], prefix: &str) {
        for statement in statements {
            self.collect_statement(statement, prefix);
        }
    }

    pub(super) fn collect_statement(&mut self, statement: &Statement, prefix: &str) {
        match &statement.kind {
            StatementKind::Import(import) if import.source.value == "std/ast" => {
                if let Some(namespace) = &import.namespace_import {
                    self.namespace_imports.insert(namespace.name.clone());
                }
                for specifier in &import.named_imports {
                    let Some(imported) = specifier.imported.as_identifier() else {
                        continue;
                    };
                    let local = specifier
                        .local
                        .as_ref()
                        .map_or_else(|| imported.name.clone(), |local| local.name.clone());
                    self.imported_types
                        .entry(local)
                        .or_insert_with(|| imported.name.clone());
                }
            }
            StatementKind::TypeAlias(type_alias) => {
                if let Some(type_node) = type_alias.alias_type() {
                    self.aliases
                        .entry(qualify_type_name(prefix, &type_alias.name.name))
                        .or_insert_with(|| type_node.clone());
                }
            }
            StatementKind::Namespace(namespace) => {
                let namespace_name = entity_name_path(&namespace.name);
                let namespace_prefix = qualify_type_name(prefix, &namespace_name);
                self.collect_statements(&namespace.body, &namespace_prefix);
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    self.collect_statement(declaration, prefix);
                }
                _ => {}
            },
            StatementKind::DeclareGlobal(global) => {
                self.collect_statements(&global.body, prefix);
            }
            StatementKind::Function(function) => {
                self.collect_statements(&function.body.statements, prefix);
            }
            StatementKind::Macro(macro_declaration) => {
                self.collect_statements(&macro_declaration.body.statements, prefix);
            }
            StatementKind::Block(block) => {
                self.collect_statements(&block.statements, prefix);
            }
            StatementKind::If(if_statement) => {
                self.collect_statement(&if_statement.then_branch, prefix);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.collect_statement(else_branch, prefix);
                }
            }
            StatementKind::While(while_statement) => {
                self.collect_statement(&while_statement.body, prefix);
            }
            StatementKind::DoWhile(do_while) => {
                self.collect_statement(&do_while.body, prefix);
            }
            StatementKind::For(for_statement) => {
                self.collect_statement(&for_statement.body, prefix);
            }
            StatementKind::ForIn(for_in) => {
                self.collect_statement(&for_in.body, prefix);
            }
            StatementKind::ForOf(for_of) => {
                self.collect_statement(&for_of.body, prefix);
            }
            StatementKind::Try(try_statement) => {
                self.collect_statements(&try_statement.body.statements, prefix);
                for catch_clause in &try_statement.catch_clauses {
                    self.collect_statements(&catch_clause.body.statements, prefix);
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.collect_statements(&finally_body.statements, prefix);
                }
            }
            _ => {}
        }
    }

    pub(super) fn resolve(&self, type_node: &TypeNode) -> ResolvedQuoteType {
        self.resolve_inner(type_node, &mut HashSet::new())
    }

    pub(super) fn macro_target_category(
        &self,
        parameters: &[Parameter],
        type_parameters: &[TypeParameter],
    ) -> QuoteCategory {
        let Some(mut target) = parameters
            .first()
            .and_then(|param| param.type_node.as_ref())
        else {
            return QuoteCategory::Declaration;
        };
        for _ in type_parameters {
            let TypeNodeKind::Named { name, .. } = &target.kind else {
                break;
            };
            let Some(bound) = type_parameters
                .iter()
                .find(|parameter| parameter.name.name == name.name)
                .and_then(|parameter| parameter.constraint.as_ref())
            else {
                break;
            };
            target = bound;
        }
        match self.resolve(target).category {
            category @ (QuoteCategory::ClassMember
            | QuoteCategory::InterfaceMember
            | QuoteCategory::Parameter
            | QuoteCategory::Expression
            | QuoteCategory::TypeNode
            | QuoteCategory::Pattern
            | QuoteCategory::Identifier) => category,
            _ => QuoteCategory::Declaration,
        }
    }

    pub(super) fn resolve_inner(
        &self,
        type_node: &TypeNode,
        visiting: &mut HashSet<String>,
    ) -> ResolvedQuoteType {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if name.name == "Promise" && !arguments.is_empty() {
                    return self.resolve_inner(&arguments[0], visiting);
                }
                self.resolve_name(&name.name, visiting)
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let qualified = entity_name_path(name);
                if let Some(alias) = self.aliases.get(&qualified) {
                    return self.resolve_alias(&qualified, alias, visiting);
                }

                let Some(last) = name.segments.last() else {
                    return ResolvedQuoteType::generic();
                };
                if last.name == "Promise" && !arguments.is_empty() {
                    return self.resolve_inner(&arguments[0], visiting);
                }
                let Some(first) = name.segments.first() else {
                    return ResolvedQuoteType::generic();
                };
                if self.namespace_imports.contains(&first.name) {
                    return ResolvedQuoteType::from_name(last.name.clone());
                }
                ResolvedQuoteType::from_name(last.name.clone())
            }
            TypeNodeKind::Parenthesized(inner) => self.resolve_inner(inner, visiting),
            _ => ResolvedQuoteType::generic(),
        }
    }

    pub(super) fn resolve_name(
        &self,
        name: &str,
        visiting: &mut HashSet<String>,
    ) -> ResolvedQuoteType {
        if let Some(alias) = self.aliases.get(name) {
            return self.resolve_alias(name, alias, visiting);
        }

        let resolved = self
            .imported_types
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_owned());
        ResolvedQuoteType::from_name(resolved)
    }

    pub(super) fn resolve_alias(
        &self,
        name: &str,
        alias: &TypeNode,
        visiting: &mut HashSet<String>,
    ) -> ResolvedQuoteType {
        if !visiting.insert(name.to_owned()) {
            return ResolvedQuoteType::from_name(name.to_owned());
        }
        let resolved = self.resolve_inner(alias, visiting);
        visiting.remove(name);
        resolved
    }
}

#[derive(Clone, Debug)]
pub(super) struct ResolvedQuoteType {
    pub(super) category: QuoteCategory,
    pub(super) expected_name: Option<String>,
}

impl ResolvedQuoteType {
    pub(super) fn from_name(name: String) -> Self {
        Self {
            category: quote_category_for_name(&name),
            expected_name: Some(name),
        }
    }

    pub(super) fn generic() -> Self {
        Self {
            category: QuoteCategory::Generic,
            expected_name: None,
        }
    }
}

fn qualify_type_name(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

fn entity_name_path(name: &EntityName) -> String {
    let mut result = String::new();
    for (index, segment) in name.segments.iter().enumerate() {
        if index > 0 {
            result.push('.');
        }
        result.push_str(&segment.name);
    }
    result
}
