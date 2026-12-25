//! JSDoc extraction and Markdown rendering for hover tooltips.
//!
//! Declarations in both user sources and `stdlib/std/*.d.tsp` carry
//! `/** ... */` documentation blocks immediately before the declaration (or
//! before leading `@Annotation(...)` lines). This module walks backwards from
//! a declaration start, strips comment decoration, and renders the summary
//! and tags using TypeScript LSP conventions.

/// One parsed JSDoc tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocTag {
    /// Tag name without `@`, normalized (`return` becomes `returns`).
    pub tag: String,
    /// Tag subject for `param` / `typeParam` / `see`-style tags.
    pub name: Option<String>,
    /// Remaining description or example content.
    pub text: String,
}

/// A parsed JSDoc comment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocComment {
    pub description: String,
    pub tags: Vec<DocTag>,
}

impl DocComment {
    /// Renders the comment as Markdown for the body of a hover tooltip.
    pub fn to_markdown(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.description.is_empty() {
            parts.push(self.description.clone());
        }
        for tag in &self.tags {
            if let Some(rendered) = render_tag(tag) {
                parts.push(rendered);
            }
        }
        parts.join("\n\n")
    }
}

/// Extracts the JSDoc comment immediately preceding a declaration that starts
/// at `decl_start`, skipping whitespace and leading `@Annotation(...)` lines.
pub fn extract(text: &str, decl_start: u32) -> Option<DocComment> {
    let inner = extract_raw(text, decl_start)?;
    Some(parse(&inner))
}

/// Extracts a leading module-level `/** ... */` block at the top of a file.
pub fn extract_module(text: &str) -> Option<DocComment> {
    let trimmed = text.trim_start();
    let rest = trimmed.strip_prefix("/**")?;
    let end = rest.find("*/")?;
    Some(parse(rest[..end].trim_start_matches('*')))
}

fn extract_raw(text: &str, decl_start: u32) -> Option<String> {
    let mut end = (decl_start as usize).min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    loop {
        while end > 0 {
            let ch = text[..end].chars().next_back()?;
            if ch.is_whitespace() {
                end -= ch.len_utf8();
            } else {
                break;
            }
        }
        let line_start = text[..end].rfind('\n').map_or(0, |index| index + 1);
        let line = &text[line_start..end];
        if line.trim_start().starts_with('@') {
            end = line_start;
            continue;
        }
        break;
    }
    let before = text.get(..end)?;
    let without_close = before.strip_suffix("*/")?;
    let open = without_close.rfind("/**")?;
    Some(without_close[open + 3..].to_string())
}

fn parse(inner: &str) -> DocComment {
    let mut description_lines: Vec<String> = Vec::new();
    let mut raw_tags: Vec<(String, Vec<String>)> = Vec::new();
    for raw_line in inner.lines() {
        let line = strip_line_decoration(raw_line);
        if let Some(tag_body) = line.strip_prefix('@') {
            let mut pieces = tag_body.splitn(2, char::is_whitespace);
            let tag = pieces.next().unwrap_or_default().trim().to_string();
            let rest = pieces.next().unwrap_or_default().trim().to_string();
            raw_tags.push((tag, vec![rest]));
            continue;
        }
        match raw_tags.last_mut() {
            Some((_, lines)) => lines.push(line),
            None => description_lines.push(line),
        }
    }
    let description = normalize_paragraphs(&description_lines);
    let tags = raw_tags
        .into_iter()
        .map(|(tag, lines)| build_tag(tag, &lines))
        .collect();
    DocComment { description, tags }
}

fn strip_line_decoration(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_star = trimmed.strip_prefix('*').unwrap_or(trimmed);
    without_star
        .strip_prefix(' ')
        .unwrap_or(without_star)
        .trim_end()
        .to_string()
}

fn normalize_paragraphs(lines: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut previous_blank = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !out.is_empty() && !previous_blank {
                out.push(String::new());
            }
            previous_blank = true;
            continue;
        }
        out.push(trimmed.to_string());
        previous_blank = false;
    }
    while out.last().is_some_and(|line| line.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

fn build_tag(raw_tag: String, lines: &[String]) -> DocTag {
    let normalized = match raw_tag.as_str() {
        "return" => "returns".to_string(),
        "typeparam" | "typeParam" | "template" => "typeParam".to_string(),
        other => other.to_string(),
    };
    let first = lines.first().map(String::as_str).unwrap_or_default().trim();
    let continuation = lines[1..]
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();

    match normalized.as_str() {
        "param" | "typeParam" => {
            let (name, rest) = split_subject(first);
            let mut text = rest.to_string();
            for line in &continuation {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(line);
            }
            DocTag {
                tag: normalized,
                name,
                text: text.trim().to_string(),
            }
        }
        "example" => {
            let mut text = first.to_string();
            for line in &continuation {
                text.push('\n');
                text.push_str(line);
            }
            DocTag {
                tag: normalized,
                name: None,
                text: text.trim().to_string(),
            }
        }
        _ => {
            let mut text = first.to_string();
            for line in &continuation {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(line);
            }
            DocTag {
                tag: normalized,
                name: None,
                text: text.trim().to_string(),
            }
        }
    }
}

/// Splits `name rest` for tags that take a subject; `{Type} name rest` is
/// also accepted, dropping the TypeScript-style type annotation.
fn split_subject(first: &str) -> (Option<String>, &str) {
    let mut rest = first.trim();
    if rest.starts_with('{') {
        if let Some(close) = rest.find('}') {
            rest = rest[close + 1..].trim_start();
        }
    }
    if rest.is_empty() {
        return (None, "");
    }
    let mut pieces = rest.splitn(2, char::is_whitespace);
    let name = pieces.next().unwrap_or_default().trim();
    let remainder = pieces.next().unwrap_or_default().trim();
    let cleaned = name
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_matches('`')
        .trim_end_matches(',')
        .to_string();
    if cleaned.is_empty() {
        return (None, remainder);
    }
    (Some(cleaned), remainder)
}

fn render_tag(tag: &DocTag) -> Option<String> {
    let text = tag.text.trim();
    match tag.tag.as_str() {
        "example" => Some(render_example(text)),
        "param" | "typeParam" => {
            let name = tag.name.as_deref().unwrap_or("value");
            let head = format!("*@{}* `{}`", tag.tag, name);
            if text.is_empty() {
                Some(head)
            } else {
                Some(format!("{head} — {text}"))
            }
        }
        "returns" => Some(if text.is_empty() {
            "*@returns*".to_string()
        } else {
            format!("*@returns* — {text}")
        }),
        "deprecated" => Some(if text.is_empty() {
            "*@deprecated*".to_string()
        } else {
            format!("*@deprecated* — {text}")
        }),
        other => {
            let head = match &tag.name {
                Some(name) => format!("*@{other}* `{name}`"),
                None => format!("*@{other}*"),
            };
            if text.is_empty() {
                Some(head)
            } else {
                Some(format!("{head} — {text}"))
            }
        }
    }
}

fn render_example(text: &str) -> String {
    if text.is_empty() {
        return "*@example*".to_string();
    }
    if text.contains("```") {
        return format!("*@example*\n\n{text}");
    }
    if !text.contains('\n') {
        return format!("*@example*\n\n{text}");
    }
    format!("*@example*\n\n```tsp\n{text}\n```")
}

/// Builds a hover Markdown body from a signature code block and optional doc.
pub fn render_hover(signature: &str, doc: Option<&DocComment>) -> String {
    let mut markdown = format!("```tsp\n{signature}\n```");
    if let Some(doc) = doc {
        let body = doc.to_markdown();
        if !body.is_empty() {
            markdown.push_str("\n\n---\n\n");
            markdown.push_str(&body);
        }
    }
    markdown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_doc_before_annotations() {
        let text = "\
/**
 * Writes one line.
 * @param message The text.
 * @returns Nothing.
 */
@inline
export function info(message: String): void
";
        let start = text.find("export function").expect("decl") as u32;
        let doc = extract(text, start).expect("doc");
        assert_eq!(doc.description, "Writes one line.");
        assert_eq!(doc.tags.len(), 2);
        assert_eq!(doc.tags[0].tag, "param");
        assert_eq!(doc.tags[0].name.as_deref(), Some("message"));
        assert_eq!(doc.tags[0].text, "The text.");
        let markdown = doc.to_markdown();
        assert!(markdown.contains("*@param* `message` — The text."));
        assert!(markdown.contains("*@returns* — Nothing."));
    }

    #[test]
    fn renders_example_blocks() {
        let text = "\
/**
 * Summary.
 * @typeParam T The element type.
 * @example ```tsp
 * const x = 1
 * ```
 */
function f<T>(): void
";
        let start = text.find("function").expect("decl") as u32;
        let doc = extract(text, start).expect("doc");
        let markdown = doc.to_markdown();
        assert!(markdown.contains("*@typeParam* `T` — The element type."));
        assert!(markdown.contains("*@example*\n\n```tsp\nconst x = 1\n```"));
    }
}
