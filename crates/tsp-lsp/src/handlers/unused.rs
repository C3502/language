//! Unused-symbol hints and canonical source-level candidates.
//!
//! Every candidate is checked against exact resolved symbol identities.  The
//! analysis consumes the current module's semantic facts and cached syntax
//! indexes only; no neighboring module is parsed or scanned.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};
use tsp_diagnostics::{Severity, SourceId, Span};
use tsp_macro::{map_expanded_offset, ExpandedModel};
use tsp_sema::module_graph::LoadedModule;
use tsp_sema::{InactiveRegion, ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::SourceFile;
use tsp_syntax::ast::{
    AccessModifier, Annotation, ArrowFnParams, ClassDeclaration, ClassMember, Declaration,
    EnumBody, ExportKind, Expr, ExprKind, ImportDeclaration, InterfaceMember, ModuleItem,
    NamespaceItem, Statement, StmtKind, VariableKind,
};
use tsp_syntax::visit::{self, Visitor};

use crate::handlers::ast_index::{binding_idents, DeclKind, ModuleIndex, ModuleIndexCache};
use crate::handlers::members::resolve_member_target;
use crate::position::LineIndex;

/// One canonical unused-symbol finding in raw-source coordinates.
#[derive(Clone, Debug)]
pub(crate) struct UnusedHint {
    pub(crate) code: &'static str,
    pub(crate) name: String,
    pub(crate) name_span: Span,
    pub(crate) message: String,
}

impl UnusedHint {
    /// Converts this finding to the LSP diagnostic representation.
    pub(crate) fn to_lsp(&self, line_index: &LineIndex, text: &str) -> Value {
        json!({
            "range": line_index.span_range(text, self.name_span).to_json(),
            "severity": 4,
            "tags": [1],
            "source": "tsp",
            "code": self.code,
            "message": self.message,
        })
    }
}

const CATEGORY_MEMBER_FIELD: u8 = 5;
const CATEGORY_MEMBER_METHOD: u8 = 6;
const CATEGORY_MEMBER_GETTER: u8 = 7;
const CATEGORY_MEMBER_SETTER: u8 = 8;

type GroupKey = (SymbolId, u8);

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct SpanKey {
    path: String,
    start: u32,
    end: u32,
}

#[derive(Clone)]
struct Candidate {
    code: &'static str,
    name: String,
    name_span: Span,
    message: String,
    full_span: Span,
    symbol: SymbolId,
    target: SpanKey,
    group: Option<GroupKey>,
    self_filter: bool,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Usage {
    span: Span,
    symbol: Option<SymbolId>,
    target: Option<SpanKey>,
    token: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct ExpandedUsage {
    raw_span: Span,
    target: SpanKey,
    token: String,
}

#[derive(Clone, Debug)]
struct ExpandedMemberUsage {
    raw_span: Span,
    target: Option<SpanKey>,
    token: String,
}

#[derive(Default)]
struct ExpandedFacts {
    symbols: Vec<ExpandedUsage>,
    members: Vec<ExpandedMemberUsage>,
}

/// Collects unused-symbol hints for `module`.
pub(crate) fn collect_unused_hints(
    model: &SemanticModel,
    expanded: Option<&ExpandedModel>,
    cache: &ModuleIndexCache,
    module: &LoadedModule,
    path: &str,
) -> Vec<UnusedHint> {
    if path.ends_with(".d.tsp")
        || module.is_declaration_file
        || has_syntax_errors(model, module.source_id)
    {
        return Vec::new();
    }
    if let Some(expanded) = expanded {
        if let Some(expanded_module) = expanded
            .model
            .modules()
            .iter()
            .find(|item| item.path == path)
        {
            if has_syntax_errors(&expanded.model, expanded_module.source_id) {
                return Vec::new();
            }
        }
    }

    let index = cache.get(module.source_id, &module.ast);
    let Some(raw_text) = model
        .sources()
        .try_get(module.source_id)
        .map(|source| source.text())
    else {
        return Vec::new();
    };

    let exemptions = ExemptionInfo::collect(model, cache, &module.ast);
    let ignored_spans = non_usage_spans(&module.ast, &index);
    let implicit_usage_names =
        collect_implicit_usage_names(&module.ast, raw_text, &module.inactive_regions);
    let mut candidates = Vec::new();
    collect_import_candidates(model, raw_text, &module.ast, &exemptions, &mut candidates);
    collect_candidate_declarations(
        model,
        raw_text,
        module,
        &index,
        &exemptions,
        &mut candidates,
    );

    candidates.retain(|candidate| {
        !is_in_inactive(candidate.name_span, &module.inactive_regions)
            && !exemptions
                .ambient_spans
                .iter()
                .any(|span| span_within(candidate.name_span, *span))
    });
    candidates.sort_by_key(|candidate| {
        (
            candidate.name_span.source.0,
            candidate.name_span.start,
            candidate.name_span.end,
            candidate.code,
            candidate.name.clone(),
        )
    });
    deduplicate_candidates(&mut candidates);

    let raw_usages = collect_raw_usages(model, module.id, &index, raw_text, &ignored_spans);
    let private_names: HashSet<&str> = candidates
        .iter()
        .filter(|candidate| candidate.code == "unused-member")
        .map(|candidate| candidate.name.as_str())
        .collect();
    let raw_member_hits = collect_raw_member_hits(
        model,
        cache,
        module.id,
        &index,
        private_names.iter().copied(),
    );
    let expanded_facts = expanded
        .map(|expanded| {
            collect_expanded_facts(
                expanded,
                cache,
                path,
                module.source_id,
                private_names.iter().copied(),
            )
        })
        .unwrap_or_default();

    let raw_by_symbol = index_spans_by_symbol_token(&raw_usages);
    let raw_by_target = index_spans_by_target_token(&raw_usages);
    let expanded_by_target = index_expanded_spans(&expanded_facts.symbols);
    let self_spans = self_spans_by_group(&candidates);
    let member_used = evaluate_member_groups(
        &candidates,
        &raw_member_hits,
        &expanded_facts.members,
        &self_spans,
    );

    let mut group_used: HashMap<GroupKey, bool> = HashMap::new();
    let mut emitted_groups: HashSet<GroupKey> = HashSet::new();
    let mut output = Vec::new();
    for candidate in &candidates {
        let spans: &[Span] = if candidate.self_filter {
            candidate
                .group
                .and_then(|group| self_spans.get(&group))
                .map(Vec::as_slice)
                .unwrap_or(&[])
        } else {
            &[]
        };
        let used = if let Some(group) = candidate.group {
            if candidate.code == "unused-member" {
                *member_used.get(&group).unwrap_or(&false)
            } else {
                *group_used.entry(group).or_insert_with(|| {
                    if implicit_usage_names.contains(&candidate.name) {
                        return true;
                    }
                    let symbol_key = (candidate.symbol, candidate.name.clone());
                    let target_key = (candidate.target.clone(), candidate.name.clone());
                    raw_by_symbol
                        .get(&symbol_key)
                        .is_some_and(|candidate_spans| has_use_outside(candidate_spans, spans))
                        || raw_by_target
                            .get(&target_key)
                            .is_some_and(|candidate_spans| has_use_outside(candidate_spans, spans))
                        || expanded_by_target
                            .get(&target_key)
                            .is_some_and(|candidate_spans| has_use_outside(candidate_spans, spans))
                })
            }
        } else {
            let symbol_key = (candidate.symbol, candidate.name.clone());
            let target_key = (candidate.target.clone(), candidate.name.clone());
            implicit_usage_names.contains(&candidate.name)
                || raw_by_symbol
                    .get(&symbol_key)
                    .is_some_and(|candidate_spans| has_use_outside(candidate_spans, &[]))
                || raw_by_target
                    .get(&target_key)
                    .is_some_and(|candidate_spans| has_use_outside(candidate_spans, &[]))
                || expanded_by_target
                    .get(&target_key)
                    .is_some_and(|candidate_spans| has_use_outside(candidate_spans, &[]))
        };
        if !used {
            if let Some(group) = candidate.group {
                if !emitted_groups.insert(group) {
                    continue;
                }
            }
            output.push(UnusedHint {
                code: candidate.code,
                name: candidate.name.clone(),
                name_span: candidate.name_span,
                message: candidate.message.clone(),
            });
        }
    }
    output.sort_by_key(|hint| {
        (
            hint.name_span.source.0,
            hint.name_span.start,
            hint.name_span.end,
            hint.code,
        )
    });
    output
}

fn candidate_name(raw_text: &str, span: Span, namespace: bool) -> Option<String> {
    let text = raw_text.get(span.start as usize..span.end as usize)?;
    if text.is_empty() || text.contains(char::is_whitespace) || (!namespace && text.contains('.')) {
        return None;
    }
    Some(text.to_string())
}

fn collect_candidate_declarations(
    model: &SemanticModel,
    raw_text: &str,
    module: &LoadedModule,
    index: &ModuleIndex<'_>,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    for entry in &index.decls {
        if is_in_inactive(entry.name_span, &module.inactive_regions) {
            continue;
        }
        match &entry.kind {
            DeclKind::Class(class) if class.name.is_none() => continue,
            DeclKind::Function(function) if function.name.is_none() => continue,
            _ => {}
        }
        let Some(name) = candidate_name(
            raw_text,
            entry.name_span,
            matches!(entry.kind, DeclKind::Namespace(_)),
        ) else {
            continue;
        };
        match &entry.kind {
            DeclKind::Class(_)
            | DeclKind::Interface(_)
            | DeclKind::Effect(_)
            | DeclKind::Enum(_)
            | DeclKind::TypeBlock(_)
            | DeclKind::Function(_)
            | DeclKind::Namespace(_)
            | DeclKind::Annotation(_)
            | DeclKind::Macro(_)
            | DeclKind::TypeAlias(_) => {
                if exemptions.exported_spans.contains(&entry.name_span)
                    || exemptions.macro_annotated_spans.contains(&entry.name_span)
                    || symbol_is_exported(model, entry.name_span)
                {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-declaration",
                    entry.name_span,
                    entry.full_span,
                    true,
                );
            }
            DeclKind::Variable { kind, .. } => {
                if *kind == VariableKind::Using
                    || is_underscore_name(&name)
                    || exemptions.exported_spans.contains(&entry.name_span)
                    || exemptions.macro_annotated_spans.contains(&entry.name_span)
                    || exemptions.provide_spans.contains(&entry.name_span)
                    || symbol_is_exported(model, entry.name_span)
                {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-variable",
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::Parameter { param } => {
                if is_underscore_name(&name)
                    || exemptions.parameters.contains(&param.span)
                    || param.access.is_some()
                    || param.is_readonly
                {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-parameter",
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::PatternBinding {
                is_catch_param,
                is_match_param,
                ..
            } => {
                if is_underscore_name(&name) || exemptions.parameters.contains(&entry.full_span) {
                    continue;
                }
                let code = if *is_catch_param || *is_match_param {
                    "unused-parameter"
                } else {
                    "unused-variable"
                };
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    code,
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::ResumeBinding => {
                if is_underscore_name(&name) || exemptions.parameters.contains(&entry.full_span) {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-parameter",
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::TypeParameter { .. } => {
                if is_underscore_name(&name) {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-type-parameter",
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::ClassMember { member, .. } => {
                let (access, category) = match member {
                    ClassMember::Field { access, .. } => (*access, CATEGORY_MEMBER_FIELD),
                    ClassMember::Method { access, .. } => (*access, CATEGORY_MEMBER_METHOD),
                    ClassMember::Getter { access, .. } => (*access, CATEGORY_MEMBER_GETTER),
                    ClassMember::Setter { access, .. } => (*access, CATEGORY_MEMBER_SETTER),
                    ClassMember::Constructor { .. } | ClassMember::StaticBlock { .. } => (None, 0),
                };
                if access != Some(AccessModifier::Private) || category == 0 {
                    continue;
                }
                let Some(symbol) = model.symbol_at_exact_span(entry.name_span) else {
                    continue;
                };
                out.push(Candidate {
                    code: "unused-member",
                    name: name.clone(),
                    name_span: entry.name_span,
                    message: format!("private member `{name}` is never used"),
                    full_span: entry.full_span,
                    symbol,
                    target: SpanKey {
                        path: module.path.clone(),
                        start: entry.name_span.start,
                        end: entry.name_span.end,
                    },
                    group: Some((symbol, category)),
                    self_filter: true,
                });
            }
            DeclKind::EnumMember { .. }
            | DeclKind::EffectOperation { .. }
            | DeclKind::InterfaceMember { .. } => {}
        }
    }

    // A shorthand arrow parameter (`x => x`) has no Parameter AST node and is
    // therefore not represented in the shared declaration index.
    let mut arrows = ArrowParameterCollector {
        model,
        raw_text,
        out,
    };
    arrows.visit_source_file(&module.ast);
}

fn add_symbol_candidate(
    model: &SemanticModel,
    raw_text: &str,
    out: &mut Vec<Candidate>,
    code: &'static str,
    name_span: Span,
    full_span: Span,
    self_filter: bool,
) {
    let Some(name) = candidate_name(raw_text, name_span, false) else {
        return;
    };
    let Some(symbol) = model.symbol_at_exact_span(name_span) else {
        return;
    };
    let Some(target) = raw_symbol_target(model, symbol) else {
        return;
    };
    let category = match code {
        "unused-declaration" => 1,
        "unused-variable" => 2,
        "unused-parameter" => 3,
        "unused-type-parameter" => 4,
        _ => return,
    };
    let message = match code {
        "unused-declaration" | "unused-variable" => {
            format!("`{name}` is declared but never used")
        }
        "unused-parameter" => format!("parameter `{name}` is never used"),
        "unused-type-parameter" => format!("type parameter `{name}` is never used"),
        _ => format!("`{name}` is never used"),
    };
    out.push(Candidate {
        code,
        name: name.clone(),
        name_span,
        message,
        full_span,
        symbol,
        target,
        group: Some((symbol, category)),
        self_filter,
    });
}

fn collect_import_candidates(
    model: &SemanticModel,
    raw_text: &str,
    ast: &SourceFile,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    collect_imports_from_module_items(model, raw_text, &ast.items, "", exemptions, out);
    collect_imports_from_namespaces(model, raw_text, &ast.items, "", exemptions, out);
}

fn collect_imports_from_namespaces(
    model: &SemanticModel,
    raw_text: &str,
    items: &[ModuleItem],
    namespace: &str,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    for item in items {
        if let ModuleItem::Statement(statement) = item {
            if let StmtKind::Decl(declaration) = &statement.kind {
                if let Declaration::Namespace(declaration) = declaration.as_ref() {
                    let namespace = joined_namespace(namespace, &declaration.name);
                    collect_imports_from_namespace_items(
                        model,
                        raw_text,
                        &declaration.items,
                        &namespace,
                        exemptions,
                        out,
                    );
                }
            }
        }
    }
}

fn collect_imports_from_namespace_items(
    model: &SemanticModel,
    raw_text: &str,
    items: &[NamespaceItem],
    namespace: &str,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    for item in items {
        match item {
            NamespaceItem::Import(declaration) => {
                collect_import_declaration(model, raw_text, declaration, namespace, exemptions, out)
            }
            NamespaceItem::Statement(statement) => {
                if let StmtKind::Decl(declaration) = &statement.kind {
                    if let Declaration::Namespace(declaration) = declaration.as_ref() {
                        let child = joined_namespace(namespace, &declaration.name);
                        collect_imports_from_namespace_items(
                            model,
                            raw_text,
                            &declaration.items,
                            &child,
                            exemptions,
                            out,
                        );
                    }
                }
            }
            NamespaceItem::Export(_) => {}
        }
    }
}

fn collect_imports_from_module_items(
    model: &SemanticModel,
    raw_text: &str,
    items: &[ModuleItem],
    namespace: &str,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    for item in items {
        if let ModuleItem::Import(declaration) = item {
            collect_import_declaration(model, raw_text, declaration, namespace, exemptions, out);
        }
    }
}

fn joined_namespace(prefix: &str, name: &tsp_syntax::ast::QualifiedName) -> String {
    let name = name
        .parts
        .iter()
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(".");
    if prefix.is_empty() {
        name
    } else if name.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix}.{name}")
    }
}

fn collect_import_declaration(
    model: &SemanticModel,
    raw_text: &str,
    declaration: &ImportDeclaration,
    namespace: &str,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    let Some(clause) = &declaration.clause else {
        return;
    };
    let is_reexported = |name: &str| {
        exemptions
            .local_export_names
            .get(namespace)
            .is_some_and(|names| names.contains(name))
    };
    let mut add_binding = |span: Span| {
        let Some(name) = raw_text.get(span.start as usize..span.end as usize) else {
            return;
        };
        if name.is_empty() || is_reexported(name) {
            return;
        }
        let Some(symbol) = model.symbol_at_exact_span(span) else {
            return;
        };
        let Some(target) = raw_symbol_target(model, symbol) else {
            return;
        };
        out.push(Candidate {
            code: "unused-import",
            name: name.to_string(),
            name_span: span,
            message: format!("`{name}` is imported but never used"),
            full_span: declaration.span,
            symbol,
            target,
            group: None,
            self_filter: false,
        });
    };
    if let Some(default) = &clause.default {
        add_binding(default.span);
    }
    if let Some(namespace) = &clause.namespace {
        add_binding(namespace.span);
    }
    if let Some(named) = &clause.named {
        for specifier in named {
            let local = specifier.alias.as_ref().unwrap_or(&specifier.name);
            add_binding(local.span);
        }
    }
}

fn raw_symbol_target(model: &SemanticModel, symbol: SymbolId) -> Option<SpanKey> {
    let info = model.symbols().symbol(symbol);
    let module = model.modules().module(info.module);
    Some(SpanKey {
        path: module.path.clone(),
        start: info.decl_span.start,
        end: info.decl_span.end,
    })
}

fn symbol_is_exported(model: &SemanticModel, span: Span) -> bool {
    model
        .symbol_at_exact_span(span)
        .is_some_and(|symbol| model.symbols().symbol(symbol).is_exported)
}

fn is_underscore_name(name: &str) -> bool {
    name == "_" || name.starts_with('_')
}

fn deduplicate_candidates(candidates: &mut Vec<Candidate>) {
    let mut seen: HashSet<(Span, &'static str)> = HashSet::new();
    candidates.retain(|candidate| seen.insert((candidate.name_span, candidate.code)));
}

fn self_spans_by_group(candidates: &[Candidate]) -> HashMap<GroupKey, Vec<Span>> {
    let mut spans: HashMap<GroupKey, Vec<Span>> = HashMap::new();
    for candidate in candidates {
        if let Some(group) = candidate.group {
            spans.entry(group).or_default().push(candidate.full_span);
        }
    }
    spans
}

fn contains_self(span: &Span, self_spans: &[Span]) -> bool {
    self_spans.iter().any(|full| span_within(*span, *full))
}

fn span_within(inner: Span, outer: Span) -> bool {
    inner.source == outer.source && inner.start >= outer.start && inner.end <= outer.end
}

fn is_in_inactive(span: Span, regions: &[tsp_sema::InactiveRegion]) -> bool {
    regions.iter().any(|region| span_within(span, region.span))
}

fn has_syntax_errors(model: &SemanticModel, source: SourceId) -> bool {
    model.diagnostics().iter().any(|diagnostic| {
        diagnostic.severity == Severity::Error
            && diagnostic.code.as_deref().is_some_and(is_syntax_code)
            && (diagnostic.labels.is_empty()
                || diagnostic
                    .labels
                    .iter()
                    .any(|label| label.span.source == source))
    })
}

fn is_syntax_code(code: &str) -> bool {
    code.strip_prefix('E').is_some_and(|digits| {
        digits.starts_with('1') && digits.len() == 4 && digits.chars().all(|ch| ch.is_ascii_digit())
    })
}

/// Spans which are declarations or syntactic binding sites rather than uses.
fn non_usage_spans(ast: &SourceFile, index: &ModuleIndex<'_>) -> HashSet<Span> {
    let mut spans: HashSet<Span> = index.decls.iter().map(|entry| entry.name_span).collect();
    let mut collector = NonUsageCollector { spans: &mut spans };
    collector.visit_source_file(ast);
    spans
}

struct NonUsageCollector<'a> {
    spans: &'a mut HashSet<Span>,
}

impl<'a> Visitor<'a> for NonUsageCollector<'_> {
    fn visit_module_item(&mut self, node: &'a ModuleItem) {
        match node {
            ModuleItem::Import(declaration) => collect_import_spans(declaration, self.spans),
            ModuleItem::Export(declaration) => collect_export_spans(&declaration.kind, self.spans),
            ModuleItem::ExportDefault(_) => {}
            ModuleItem::Statement(statement) => {
                collect_namespace_declaration_spans(statement, self.spans)
            }
        }
        visit::walk_module_item(self, node);
    }

    fn visit_namespace_item(&mut self, node: &'a NamespaceItem) {
        match node {
            NamespaceItem::Import(declaration) => collect_import_spans(declaration, self.spans),
            NamespaceItem::Export(declaration) => {
                collect_export_spans(&declaration.kind, self.spans)
            }
            NamespaceItem::Statement(statement) => {
                collect_namespace_declaration_spans(statement, self.spans)
            }
        }
        visit::walk_namespace_item(self, node);
    }

    fn visit_expr(&mut self, node: &'a Expr) {
        if let ExprKind::ArrowFunction(arrow) = &node.kind {
            if let ArrowFnParams::Ident(ident) = &arrow.params {
                self.spans.insert(ident.span);
            }
        }
        visit::walk_expr(self, node);
    }
}

fn collect_namespace_declaration_spans(statement: &Statement, spans: &mut HashSet<Span>) {
    if let StmtKind::Decl(declaration) = &statement.kind {
        if let Declaration::Namespace(namespace) = declaration.as_ref() {
            for part in &namespace.name.parts {
                spans.insert(part.span);
            }
        }
    }
}

fn collect_import_spans(declaration: &ImportDeclaration, spans: &mut HashSet<Span>) {
    let Some(clause) = &declaration.clause else {
        return;
    };
    if let Some(default) = &clause.default {
        spans.insert(default.span);
    }
    if let Some(namespace) = &clause.namespace {
        spans.insert(namespace.span);
    }
    if let Some(named) = &clause.named {
        for specifier in named {
            spans.insert(specifier.name.span);
            if let Some(alias) = &specifier.alias {
                spans.insert(alias.span);
            }
        }
    }
}

fn collect_export_spans(kind: &ExportKind, spans: &mut HashSet<Span>) {
    match kind {
        ExportKind::Named(specifiers, source) => {
            for specifier in specifiers {
                if source.is_some() {
                    spans.insert(specifier.name.span);
                }
                if let Some(alias) = &specifier.alias {
                    spans.insert(alias.span);
                }
            }
        }
        ExportKind::All(Some(alias), _) => {
            spans.insert(alias.span);
        }
        ExportKind::All(None, _) => {}
    }
}

/// Identifier tokens that are referenced without producing a resolved value
/// reference site: annotation arguments (`@Name(arg)`), the annotations of
/// conditionally inactive declarations removed from the filtered AST, and raw
/// `quote { ... }` macro templates.
///
/// Annotation arguments are resolved by the checker but are not part of the
/// value reference sites used for usage accounting, and quote templates are
/// only resolved once expanded. Matching them by token name keeps
/// `@Platform(PlatformTarget.MacOS)`, `@Throws(MyError)`, and identifier
/// references inside uninvoked quotes from being falsely reported as unused.
fn collect_implicit_usage_names(
    ast: &SourceFile,
    raw_text: &str,
    inactive_regions: &[InactiveRegion],
) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut collector = ImplicitUsageCollector {
        text: raw_text,
        names: &mut names,
    };
    collector.visit_source_file(ast);
    for region in inactive_regions {
        let start = region.span.start as usize;
        let end = (region.span.end as usize).min(raw_text.len());
        if start >= end || !raw_text.is_char_boundary(start) || !raw_text.is_char_boundary(end) {
            continue;
        }
        collect_leading_annotation_names(&raw_text[start..end], &mut names);
    }
    names
}

struct ImplicitUsageCollector<'a> {
    text: &'a str,
    names: &'a mut HashSet<String>,
}

impl ImplicitUsageCollector<'_> {
    fn collect_span(&mut self, span: Span) {
        let start = span.start as usize;
        let end = (span.end as usize).min(self.text.len());
        if start < end && self.text.is_char_boundary(start) && self.text.is_char_boundary(end) {
            collect_identifier_tokens(&self.text[start..end], self.names);
        }
    }
}

impl<'a> Visitor<'a> for ImplicitUsageCollector<'_> {
    fn visit_decorator(&mut self, node: &'a Annotation) {
        self.collect_span(node.span);
        visit::walk_decorator(self, node);
    }

    fn visit_expr(&mut self, node: &'a Expr) {
        if let ExprKind::Quote(quote) = &node.kind {
            for part in &quote.parts {
                if let tsp_syntax::ast::QuotePart::Raw(span) = part {
                    self.collect_span(*span);
                }
            }
        }
        visit::walk_expr(self, node);
    }
}

/// Collects identifier tokens from the consecutive `@Annotation(...)` headers
/// at the start of an inactive region's span.
fn collect_leading_annotation_names(text: &str, names: &mut HashSet<String>) {
    let bytes = text.as_bytes();
    let mut index = 0;
    loop {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'@' {
            break;
        }
        index += 1;
        while index < bytes.len() {
            let byte = bytes[index];
            if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.' {
                index += 1;
            } else {
                break;
            }
        }
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index < bytes.len() && bytes[index] == b'(' {
            let mut depth = 0usize;
            while index < bytes.len() {
                match bytes[index] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            index += 1;
                            break;
                        }
                    }
                    b'"' | b'\'' => {
                        let quote = bytes[index];
                        index += 1;
                        while index < bytes.len() && bytes[index] != quote {
                            if bytes[index] == b'\\' {
                                index += 1;
                            }
                            index += 1;
                        }
                    }
                    _ => {}
                }
                index += 1;
            }
        } else {
            break;
        }
    }
    let end = index.min(text.len());
    if text.is_char_boundary(end) {
        collect_identifier_tokens(&text[..end], names);
    }
}

fn collect_identifier_tokens(text: &str, names: &mut HashSet<String>) {
    let mut chars = text.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if ch == '_' || ch.is_alphanumeric() {
            let mut end = start + ch.len_utf8();
            while let Some(&(next, next_ch)) = chars.peek() {
                if next_ch == '_' || next_ch.is_alphanumeric() {
                    end = next + next_ch.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            names.insert(text[start..end].to_string());
        }
    }
}

fn collect_raw_usages(
    model: &SemanticModel,
    module: ModuleId,
    index: &ModuleIndex<'_>,
    text: &str,
    ignored: &HashSet<Span>,
) -> Vec<Usage> {
    let source = model.modules().module(module).source_id;
    let analysis = model.analysis();
    let mut usages = HashSet::new();
    let mut targets: HashMap<SymbolId, Option<SpanKey>> = HashMap::new();
    let mut add_usage = |span: Span, symbol: Option<SymbolId>| {
        if span.source != source || ignored.contains(&span) {
            return;
        }
        let Some(token) = text.get(span.start as usize..span.end as usize) else {
            return;
        };
        let target = symbol.and_then(|symbol| {
            targets
                .entry(symbol)
                .or_insert_with(|| raw_symbol_target(model, symbol))
                .clone()
        });
        usages.insert(Usage {
            span,
            symbol,
            target,
            token: token.trim().to_string(),
        });
    };
    for (span, symbol) in &analysis.span_refs {
        add_usage(*span, Some(*symbol));
    }
    for site in &index.ref_sites {
        let key = (module, site.node);
        let symbol = analysis
            .value_refs
            .get(&key)
            .or_else(|| analysis.type_refs.get(&key))
            .copied();
        add_usage(site.span, symbol);
    }
    usages.into_iter().collect()
}

fn index_spans_by_symbol_token(usages: &[Usage]) -> HashMap<(SymbolId, String), Vec<Span>> {
    let mut index: HashMap<(SymbolId, String), Vec<Span>> = HashMap::new();
    for usage in usages {
        if let Some(symbol) = usage.symbol {
            index
                .entry((symbol, usage.token.clone()))
                .or_default()
                .push(usage.span);
        }
    }
    index
}

fn index_spans_by_target_token(usages: &[Usage]) -> HashMap<(SpanKey, String), Vec<Span>> {
    let mut index: HashMap<(SpanKey, String), Vec<Span>> = HashMap::new();
    for usage in usages {
        if let Some(target) = &usage.target {
            index
                .entry((target.clone(), usage.token.clone()))
                .or_default()
                .push(usage.span);
        }
    }
    index
}

fn index_expanded_spans(usages: &[ExpandedUsage]) -> HashMap<(SpanKey, String), Vec<Span>> {
    let mut index: HashMap<(SpanKey, String), Vec<Span>> = HashMap::new();
    for usage in usages {
        index
            .entry((usage.target.clone(), usage.token.clone()))
            .or_default()
            .push(usage.raw_span);
    }
    index
}

fn has_use_outside(usages: &[Span], self_spans: &[Span]) -> bool {
    usages.iter().any(|usage| !contains_self(usage, self_spans))
}

fn collect_raw_member_hits<'a>(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    module: ModuleId,
    index: &ModuleIndex<'_>,
    names: impl Iterator<Item = &'a str>,
) -> Vec<(Span, Option<Span>, String)> {
    let names: HashSet<&str> = names.collect();
    let mut hits = Vec::new();
    for site in &index.members {
        if !names.contains(site.property.name.as_str()) {
            continue;
        }
        let target = resolve_member_target(model, cache, index, module, site.property.span.start)
            .map(|target| target.name_span);
        hits.push((site.property.span, target, site.property.name.clone()));
    }
    for site in &index.pattern_members {
        if !names.contains(site.member.name.as_str()) {
            continue;
        }
        let target = resolve_member_target(model, cache, index, module, site.member.span.start)
            .map(|target| target.name_span);
        hits.push((site.member.span, target, site.member.name.clone()));
    }
    hits
}

fn collect_expanded_facts<'a>(
    expanded: &ExpandedModel,
    cache: &ModuleIndexCache,
    path: &str,
    raw_source_id: SourceId,
    private_names: impl Iterator<Item = &'a str> + Clone,
) -> ExpandedFacts {
    let Some(module) = expanded
        .model
        .modules()
        .iter()
        .find(|module| module.path == path)
    else {
        return ExpandedFacts::default();
    };
    let Some(source) = expanded.model.sources().try_get(module.source_id) else {
        return ExpandedFacts::default();
    };
    let text = source.text();
    let index = cache.get(module.source_id, &module.ast);
    let ignored = non_usage_spans(&module.ast, &index);
    let mappings = expanded.span_mappings_for(path);
    let analysis = expanded.model.analysis();
    let mut symbol_usages = HashSet::new();

    let mut add_symbol_usage = |span: Span, symbol: Option<SymbolId>| {
        let Some(symbol) = symbol else {
            return;
        };
        if span.source != module.source_id || ignored.contains(&span) {
            return;
        }
        let Some(token) = text.get(span.start as usize..span.end as usize) else {
            return;
        };
        let Some(target) = expanded_symbol_target(&expanded.model, expanded, symbol) else {
            return;
        };
        let (start, end) = map_span_to_raw(mappings, span);
        symbol_usages.insert(ExpandedUsage {
            raw_span: Span::new(raw_source_id, start, end),
            target,
            token: token.trim().to_string(),
        });
    };

    for (span, symbol) in &analysis.span_refs {
        add_symbol_usage(*span, Some(*symbol));
    }
    for site in &index.ref_sites {
        let key = (module.id, site.node);
        let symbol = analysis
            .value_refs
            .get(&key)
            .or_else(|| analysis.type_refs.get(&key))
            .copied();
        add_symbol_usage(site.span, symbol);
    }

    let names: HashSet<&str> = private_names.collect();
    let mut member_usages = Vec::new();
    let mut add_member_site = |span: Span, name: &str| {
        if !names.contains(name) {
            return;
        }
        let (start, end) = map_span_to_raw(mappings, span);
        let raw_span = Span::new(raw_source_id, start, end);
        let target = resolve_member_target(&expanded.model, cache, &index, module.id, span.start)
            .and_then(|target| {
                let source = expanded.model.sources().try_get(target.source_id)?;
                let mappings = expanded.span_mappings_for(source.path());
                let (start, end) = map_span_to_raw(mappings, target.name_span);
                Some(SpanKey {
                    path: source.path().to_string(),
                    start,
                    end,
                })
            });
        member_usages.push(ExpandedMemberUsage {
            raw_span,
            target,
            token: name.to_string(),
        });
    };
    for site in &index.members {
        add_member_site(site.property.span, &site.property.name);
    }
    for site in &index.pattern_members {
        add_member_site(site.member.span, &site.member.name);
    }

    ExpandedFacts {
        symbols: symbol_usages.into_iter().collect(),
        members: member_usages,
    }
}

fn expanded_symbol_target(
    expanded_model: &SemanticModel,
    expanded: &ExpandedModel,
    symbol: SymbolId,
) -> Option<SpanKey> {
    let info = expanded_model.symbols().symbol(symbol);
    let module = expanded_model.modules().module(info.module);
    let mappings = expanded.span_mappings_for(&module.path);
    let (start, end) = map_span_to_raw(mappings, info.decl_span);
    Some(SpanKey {
        path: module.path.clone(),
        start,
        end,
    })
}

fn map_span_to_raw(mappings: &[tsp_macro::ExpansionSpanMapping], span: Span) -> (u32, u32) {
    let start = map_expanded_offset(mappings, span.start, false);
    let end = map_expanded_offset(mappings, span.end, true).max(start);
    (start, end)
}

fn evaluate_member_groups(
    candidates: &[Candidate],
    raw_hits: &[(Span, Option<Span>, String)],
    expanded_hits: &[ExpandedMemberUsage],
    self_spans: &HashMap<GroupKey, Vec<Span>>,
) -> HashMap<GroupKey, bool> {
    let mut groups: HashMap<GroupKey, Vec<&Candidate>> = HashMap::new();
    for candidate in candidates {
        if candidate.code == "unused-member" {
            if let Some(group) = candidate.group {
                groups.entry(group).or_default().push(candidate);
            }
        }
    }
    let mut result = HashMap::new();
    for (group, members) in groups {
        let spans = if members.iter().any(|member| member.self_filter) {
            self_spans.get(&group).map(Vec::as_slice).unwrap_or(&[])
        } else {
            &[]
        };
        let target_spans: HashSet<Span> = members.iter().map(|member| member.name_span).collect();
        let raw_used = raw_hits.iter().any(|(site, target, token)| {
            if contains_self(site, spans) || !members.iter().any(|member| member.name == *token) {
                return false;
            }
            match target {
                Some(target) => target_spans.contains(target),
                None => true,
            }
        });
        let expanded_used = expanded_hits.iter().any(|hit| {
            if contains_self(&hit.raw_span, spans)
                || !members.iter().any(|member| member.name == hit.token)
            {
                return false;
            }
            match &hit.target {
                Some(target) => members.iter().any(|member| member.target == *target),
                None => true,
            }
        });
        result.insert(group, raw_used || expanded_used);
    }
    result
}

struct ExemptionInfo {
    ambient_spans: Vec<Span>,
    exported_spans: HashSet<Span>,
    local_export_names: HashMap<String, HashSet<String>>,
    macro_annotated_spans: HashSet<Span>,
    provide_spans: HashSet<Span>,
    parameters: HashSet<Span>,
}

impl ExemptionInfo {
    fn collect(model: &SemanticModel, cache: &ModuleIndexCache, ast: &SourceFile) -> Self {
        let mut exported = ScopeExportedCollector {
            model,
            ambient_spans: Vec::new(),
            exported_spans: HashSet::new(),
            local_export_names: HashMap::new(),
        };
        exported.collect_module_items(&ast.items, "", false);
        let provide = ProvideSpans::collect(model, ast);
        let parameters = ParamExemptions::collect(model, cache, ast);
        let macro_annotated = MacroAnnotatedSpans::collect(model, ast);
        Self {
            ambient_spans: exported.ambient_spans,
            exported_spans: exported.exported_spans,
            local_export_names: exported.local_export_names,
            macro_annotated_spans: macro_annotated.spans,
            provide_spans: provide.spans,
            parameters: parameters.parameters,
        }
    }
}

/// Declarations annotated with a user-defined macro are consumed by macro
/// expansion; the macro may rewrite or emit references that plain name
/// resolution cannot see, so they are never treated as dead declarations.
struct MacroAnnotatedSpans {
    spans: HashSet<Span>,
}

impl MacroAnnotatedSpans {
    fn collect(model: &SemanticModel, ast: &SourceFile) -> Self {
        let mut collector = MacroAnnotatedCollector {
            model,
            spans: HashSet::new(),
        };
        collector.visit_source_file(ast);
        Self {
            spans: collector.spans,
        }
    }
}

struct MacroAnnotatedCollector<'a> {
    model: &'a SemanticModel,
    spans: HashSet<Span>,
}

impl<'a> Visitor<'a> for MacroAnnotatedCollector<'_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if has_user_macro_annotation(self.model, &node.annotations) {
            match &node.kind {
                StmtKind::Variable(variable) => {
                    self.spans.extend(
                        binding_idents(&variable.pattern)
                            .into_iter()
                            .map(|ident| ident.span),
                    );
                }
                StmtKind::TypeAlias(alias) => {
                    self.spans.insert(alias.name.span);
                }
                _ => {}
            }
        }
        visit::walk_statement(self, node);
    }

    fn visit_declaration(&mut self, node: &'a Declaration) {
        let (annotations, name_span): (&[Annotation], Option<Span>) = match node {
            Declaration::Class(item) => (&item.annotations, item.name.as_ref().map(|n| n.span)),
            Declaration::Function(item) => (&item.annotations, item.name.as_ref().map(|n| n.span)),
            Declaration::Interface(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Effect(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Enum(item) => (&item.annotations, Some(item.name.span)),
            Declaration::TypeBlock(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Annotation(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Macro(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Namespace(item) => (
                &item.annotations,
                item.name.parts.first().map(|part| part.span),
            ),
            Declaration::DeclareGlobal(_) => (&[], None),
        };
        if let Some(span) = name_span {
            if has_user_macro_annotation(self.model, annotations) {
                self.spans.insert(span);
            }
        }
        visit::walk_declaration(self, node);
    }
}

fn has_user_macro_annotation(model: &SemanticModel, annotations: &[Annotation]) -> bool {
    let analysis = model.analysis();
    annotations.iter().any(|annotation| {
        let Some(symbol) = analysis.span_refs.get(&annotation.name.span).copied() else {
            return false;
        };
        let info = analysis.symbols.symbol(symbol);
        info.kind == SymbolKind::Macro && !analysis.modules.module(info.module).is_stdlib
    })
}

struct ScopeExportedCollector<'a> {
    model: &'a SemanticModel,
    ambient_spans: Vec<Span>,
    exported_spans: HashSet<Span>,
    local_export_names: HashMap<String, HashSet<String>>,
}

impl ScopeExportedCollector<'_> {
    fn collect_module_items(&mut self, items: &[ModuleItem], namespace: &str, exported: bool) {
        for item in items {
            match item {
                ModuleItem::Import(_) => {}
                ModuleItem::Export(declaration) => {
                    self.collect_export(&declaration.kind, namespace);
                }
                ModuleItem::ExportDefault(_) => {}
                ModuleItem::Statement(statement) => {
                    self.collect_statement(statement, namespace, exported, false);
                }
            }
        }
    }

    fn collect_namespace_items(
        &mut self,
        items: &[NamespaceItem],
        namespace: &str,
        exported: bool,
        ambient: bool,
    ) {
        for item in items {
            match item {
                NamespaceItem::Import(_) => {}
                NamespaceItem::Export(declaration) => {
                    self.collect_export(&declaration.kind, namespace);
                }
                NamespaceItem::Statement(statement) => {
                    self.collect_statement(statement, namespace, exported, ambient);
                }
            }
        }
    }

    fn collect_export(&mut self, kind: &ExportKind, namespace: &str) {
        if let ExportKind::Named(specifiers, None) = kind {
            let names = self
                .local_export_names
                .entry(namespace.to_string())
                .or_default();
            for specifier in specifiers {
                names.insert(specifier.name.name.clone());
            }
        }
    }

    fn collect_statement(
        &mut self,
        statement: &Statement,
        namespace: &str,
        exported_context: bool,
        ambient: bool,
    ) {
        match &statement.kind {
            StmtKind::Decl(declaration) => {
                self.collect_declaration(declaration, namespace, exported_context, ambient);
            }
            StmtKind::TypeAlias(alias) => {
                if ambient || exported_context || alias.is_export {
                    self.exported_spans.insert(alias.name.span);
                }
            }
            StmtKind::Variable(variable) => {
                if ambient || exported_context || variable.is_export {
                    self.exported_spans.extend(
                        binding_idents(&variable.pattern)
                            .into_iter()
                            .map(|ident| ident.span),
                    );
                }
            }
            StmtKind::Block(block) => {
                for statement in &block.statements {
                    self.collect_statement(statement, namespace, false, ambient);
                }
            }
            StmtKind::If(if_stmt) => {
                self.collect_statement(&if_stmt.then_branch, namespace, false, ambient);
                if let Some(else_branch) = &if_stmt.else_branch {
                    self.collect_statement(else_branch, namespace, false, ambient);
                }
            }
            StmtKind::While(while_stmt) => {
                self.collect_statement(&while_stmt.body, namespace, false, ambient);
            }
            StmtKind::DoWhile(do_while) => {
                self.collect_statement(&do_while.body, namespace, false, ambient);
            }
            StmtKind::For(for_stmt) => {
                self.collect_statement(&for_stmt.body, namespace, false, ambient);
            }
            StmtKind::ForIn(for_in) => {
                self.collect_statement(&for_in.body, namespace, false, ambient);
            }
            StmtKind::ForOf(for_of) => {
                self.collect_statement(&for_of.body, namespace, false, ambient);
            }
            StmtKind::Try(try_stmt) => {
                for statement in &try_stmt.body.statements {
                    self.collect_statement(statement, namespace, false, ambient);
                }
                for catch in &try_stmt.catches {
                    for statement in &catch.body.statements {
                        self.collect_statement(statement, namespace, false, ambient);
                    }
                }
                if let Some(finally) = &try_stmt.finally {
                    for statement in &finally.statements {
                        self.collect_statement(statement, namespace, false, ambient);
                    }
                }
            }
            _ => {}
        }
    }

    fn collect_declaration(
        &mut self,
        declaration: &Declaration,
        namespace: &str,
        exported_context: bool,
        ambient: bool,
    ) {
        match declaration {
            Declaration::Namespace(item) => {
                let own_exported = ambient
                    || item.is_export
                    || item
                        .name
                        .parts
                        .first()
                        .is_some_and(|part| symbol_is_exported(self.model, part.span));
                if own_exported {
                    if let Some(first) = item.name.parts.first() {
                        self.exported_spans.insert(first.span);
                    }
                }
                let child = joined_namespace(namespace, &item.name);
                self.collect_namespace_items(&item.items, &child, false, ambient);
            }
            Declaration::DeclareGlobal(global) => {
                self.ambient_spans.push(global.span);
            }
            Declaration::Class(item) => {
                if ambient
                    || exported_context
                    || item.export != tsp_syntax::ast::ExportModifier::None
                {
                    if let Some(name) = &item.name {
                        self.exported_spans.insert(name.span);
                    }
                }
            }
            Declaration::Function(item) => {
                if ambient
                    || exported_context
                    || item.export != tsp_syntax::ast::ExportModifier::None
                {
                    if let Some(name) = &item.name {
                        self.exported_spans.insert(name.span);
                    }
                }
            }
            Declaration::Interface(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::Effect(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::Enum(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::TypeBlock(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::Annotation(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::Macro(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
        }
    }
}

struct ProvideSpans {
    spans: HashSet<Span>,
}

impl ProvideSpans {
    fn collect(model: &SemanticModel, ast: &SourceFile) -> Self {
        let mut collector = ProvideCollector {
            model,
            spans: HashSet::new(),
        };
        collector.visit_source_file(ast);
        Self {
            spans: collector.spans,
        }
    }
}

struct ProvideCollector<'a> {
    model: &'a SemanticModel,
    spans: HashSet<Span>,
}

impl<'a> Visitor<'a> for ProvideCollector<'_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if let StmtKind::Variable(variable) = &node.kind {
            if node
                .annotations
                .iter()
                .any(|annotation| self.model.is_std_macro_annotation(annotation, "Provide"))
            {
                self.spans.extend(
                    binding_idents(&variable.pattern)
                        .into_iter()
                        .map(|ident| ident.span),
                );
            }
        }
        visit::walk_statement(self, node);
    }
}

struct ParamExemptions {
    parameters: HashSet<Span>,
}

impl ParamExemptions {
    fn collect(model: &SemanticModel, cache: &ModuleIndexCache, ast: &SourceFile) -> Self {
        let mut collector = ParamExemptionCollector {
            model,
            cache,
            parameters: HashSet::new(),
        };
        collector.visit_source_file(ast);
        Self {
            parameters: collector.parameters,
        }
    }
}

struct ParamExemptionCollector<'a> {
    model: &'a SemanticModel,
    cache: &'a ModuleIndexCache,
    parameters: HashSet<Span>,
}

impl ParamExemptionCollector<'_> {
    fn exempt_params(&mut self, params: &[tsp_syntax::ast::Parameter]) {
        self.parameters
            .extend(params.iter().map(|parameter| parameter.span));
    }

    fn exempt_class(&mut self, class: &ClassDeclaration, members: &[ClassMember]) {
        let overrides = class_override_names(self.model, self.cache, class);
        for member in members {
            match member {
                ClassMember::Method {
                    name,
                    params,
                    body,
                    is_abstract,
                    ..
                } => {
                    if body.is_none() || *is_abstract || overrides.contains(name.name.as_str()) {
                        self.exempt_params(params);
                    }
                }
                ClassMember::Setter {
                    name,
                    param,
                    body,
                    is_abstract,
                    ..
                } => {
                    if body.is_none() || *is_abstract || overrides.contains(name.name.as_str()) {
                        self.parameters.insert(param.span);
                    }
                }
                ClassMember::Constructor { params, body, .. } => {
                    if body.is_none() {
                        self.exempt_params(params);
                    } else {
                        for param in params {
                            if param.access.is_some() || param.is_readonly {
                                self.parameters.insert(param.span);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl<'a> Visitor<'a> for ParamExemptionCollector<'_> {
    fn visit_declaration(&mut self, node: &'a Declaration) {
        match node {
            Declaration::Function(function) if function.body.is_none() => {
                self.exempt_params(&function.params);
            }
            Declaration::Macro(macro_decl) if macro_decl.body.is_none() => {
                self.exempt_params(&macro_decl.params);
            }
            Declaration::Interface(interface) => {
                for member in &interface.members {
                    match member {
                        InterfaceMember::Method { params, body, .. } => {
                            if body.is_none() {
                                self.exempt_params(params);
                            }
                        }
                        InterfaceMember::Setter { param, body, .. } => {
                            if body.is_none() {
                                self.parameters.insert(param.span);
                            }
                        }
                        InterfaceMember::CallSignature { params, .. }
                        | InterfaceMember::ConstructSignature { params, .. } => {
                            self.exempt_params(params);
                        }
                        _ => {}
                    }
                }
            }
            Declaration::Effect(effect) => {
                for operation in &effect.operations {
                    self.exempt_params(&operation.params);
                }
            }
            Declaration::Enum(enumeration) => {
                if let EnumBody::Tagged(members) = &enumeration.body {
                    for member in members {
                        self.exempt_params(&member.params);
                    }
                }
            }
            Declaration::Annotation(annotation) => {
                if let Some(params) = &annotation.constructor_params {
                    self.exempt_params(params);
                }
            }
            Declaration::Class(class) => self.exempt_class(class, &class.members),
            _ => {}
        }
        visit::walk_declaration(self, node);
    }
}

fn class_override_names(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    class: &ClassDeclaration,
) -> HashSet<String> {
    let mut names = HashSet::new();
    let Some(class_name) = &class.name else {
        return names;
    };
    let Some(class_symbol) = model.symbol_at_exact_span(class_name.span) else {
        return names;
    };
    for ancestor in model.nominal_hierarchy(class_symbol).into_iter().skip(1) {
        let info = model.symbols().symbol(ancestor);
        let Some(module) = model
            .modules()
            .iter()
            .find(|module| module.id == info.module)
        else {
            continue;
        };
        let index = cache.get(module.source_id, &module.ast);
        let Some(entry) = index.decl_by_span(info.decl_span) else {
            continue;
        };
        match entry.kind {
            DeclKind::Class(class) => {
                for member in &class.members {
                    match member {
                        ClassMember::Method { name, .. } | ClassMember::Setter { name, .. } => {
                            names.insert(name.name.clone());
                        }
                        _ => {}
                    }
                }
            }
            DeclKind::Interface(interface) => {
                for member in &interface.members {
                    match member {
                        InterfaceMember::Method { name, .. }
                        | InterfaceMember::Setter { name, .. } => {
                            names.insert(name.name.clone());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    names
}

struct ArrowParameterCollector<'a> {
    model: &'a SemanticModel,
    raw_text: &'a str,
    out: &'a mut Vec<Candidate>,
}

impl<'a> Visitor<'a> for ArrowParameterCollector<'_> {
    fn visit_expr(&mut self, node: &'a Expr) {
        if let ExprKind::ArrowFunction(arrow) = &node.kind {
            if let ArrowFnParams::Ident(ident) = &arrow.params {
                let name = ident.name.as_str();
                if !name.is_empty() && !is_underscore_name(name) {
                    add_symbol_candidate(
                        self.model,
                        self.raw_text,
                        self.out,
                        "unused-parameter",
                        ident.span,
                        arrow.span,
                        false,
                    );
                }
            }
        }
        visit::walk_expr(self, node);
    }
}

/// Builds unused-symbol hints for a request-scoped workspace URI.
pub(crate) fn collect_unused_hints_for_workspace(
    workspace: &mut crate::workspace::Workspace,
    uri: &str,
) -> Vec<UnusedHint> {
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return Vec::new();
    };
    let cache = workspace.index_cache(uri);
    let Some((model, expanded)) = workspace.analysis_with_expanded(uri) else {
        return Vec::new();
    };
    let Some(module) = model.modules().iter().find(|module| module.path == path) else {
        return Vec::new();
    };
    collect_unused_hints(model, expanded, &cache, module, &path)
}
