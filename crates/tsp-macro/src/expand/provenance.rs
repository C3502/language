//! Two independent mappings composed through the expansion fixed point:
//! invocation ranges for diagnostics, and exact quote bytes for navigation.

use std::collections::HashMap;

use tsp_diagnostics::{Diagnostic, SourceFile, SourceId, SourceMap, Span};
use tsp_sema::SemanticModel;

use super::rewrite::SourceEdit;
use super::{map_expanded_offset, ExpandedModel, ExpansionQuoteMapping, ExpansionSpanMapping};

pub(super) struct Provenance {
    spans: HashMap<String, Vec<ExpansionSpanMapping>>,
    quotes: HashMap<String, Vec<ExpansionQuoteMapping>>,
    raw_sources: SourceMap,
}

impl Provenance {
    pub(super) fn new(model: &SemanticModel) -> Self {
        let mut provenance = Self {
            spans: HashMap::new(),
            quotes: HashMap::new(),
            raw_sources: model.sources().clone(),
        };
        provenance.ensure_modules(model);
        provenance
    }

    pub(super) fn ensure_modules(&mut self, model: &SemanticModel) {
        for module in model.modules().iter().filter(|module| !module.is_stdlib) {
            self.spans.entry(module.path.clone()).or_insert_with(|| {
                identity_mappings(model.sources().get(module.source_id).text().len() as u32)
            });
        }
    }

    pub(super) fn finish(
        self,
        model: SemanticModel,
        diagnostics: Vec<Diagnostic>,
    ) -> ExpandedModel {
        ExpandedModel {
            model,
            diagnostics,
            span_mappings: self.spans,
            quote_mappings: self.quotes,
            raw_sources: self.raw_sources,
        }
    }

    /// Rewrites a newly produced expansion diagnostic from the current
    /// fixed-point text into the original authored source. Expansion
    /// diagnostics are kept in raw-source coordinates across every pass while
    /// final semantic diagnostics remain in expanded-source coordinates.
    pub(super) fn normalize_diagnostics(
        &mut self,
        model: &SemanticModel,
        diagnostics: &mut [Diagnostic],
    ) {
        for diagnostic in diagnostics {
            for label in &mut diagnostic.labels {
                let Some(source) = model.sources().try_get(label.span.source).cloned() else {
                    continue;
                };
                let path = source.path().to_owned();
                let raw_source = self.raw_source_id(&source);
                let (start, end) =
                    self.spans
                        .get(&path)
                        .map_or((label.span.start, label.span.end), |mappings| {
                            (
                                map_expanded_offset(mappings, label.span.start, false),
                                map_expanded_offset(mappings, label.span.end, true),
                            )
                        });
                label.span = Span::new(raw_source, start, end);
            }
        }
    }

    fn raw_source_id(&mut self, source: &SourceFile) -> SourceId {
        if let Some(existing) = self
            .raw_sources
            .files()
            .iter()
            .find(|file| file.path() == source.path())
        {
            return existing.id();
        }
        self.raw_sources
            .add_file(source.path().to_owned(), source.text().to_owned())
    }
}

fn identity_mappings(len: u32) -> Vec<ExpansionSpanMapping> {
    if len == 0 {
        return Vec::new();
    }
    vec![ExpansionSpanMapping {
        expanded_start: 0,
        expanded_end: len,
        origin_start: 0,
        origin_end: len,
        one_to_one: true,
    }]
}

fn push_mapping(mappings: &mut Vec<ExpansionSpanMapping>, mapping: ExpansionSpanMapping) {
    if mapping.expanded_start >= mapping.expanded_end {
        return;
    }
    if let Some(last) = mappings.last_mut() {
        let same_delta = last.expanded_start as i64 - last.origin_start as i64
            == mapping.expanded_start as i64 - mapping.origin_start as i64;
        if last.one_to_one
            && mapping.one_to_one
            && last.expanded_end == mapping.expanded_start
            && last.origin_end == mapping.origin_start
            && same_delta
        {
            last.expanded_end = mapping.expanded_end;
            last.origin_end = mapping.origin_end;
            return;
        }
    }
    mappings.push(mapping);
}

fn copy_unchanged_segment(
    old_text: &str,
    old_mappings: &[ExpansionSpanMapping],
    old_from: u32,
    old_to: u32,
    new_offset: u32,
    new_text: &mut String,
    new_mappings: &mut Vec<ExpansionSpanMapping>,
) {
    if old_from >= old_to {
        return;
    }
    new_text.push_str(&old_text[old_from as usize..old_to as usize]);
    if old_mappings.is_empty() {
        push_mapping(
            new_mappings,
            ExpansionSpanMapping {
                expanded_start: new_offset,
                expanded_end: new_offset + (old_to - old_from),
                origin_start: old_from,
                origin_end: old_to,
                one_to_one: true,
            },
        );
        return;
    }
    let mut offset = old_from;
    let mut index = old_mappings.partition_point(|mapping| mapping.expanded_end <= old_from);
    while offset < old_to {
        let Some(mapping) = old_mappings.get(index) else {
            push_mapping(
                new_mappings,
                ExpansionSpanMapping {
                    expanded_start: new_offset + (offset - old_from),
                    expanded_end: new_offset + (old_to - old_from),
                    origin_start: offset,
                    origin_end: old_to,
                    one_to_one: true,
                },
            );
            break;
        };
        if mapping.expanded_end <= offset {
            index += 1;
            continue;
        }
        let segment_end = mapping.expanded_end.min(old_to);
        let segment_len = segment_end - offset;
        let expanded_start = new_offset + (offset - old_from);
        let expanded_end = expanded_start + segment_len;
        if mapping.one_to_one
            && mapping.expanded_end - mapping.expanded_start
                == mapping.origin_end - mapping.origin_start
        {
            let origin_start = mapping.origin_start + (offset - mapping.expanded_start);
            push_mapping(
                new_mappings,
                ExpansionSpanMapping {
                    expanded_start,
                    expanded_end,
                    origin_start,
                    origin_end: origin_start + segment_len,
                    one_to_one: true,
                },
            );
        } else {
            push_mapping(
                new_mappings,
                ExpansionSpanMapping {
                    expanded_start,
                    expanded_end,
                    origin_start: mapping.origin_start,
                    origin_end: mapping.origin_end,
                    one_to_one: false,
                },
            );
        }
        offset = segment_end;
        index += 1;
    }
}

impl Provenance {
    pub(super) fn apply_edits(
        &mut self,
        model: &SemanticModel,
        files: &mut HashMap<String, String>,
        edits: &[SourceEdit],
    ) -> Result<(), String> {
        let mut grouped: HashMap<&str, Vec<&SourceEdit>> = HashMap::new();
        for edit in edits {
            grouped.entry(&edit.path).or_default().push(edit);
        }
        let mut rewritten = Vec::with_capacity(grouped.len());
        for (path, mut edits) in grouped {
            let text = files
                .get(path)
                .ok_or_else(|| format!("cannot rewrite unknown module `{path}`"))?;
            edits.sort_by_key(|edit| (edit.start, edit.end));
            let spans = self.spans.get(path).map_or(&[][..], Vec::as_slice);
            let quotes = self.quotes.get(path).map_or(&[][..], Vec::as_slice);
            let mut next = Rewrite::new(text, spans, quotes);
            for edit in edits {
                if edit.start > edit.end {
                    return Err(format!("invalid macro rewrite range in `{path}`"));
                }
                if edit.end as usize > text.len() || edit.start < next.cursor {
                    return Err(format!("overlapping macro rewrites in module `{path}`"));
                }
                if !text.is_char_boundary(edit.start as usize)
                    || !text.is_char_boundary(edit.end as usize)
                {
                    return Err(format!("macro rewrite split a UTF-8 character in `{path}`"));
                }
                next.copy_to(edit.start);
                let dest = next.text.len() as u32;
                next.replace(edit);
                self.compose_quote_origins(model, edit, dest, &mut next.quotes);
            }
            next.copy_to(text.len() as u32);
            rewritten.push((path, next.text, next.spans, next.quotes));
        }
        // Quote origins can refer to a different module. Read them all from
        // the previous iteration before publishing any new coordinate space.
        for (path, text, spans, quotes) in rewritten {
            files.insert(path.to_owned(), text);
            self.spans.insert(path.to_owned(), spans);
            if quotes.is_empty() {
                self.quotes.remove(path);
            } else {
                self.quotes.insert(path.to_owned(), quotes);
            }
        }
        Ok(())
    }

    fn compose_quote_origins(
        &self,
        model: &SemanticModel,
        edit: &SourceEdit,
        dest: u32,
        out: &mut Vec<ExpansionQuoteMapping>,
    ) {
        for origin in &edit.replacement.origins {
            let span = origin.span;
            let Some(source) = model.sources().try_get(span.source) else {
                continue;
            };
            // An AST value's text can be changed by the evaluator. Length
            // alone is not enough to establish an exact mapping.
            let original = source.text().get(span.start as usize..span.end as usize);
            let copied = edit
                .replacement
                .text
                .get(origin.offset as usize..(origin.offset + span.len()) as usize);
            if original.is_none() || copied != original {
                continue;
            }
            let path = source.path();
            let output = dest + origin.offset;
            let first = out.len();
            if let Some(quotes) = self.quotes.get(path) {
                copy_quote_segments(quotes, span.start, span.end, output, out);
            }
            if let Some(spans) = self.spans.get(path) {
                for entry in
                    &spans[spans.partition_point(|entry| entry.expanded_end <= span.start)..]
                {
                    if entry.expanded_start >= span.end {
                        break;
                    }
                    if !entry.one_to_one {
                        continue;
                    }
                    let from = span.start.max(entry.expanded_start);
                    let to = span.end.min(entry.expanded_end);
                    let start = entry.origin_start + (from - entry.expanded_start);
                    out.push(ExpansionQuoteMapping {
                        expanded_start: output + (from - span.start),
                        expanded_end: output + (to - span.start),
                        origin_path: path.to_owned(),
                        origin_start: start,
                        origin_end: start + (to - from),
                    });
                }
            }
            out[first..].sort_by_key(|mapping| mapping.expanded_start);
        }
    }
}

struct Rewrite<'a> {
    original: &'a str,
    old_spans: &'a [ExpansionSpanMapping],
    old_quotes: &'a [ExpansionQuoteMapping],
    cursor: u32,
    text: String,
    spans: Vec<ExpansionSpanMapping>,
    quotes: Vec<ExpansionQuoteMapping>,
}

impl<'a> Rewrite<'a> {
    fn new(
        original: &'a str,
        old_spans: &'a [ExpansionSpanMapping],
        old_quotes: &'a [ExpansionQuoteMapping],
    ) -> Self {
        Self {
            original,
            old_spans,
            old_quotes,
            cursor: 0,
            text: String::with_capacity(original.len()),
            spans: Vec::new(),
            quotes: Vec::new(),
        }
    }

    fn copy_to(&mut self, end: u32) {
        let dest = self.text.len() as u32;
        copy_unchanged_segment(
            self.original,
            self.old_spans,
            self.cursor,
            end,
            dest,
            &mut self.text,
            &mut self.spans,
        );
        copy_quote_segments(self.old_quotes, self.cursor, end, dest, &mut self.quotes);
        self.cursor = end;
    }

    fn replace(&mut self, edit: &SourceEdit) {
        let expanded_start = self.text.len() as u32;
        self.text.push_str(&edit.replacement.text);
        let start = map_expanded_offset(self.old_spans, edit.start, false);
        let end = map_expanded_offset(self.old_spans, edit.end, true);
        push_mapping(
            &mut self.spans,
            ExpansionSpanMapping {
                expanded_start,
                expanded_end: self.text.len() as u32,
                origin_start: start.min(end),
                origin_end: start.max(end),
                one_to_one: false,
            },
        );
        self.cursor = edit.end;
    }
}

fn copy_quote_segments(
    old: &[ExpansionQuoteMapping],
    start: u32,
    end: u32,
    dest: u32,
    out: &mut Vec<ExpansionQuoteMapping>,
) {
    if start >= end {
        return;
    }
    for entry in &old[old.partition_point(|entry| entry.expanded_end <= start)..] {
        if entry.expanded_start >= end {
            break;
        }
        let from = start.max(entry.expanded_start);
        let to = end.min(entry.expanded_end);
        let origin_start = entry.origin_start + (from - entry.expanded_start);
        out.push(ExpansionQuoteMapping {
            expanded_start: dest + (from - start),
            expanded_end: dest + (to - start),
            origin_path: entry.origin_path.clone(),
            origin_start,
            origin_end: origin_start + (to - from),
        });
    }
}
