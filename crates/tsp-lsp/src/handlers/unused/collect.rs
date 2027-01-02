use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Severity, SourceId, Span};
use tsp_macro::ExpandedModel;
use tsp_sema::module_graph::LoadedModule;
use tsp_sema::{InactiveRegion, ModuleId, SemanticModel, SymbolId};
use tsp_syntax::ast::SourceFile;
use tsp_syntax::ast::{
    Annotation, ArrowFnParams, Declaration, ExportKind, Expr, ExprKind, ImportDeclaration,
    ModuleItem, NamespaceItem, Statement, StmtKind,
};
use tsp_syntax::visit::{self, Visitor};

use super::decls::collect_candidate_declarations;
use super::exemptions::ExemptionInfo;
use super::imports::collect_import_candidates;
use super::members::{collect_expanded_facts, collect_raw_member_hits, evaluate_member_groups};
use super::{
    contains_self, is_in_inactive, raw_symbol_target, span_within, Candidate, ExpandedUsage,
    GroupKey, SpanKey, UnusedHint, Usage,
};
use crate::handlers::ast_index::{ModuleIndex, ModuleIndexCache};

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
pub(super) fn non_usage_spans(ast: &SourceFile, index: &ModuleIndex<'_>) -> HashSet<Span> {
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
