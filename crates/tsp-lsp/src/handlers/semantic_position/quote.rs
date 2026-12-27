//! Editor-only syntax views of raw quote payloads. A quote can be authored
//! without any invocation (and can mention macro locals). Give the normal
//! parser, name resolver, and checker a lexical view without executing it.

use std::ops::Range;

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::{MemoryFs, SemanticModel};
use tsp_syntax::ast::{QuoteExpr, QuotePart};

use crate::handlers::ast_index::ModuleIndexCache;

pub(crate) struct QuotePreview {
    pub model: SemanticModel,
    path: String,
    /// Copies of raw payload fragments, sorted by their authored offsets.
    payloads: Vec<CopySpan>,
    /// All exact copies in the preview, sorted by preview offset, including
    /// the original document. Synthetic wrappers and holes have no mapping.
    copies: Vec<CopySpan>,
}

#[derive(Clone)]
struct CopySpan {
    authored: Range<u32>,
    projected_start: u32,
}

impl CopySpan {
    fn projected_end(&self) -> u32 {
        self.projected_start + (self.authored.end - self.authored.start)
    }
}

impl QuotePreview {
    pub fn build(raw: &SemanticModel, path: &str, cache: &ModuleIndexCache) -> Option<Self> {
        let module = raw.modules().module_by_path(path)?;
        let index = cache.get(module.source_id, &module.ast);
        let source = raw.sources().get(module.source_id).text();
        let mut insertions: Vec<_> = index
            .quotes
            .iter()
            .filter_map(|quote| preview_payload(source, quote))
            .collect();
        if insertions.is_empty() {
            return None;
        }
        insertions.sort_by_key(|insertion| insertion.offset);
        insertions.dedup_by_key(|insertion| insertion.offset);

        let mut result = String::with_capacity(source.len());
        let mut copies = Vec::new();
        let mut payloads = Vec::new();
        let mut cursor = 0;
        for insertion in insertions {
            copy_source(source, cursor..insertion.offset, &mut result, &mut copies);
            let start = result.len() as u32;
            result.push_str(&insertion.text);
            for mut copy in insertion.copies {
                copy.projected_start += start;
                copies.push(copy.clone());
                payloads.push(copy);
            }
            cursor = insertion.offset;
        }
        copy_source(
            source,
            cursor..source.len() as u32,
            &mut result,
            &mut copies,
        );
        payloads.sort_by_key(|copy| copy.authored.start);

        let mut fs = MemoryFs::new().with(path, result);
        for other in raw
            .modules()
            .iter()
            .filter(|other| !other.is_stdlib && other.path != path)
        {
            fs.add(&other.path, raw.sources().get(other.source_id).text());
        }
        let model = SemanticModel::analyze_project_with_target(path, &fs, raw.modules().target)
            .with_macro_body_types();
        Some(Self {
            model,
            path: path.to_owned(),
            payloads,
            copies,
        })
    }

    /// Only payload copies serve as an alternate query position. Original
    /// interpolations are always queried in the raw authoring snapshot.
    pub fn payload_offset(&self, offset: u32, authored: &Range<u32>) -> Option<u32> {
        let index = self
            .payloads
            .partition_point(|copy| copy.authored.end <= offset);
        let copy = self.payloads.get(index)?;
        (copy.authored.start <= authored.start
            && authored.end <= copy.authored.end
            && copy.authored.contains(&offset))
        .then(|| copy.projected_start + (offset - copy.authored.start))
    }

    pub fn authored_range(&self, path: &str, span: Span) -> Option<Range<u32>> {
        if path != self.path {
            return Some(span.start..span.end);
        }
        let index = self
            .copies
            .partition_point(|copy| copy.projected_end() <= span.start);
        let copy = self.copies.get(index)?;
        (copy.projected_start <= span.start && span.end <= copy.projected_end()).then(|| {
            let start = copy.authored.start + (span.start - copy.projected_start);
            start..start + span.len()
        })
    }
}

struct Insertion {
    offset: u32,
    text: String,
    copies: Vec<CopySpan>,
}

fn preview_payload(source: &str, quote: &QuoteExpr) -> Option<Insertion> {
    let offset = quote.span.end.checked_sub(1)?;
    if source.as_bytes().get(offset as usize) != Some(&b'}') {
        return None;
    }
    let mut payload = String::new();
    let mut copies = Vec::new();
    for part in &quote.parts {
        match part {
            QuotePart::Raw(span) => {
                // An unterminated quote can end on a raw `}`. Don't insert
                // an authoring wrapper midway through the raw payload.
                if span.end > offset {
                    return None;
                }
                copy_source(source, span.start..span.end, &mut payload, &mut copies);
            }
            QuotePart::Interpolation(interpolation) => {
                if interpolation.span.end > offset {
                    return None;
                }
                // Preserve adjacency (`${name}Suffix`) without pretending
                // we know the spelling or syntactic role of a splice.
                payload.push_str("__tsp_quote_hole");
            }
        }
    }
    if copies.is_empty() {
        return None;
    }

    // A payload has no declared grammar root. Probe statement, class, and
    // interface contexts with the real parser; keep its recovery AST while
    // the user is typing. Ties favor statements over member fragments.
    const WRAPPERS: &[(&str, &str)] = &[
        ("(() => {\n", "\n})"),
        ("(() => { class __tsp_quote_owner {\n", "\n} })"),
        ("(() => { interface __tsp_quote_owner {\n", "\n} })"),
    ];
    let mut best = None;
    for &(prefix, suffix) in WRAPPERS {
        let candidate = format!("{prefix}{payload}{suffix}");
        let errors = tsp_syntax::parse(SourceId(0), &candidate).diagnostics.len();
        if best.as_ref().is_none_or(|(count, _, _)| errors < *count) {
            best = Some((errors, prefix.len(), candidate));
        }
        if errors == 0 {
            break;
        }
    }
    let (_, prefix_len, candidate) = best?;
    // Add a non-invoked closure as an extra interpolation. The real quote
    // and its authored interpolations remain intact, as do macro-local
    // types and scopes around the quote. No projection ever reaches IR.
    let prefix = "\n${";
    let text = format!("{prefix}{candidate}}}\n");
    for copy in &mut copies {
        copy.projected_start += (prefix.len() + prefix_len) as u32;
    }
    Some(Insertion {
        offset,
        text,
        copies,
    })
}

fn copy_source(source: &str, range: Range<u32>, dest: &mut String, copies: &mut Vec<CopySpan>) {
    if !range.is_empty() {
        let projected_start = dest.len() as u32;
        dest.push_str(&source[range.start as usize..range.end as usize]);
        copies.push(CopySpan {
            authored: range,
            projected_start,
        });
    }
}
