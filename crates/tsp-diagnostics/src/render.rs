//! Plain-text rendering of diagnostics in a compact rustc-like style.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::{Diagnostic, Label, SourceFile, SourceId, SourceMap};

/// Renders a single diagnostic.
pub fn render_diagnostic(diag: &Diagnostic, sources: &SourceMap) -> String {
    let mut out = String::new();
    let _ = write!(out, "{}", diag.severity.as_str());
    if let Some(code) = diag.code.as_deref() {
        let _ = write!(out, "[{code}]");
    }
    let _ = writeln!(out, ": {}", diag.message);

    let resolved: Vec<ResolvedLabel<'_>> = diag
        .labels
        .iter()
        .filter_map(|label| resolve_label(label, sources))
        .collect();

    let width = if resolved.is_empty() {
        1
    } else {
        resolved
            .iter()
            .map(|label| label.end_line.max(label.start_line) + 1)
            .max()
            .unwrap_or(1)
            .to_string()
            .len()
    };

    if !resolved.is_empty() {
        let primary = resolved
            .iter()
            .find(|label| label.is_primary)
            .unwrap_or(&resolved[0]);
        let gutter = " ".repeat(width);
        let _ = writeln!(
            out,
            "{gutter}--> {}:{}:{}",
            primary.source.path(),
            primary.start_line + 1,
            primary.start_col + 1
        );
        let _ = writeln!(out, "{gutter} |");

        for snippet in build_snippets(&resolved) {
            match snippet {
                Snippet::SingleLine {
                    source,
                    line,
                    labels,
                } => {
                    let Some(source) = sources.try_get(source) else {
                        continue;
                    };
                    let line_text = source.line_text(line);
                    let line_len = line_text.chars().count();
                    let _ = writeln!(out, "{:>width$} | {line_text}", line + 1);

                    for index in labels {
                        let label = &resolved[index];
                        let start = label.start_col.min(line_len);
                        let len = label.end_col.saturating_sub(label.start_col).max(1);
                        let marker = if label.is_primary { '^' } else { '-' };
                        push_marker(
                            &mut out,
                            &gutter,
                            marker_prefix(line_text, start),
                            len,
                            marker,
                            label.message,
                        );
                    }
                }
                Snippet::MultiLine(index) => {
                    let label = &resolved[index];
                    let marker = if label.is_primary { '^' } else { '-' };

                    let start_text = label.source.line_text(label.start_line);
                    let start_len = start_text.chars().count();
                    let _ = writeln!(out, "{:>width$} | {start_text}", label.start_line + 1);
                    let start = label.start_col.min(start_len);
                    let start_len = start_len.saturating_sub(start).max(1);
                    push_marker(
                        &mut out,
                        &gutter,
                        marker_prefix(start_text, start),
                        start_len,
                        marker,
                        label.message,
                    );

                    if label.end_line > label.start_line + 1 {
                        let _ = writeln!(out, "{gutter} | ...");
                    }

                    let end_text = label.source.line_text(label.end_line);
                    let end_len = end_text.chars().count();
                    let _ = writeln!(out, "{:>width$} | {end_text}", label.end_line + 1);
                    let end_carets = label.end_col.min(end_len).max(1);
                    push_marker(&mut out, &gutter, String::new(), end_carets, marker, None);
                }
            }
        }
    }

    let note_indent = " ".repeat(width + 1);
    for note in &diag.notes {
        let _ = writeln!(out, "{note_indent}= note: {note}");
    }

    out
}

/// Renders all diagnostics separated by a blank line.
pub fn render_all(diags: &[Diagnostic], sources: &SourceMap) -> String {
    let mut out = String::new();
    for (index, diag) in diags.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&render_diagnostic(diag, sources));
    }
    out
}

struct ResolvedLabel<'a> {
    source: &'a SourceFile,
    start_line: usize,
    start_col: usize,
    end_line: usize,
    end_col: usize,
    is_primary: bool,
    message: Option<&'a str>,
}

fn resolve_label<'a>(label: &'a Label, sources: &'a SourceMap) -> Option<ResolvedLabel<'a>> {
    let source = sources.try_get(label.span.source)?;
    let start = source.line_col(label.span.start);
    let start_line = start.line as usize - 1;
    let start_col = start.column as usize - 1;

    let (end_line, end_col) = if label.span.is_empty() {
        (start_line, start_col)
    } else {
        let last = source.line_col(label.span.end.saturating_sub(1));
        let line = last.line as usize - 1;
        let line_len = source.line_text(line).chars().count();
        let last_col = last.column as usize - 1;
        (line, (last_col + 1).min(line_len))
    };

    Some(ResolvedLabel {
        source,
        start_line,
        start_col,
        end_line,
        end_col,
        is_primary: label.is_primary,
        message: label.message.as_deref(),
    })
}

enum Snippet {
    SingleLine {
        source: SourceId,
        line: usize,
        labels: Vec<usize>,
    },
    MultiLine(usize),
}

fn build_snippets(resolved: &[ResolvedLabel<'_>]) -> Vec<Snippet> {
    let mut snippets = Vec::new();
    let mut single_line_indices: HashMap<(SourceId, usize), usize> = HashMap::new();
    for (index, label) in resolved.iter().enumerate() {
        if label.start_line == label.end_line {
            let key = (label.source.id(), label.start_line);
            if let Some(&snippet_index) = single_line_indices.get(&key) {
                if let Snippet::SingleLine { labels, .. } = &mut snippets[snippet_index] {
                    labels.push(index);
                }
            } else {
                single_line_indices.insert(key, snippets.len());
                snippets.push(Snippet::SingleLine {
                    source: label.source.id(),
                    line: label.start_line,
                    labels: vec![index],
                });
            }
        } else {
            snippets.push(Snippet::MultiLine(index));
        }
    }
    snippets
}

fn push_marker(
    out: &mut String,
    gutter: &str,
    prefix: String,
    len: usize,
    marker: char,
    message: Option<&str>,
) {
    let mut line = String::new();
    line.push_str(&prefix);
    for _ in 0..len {
        line.push(marker);
    }
    if let Some(message) = message {
        if !message.is_empty() {
            line.push(' ');
            line.push_str(message);
        }
    }
    let _ = writeln!(out, "{gutter} | {line}");
}

fn marker_prefix(line_text: &str, chars: usize) -> String {
    line_text
        .chars()
        .take(chars)
        .map(|character| if character == '\t' { '\t' } else { ' ' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Label, Severity, Span};

    fn setup(path: &str, text: &str) -> (SourceMap, SourceId) {
        let mut sources = SourceMap::new();
        let id = sources.add_file(path, text);
        (sources, id)
    }

    #[test]
    fn renders_single_line_like_rustc() {
        let (sources, id) = setup("example.tsp", "let y = 1;\nconst x = ;\n");
        let start = "let y = 1;\nconst ".len() as u32;
        let diag = Diagnostic::error("unexpected token")
            .with_code("E0001")
            .with_primary(Span::new(id, start, start + 1), "expected expression")
            .with_note("trailing commas are not allowed");

        let expected = "\
error[E0001]: unexpected token
 --> example.tsp:2:7
  |
2 | const x = ;
  |       ^ expected expression
  = note: trailing commas are not allowed
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn single_line_span_covers_all_characters() {
        let (sources, id) = setup("f.tsp", "let foo = 1;\n");
        let diag = Diagnostic::error("unused").with_primary(Span::new(id, 4, 7), "unused");

        let expected = "\
error: unused
 --> f.tsp:1:5
  |
1 | let foo = 1;
  |     ^^^ unused
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn utf8_columns_are_measured_in_characters() {
        let (sources, id) = setup("utf8.tsp", "let 名字 = 1;\n");
        let diag = Diagnostic::error("bad name").with_primary(Span::new(id, 4, 10), "bad name");

        let expected = "\
error: bad name
 --> utf8.tsp:1:5
  |
1 | let 名字 = 1;
  |     ^^ bad name
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn empty_span_draws_at_least_one_caret() {
        let (sources, id) = setup("empty.tsp", "abc\n");
        let diag = Diagnostic::error("here").with_primary(Span::empty(id, 1), "here");

        let expected = "\
error: here
 --> empty.tsp:1:2
  |
1 | abc
  |  ^ here
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn multi_line_span_renders_both_boundaries() {
        let (sources, id) = setup("multi.tsp", "first line\nsecond line\nthird line\n");
        let diag =
            Diagnostic::error("multi-line").with_primary(Span::new(id, 6, 28), "multi-line span");

        let expected = "\
error: multi-line
 --> multi.tsp:1:7
  |
1 | first line
  |       ^^^^ multi-line span
  | ...
3 | third line
  | ^^^^^
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn adjacent_multi_line_span_has_no_ellipsis() {
        let (sources, id) = setup("adj.tsp", "aa\nbb\n");
        let diag = Diagnostic::error("across").with_primary(Span::new(id, 1, 5), "across");

        let expected = "\
error: across
 --> adj.tsp:1:2
  |
1 | aa
  |  ^ across
2 | bb
  | ^^
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn span_ending_at_newline_stays_on_one_line() {
        let (sources, id) = setup("eol.tsp", "first line\nsecond\n");
        let diag = Diagnostic::error("eol").with_primary(Span::new(id, 6, 11), "to end");

        let expected = "\
error: eol
 --> eol.tsp:1:7
  |
1 | first line
  |       ^^^^ to end
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn renders_secondary_labels_and_notes() {
        let (sources, id) = setup("sec.tsp", "let a = 1;\nlet b = 2;\n");
        let diag = Diagnostic::error("mismatch")
            .with_primary(Span::new(id, 4, 5), "primary")
            .with_secondary(Span::new(id, 15, 16), "secondary")
            .with_note("see above");

        let expected = "\
error: mismatch
 --> sec.tsp:1:5
  |
1 | let a = 1;
  |     ^ primary
2 | let b = 2;
  |     - secondary
  = note: see above
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn labels_on_the_same_line_share_one_snippet() {
        let (sources, id) = setup("same.tsp", "let a = 1;\n");
        let diag = Diagnostic::error("two")
            .with_primary(Span::new(id, 4, 5), "first")
            .with_secondary(Span::new(id, 8, 9), "second");

        let expected = "\
error: two
 --> same.tsp:1:5
  |
1 | let a = 1;
  |     ^ first
  |         - second
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn gutter_width_grows_for_multi_digit_line_numbers() {
        let (sources, id) = setup("lines.tsp", "1\n2\n3\n4\n5\n6\n7\n8\n9\nx\n");
        let start = 18;
        let diag = Diagnostic::error("last").with_primary(Span::new(id, start, start + 1), "last");

        let expected = "\
error: last
  --> lines.tsp:10:1
   |
10 | x
   | ^ last
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn diagnostic_without_labels_renders_header_and_notes() {
        let (sources, _) = setup("none.tsp", "");
        let diag = Diagnostic::warning("unused import").with_note("remove it");
        assert_eq!(
            render_diagnostic(&diag, &sources),
            "warning: unused import\n  = note: remove it\n"
        );
    }

    #[test]
    fn tabbed_source_prefix_is_mirrored_in_marker() {
        let (sources, id) = setup("tabs.tsp", "\tlet x = ;\n");
        let start = "\tlet ".len() as u32;
        let diag = Diagnostic::error("expected expression")
            .with_primary(Span::new(id, start, start + 1), "here");

        let expected = "\
error: expected expression
 --> tabs.tsp:1:6
  |
1 | \tlet x = ;
  | \t    ^ here
";
        assert_eq!(render_diagnostic(&diag, &sources), expected);
    }

    #[test]
    fn label_without_message_has_no_trailing_space() {
        let (sources, id) = setup("bare.tsp", "abc\n");
        let diag = Diagnostic {
            severity: Severity::Info,
            code: None,
            message: "bare".into(),
            labels: vec![Label {
                span: Span::new(id, 0, 1),
                message: None,
                is_primary: true,
            }],
            notes: Vec::new(),
        };
        assert_eq!(
            render_diagnostic(&diag, &sources),
            "info: bare\n --> bare.tsp:1:1\n  |\n1 | abc\n  | ^\n"
        );
    }

    #[test]
    fn unknown_source_labels_are_skipped() {
        let (sources, _) = setup("known.tsp", "abc\n");
        let diag = Diagnostic::error("missing")
            .with_primary(Span::new(SourceId(42), 0, 1), "gone")
            .with_note("still shown");
        assert_eq!(
            render_diagnostic(&diag, &sources),
            "error: missing\n  = note: still shown\n"
        );
    }

    #[test]
    fn render_all_joins_with_blank_line() {
        let (sources, _) = setup("all.tsp", "");
        let diags = [
            Diagnostic::error("first").with_note("n1"),
            Diagnostic::warning("second"),
        ];
        assert_eq!(
            render_all(&diags, &sources),
            "error: first\n  = note: n1\n\nwarning: second\n"
        );
        assert_eq!(render_all(&[], &sources), "");
    }

    #[test]
    fn renders_many_labels_on_many_lines() {
        let line_count = 500;
        let text: String = (0..line_count).map(|i| format!("line {i}\n")).collect();
        let (sources, id) = setup("many.tsp", &text);

        let mut diag = Diagnostic::error("many labels").with_note("done");
        let mut offset = 0u32;
        for line in 0..line_count {
            diag.labels.push(Label {
                span: Span::new(id, offset, offset + 1),
                message: None,
                is_primary: line == 0,
            });
            offset += format!("line {line}\n").len() as u32;
        }

        let rendered = render_diagnostic(&diag, &sources);
        for line in 0..line_count {
            assert!(
                rendered.contains(&format!("{:>3} | line {line}", line + 1)),
                "missing line {line}"
            );
        }
        assert!(rendered.contains("= note: done"));
    }

    #[test]
    fn shared_lines_with_many_labels_render_once() {
        let (sources, id) = setup("shared.tsp", "abcdef\n");
        let mut diag = Diagnostic::error("crowded");
        for index in 0..500 {
            let start = (index % 6) as u32;
            diag.labels.push(Label {
                span: Span::new(id, start, start + 1),
                message: None,
                is_primary: index == 0,
            });
        }

        let rendered = render_diagnostic(&diag, &sources);
        assert_eq!(rendered.matches("1 | abcdef").count(), 1);
        assert_eq!(rendered.matches('^').count(), 1);
        let dashes = rendered
            .lines()
            .filter(|line| !line.contains("-->"))
            .map(|line| line.matches('-').count())
            .sum::<usize>();
        assert_eq!(dashes, 499);
    }
}
