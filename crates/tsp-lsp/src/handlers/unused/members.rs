use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{SourceId, Span};
use tsp_macro::{map_expanded_offset, ExpandedModel};
use tsp_sema::{ModuleId, SemanticModel, SymbolId};

use super::collect::non_usage_spans;
use super::{
    contains_self, Candidate, ExpandedFacts, ExpandedMemberUsage, ExpandedUsage, GroupKey, SpanKey,
};
use crate::handlers::ast_index::{ModuleIndex, ModuleIndexCache};
use crate::handlers::members::resolve_member_target;

pub(super) fn collect_raw_member_hits<'a>(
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

pub(super) fn collect_expanded_facts<'a>(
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

pub(super) fn evaluate_member_groups(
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
