//! Lexer-aware scanning of `/** ... */` documentation blocks.
//!
//! The lexer discards trivia, so scanning the gaps between token spans keeps
//! comment-like text inside strings, templates, and regular-expression token
//! boundaries from being mistaken for JSDoc. Both the declaration emitter and
//! the language server consume this index so they agree on which block belongs
//! to a declaration.

use crate::lex;
use crate::token::{Token, TokenKind};

/// One raw documentation block, including its `/**` and `*/` delimiters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocBlock {
    raw: String,
    start: usize,
    end: usize,
}

impl DocBlock {
    /// Creates a documentation block from the exact source slice.
    pub fn new(raw: impl Into<String>, start: usize) -> Self {
        let raw = raw.into();
        let end = start + raw.len();
        Self { raw, start, end }
    }

    /// The original source text of the block, including `/**` and `*/`.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// The block body with the outer `/**` and `*/` delimiters removed.
    pub fn inner_text(&self) -> &str {
        let start = 3;
        let end = self.raw.len().saturating_sub(2);
        if start <= end {
            &self.raw[start..end]
        } else {
            ""
        }
    }

    /// Byte offset of the opening `/**` in the source passed to
    /// [`DocCommentIndex::new`].
    pub fn start(&self) -> usize {
        self.start
    }

    /// Byte offset immediately after the closing `*/` in the source passed to
    /// [`DocCommentIndex::new`].
    pub fn end(&self) -> usize {
        self.end
    }
}

#[derive(Clone, Debug)]
struct IndexedBlock {
    block: DocBlock,
}

/// Index of all documentation blocks in one source file.
#[derive(Clone, Debug)]
pub struct DocCommentIndex {
    source: String,
    tokens: Vec<Token>,
    blocks: Vec<IndexedBlock>,
    first_item_is_import: bool,
}

impl DocCommentIndex {
    /// Scans `source` for genuine `/** ... */` blocks in lexer trivia gaps.
    pub fn new(source: &str) -> Self {
        let lexed = lex(tsp_diagnostics::SourceId(0), source);
        let tokens = lexed.tokens;
        let mut blocks = Vec::new();
        let mut cursor = 0usize;
        for token in &tokens {
            let start = (token.span.start as usize).min(source.len());
            let end = (token.span.end as usize).min(source.len());
            if start > cursor {
                collect_doc_blocks(&source[cursor..start], cursor, &mut blocks);
            }
            cursor = cursor.max(end);
        }
        if cursor < source.len() {
            collect_doc_blocks(&source[cursor..], cursor, &mut blocks);
        }
        let first_item_is_import = first_item_is_import(&tokens);
        Self {
            source: source.to_owned(),
            tokens,
            blocks,
            first_item_is_import,
        }
    }

    /// Returns the independent file-level documentation block, if any.
    ///
    /// A leading block is module documentation when it is separated from the
    /// first declaration by a blank line or when the first item is an import.
    /// This prevents the same block from being emitted for a declaration.
    pub fn module_doc(&self, first_item_start: Option<u32>) -> Option<&DocBlock> {
        let first_content = self.source.find(|ch: char| !ch.is_whitespace())?;
        let block = self.blocks.first()?.block.clone();
        if block.start() != first_content {
            return None;
        }
        let Some(first_item_start) = first_item_start else {
            return self.blocks.first().map(|indexed| &indexed.block);
        };
        if self.first_item_is_import {
            return self.blocks.first().map(|indexed| &indexed.block);
        }
        let item_start = (first_item_start as usize).min(self.source.len());
        let rest = &self.source[block.end()..item_start];
        if !rest.chars().all(char::is_whitespace) {
            return None;
        }
        let newlines = rest.bytes().filter(|byte| *byte == b'\n').count();
        if newlines >= 2 {
            self.blocks.first().map(|indexed| &indexed.block)
        } else {
            None
        }
    }

    /// Returns the documentation block immediately above `decl_start`.
    ///
    /// Whitespace and one or more leading annotations (`@Name(...)`, including
    /// multiline argument lists) are skipped. A blank line detaches the block.
    pub fn doc_before(&self, decl_start: u32) -> Option<&DocBlock> {
        let start = (decl_start as usize).min(self.source.len());
        let boundary = self.annotation_boundary_before(start);
        let index = self
            .blocks
            .partition_point(|indexed| indexed.block.end() <= boundary);
        let block = &self.blocks[..index].last()?.block;
        let gap = &self.source[block.end()..boundary];
        if !gap.chars().all(char::is_whitespace) {
            return None;
        }
        if gap.bytes().filter(|byte| *byte == b'\n').count() >= 2 {
            return None;
        }
        Some(block)
    }

    /// Moves `boundary` backwards over a contiguous sequence of leading
    /// annotations immediately preceding a declaration.
    fn annotation_boundary_before(&self, boundary: usize) -> usize {
        let mut boundary = boundary;
        loop {
            let token_count = self
                .tokens
                .iter()
                .position(|token| token.span.start as usize >= boundary)
                .unwrap_or(self.tokens.len());
            let Some(last) = token_count.checked_sub(1) else {
                return boundary;
            };
            if self.tokens[last].kind == TokenKind::Eof {
                return boundary;
            }

            let mut name_end = last + 1;
            if self.tokens[last].kind == TokenKind::RightParen {
                let Some(open) = self.matching_left_paren(last) else {
                    return boundary;
                };
                name_end = open;
            }

            let mut name_start = name_end;
            while name_start > 0 && is_annotation_name_token(&self.tokens[name_start - 1]) {
                name_start -= 1;
            }
            if name_start == 0 || self.tokens[name_start - 1].kind != TokenKind::At {
                return boundary;
            }
            boundary = self.tokens[name_start - 1].span.start as usize;
        }
    }

    fn matching_left_paren(&self, close: usize) -> Option<usize> {
        let mut depth = 0usize;
        for index in (0..=close).rev() {
            match self.tokens[index].kind {
                TokenKind::RightParen => depth += 1,
                TokenKind::LeftParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            }
        }
        None
    }
}

fn is_annotation_name_token(token: &Token) -> bool {
    matches!(
        token.kind,
        TokenKind::Ident | TokenKind::Keyword(_) | TokenKind::Dot
    )
}

fn collect_doc_blocks(trivia: &str, base: usize, blocks: &mut Vec<IndexedBlock>) {
    let mut index = 0usize;
    while index < trivia.len() {
        if trivia[index..].starts_with("//") {
            index += 2;
            while index < trivia.len() && trivia.as_bytes()[index] != b'\n' {
                index += trivia[index..].chars().next().map_or(1, char::len_utf8);
            }
            continue;
        }
        if trivia[index..].starts_with("/*") {
            let Some(close_offset) = trivia[index + 2..].find("*/") else {
                break;
            };
            let close = index + 2 + close_offset;
            // `/**/` has no content and is an empty block comment, not JSDoc.
            if trivia[index..].starts_with("/**") && close >= index + 3 {
                let block = DocBlock::new(&trivia[index..close + 2], base + index);
                blocks.push(IndexedBlock { block });
            }
            index = close + 2;
            continue;
        }
        index += trivia[index..].chars().next().map_or(1, char::len_utf8);
    }
}

fn first_item_is_import(tokens: &[Token]) -> bool {
    let mut index = 0usize;
    while index < tokens.len() {
        match tokens[index].kind {
            TokenKind::At => {
                index += 1;
                if index < tokens.len() {
                    index += 1;
                }
                while index + 1 < tokens.len() && tokens[index].kind == TokenKind::Dot {
                    index += 2;
                }
                if index < tokens.len() && tokens[index].kind == TokenKind::LeftParen {
                    index = skip_balanced_parens(tokens, index);
                }
            }
            TokenKind::Keyword(crate::Keyword::Import) => return true,
            TokenKind::Eof => return false,
            _ => return false,
        }
    }
    false
}

fn skip_balanced_parens(tokens: &[Token], mut index: usize) -> usize {
    let mut depth = 0usize;
    while index < tokens.len() {
        match tokens[index].kind {
            TokenKind::LeftParen => depth += 1,
            TokenKind::RightParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1;
                }
            }
            TokenKind::Eof => return index,
            _ => {}
        }
        index += 1;
    }
    index
}

/// Re-indents a documentation block for generated output.
///
/// The common indentation shared by the block's continuation lines is removed,
/// then each line is prefixed with `indent` and normalized to the conventional
/// ` *` block-comment gutter.
pub fn normalize_block_indent(raw: &str, indent: &str) -> String {
    let lines: Vec<&str> = raw.split('\n').collect();
    let base_indent = lines
        .iter()
        .skip(1)
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.chars()
                .take_while(|ch| matches!(ch, ' ' | '\t'))
                .count()
        })
        .min()
        .unwrap_or(0);

    let mut output = String::new();
    for (line_index, raw_line) in lines.iter().enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line_index == 0 {
            output.push_str(indent);
            output.push_str(line);
        } else {
            let stripped = strip_indent_chars(line, base_indent);
            if !stripped.is_empty() {
                output.push_str(indent);
                if stripped.starts_with('*') {
                    output.push(' ');
                }
                output.push_str(stripped);
            }
        }
        if line_index + 1 < lines.len() {
            output.push('\n');
        }
    }
    output
}

fn strip_indent_chars(line: &str, limit: usize) -> &str {
    for (consumed, (index, ch)) in line.char_indices().enumerate() {
        if consumed == limit || !matches!(ch, ' ' | '\t') {
            return &line[index..];
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_only_genuine_document_blocks() {
        let source = r#"
const fake = "/** not docs */";
// /** not docs */
/* /** not docs */ */
/**/
/** Real docs. */
export function real(): Int { return 0 }
"#;
        let index = DocCommentIndex::new(source);
        let start = source.find("export function").expect("declaration") as u32;
        let block = index.doc_before(start).expect("real doc");
        assert_eq!(block.inner_text().trim(), "Real docs.");
        assert!(!block.raw().contains("not docs"));
    }

    #[test]
    fn skips_multiline_annotations_before_a_declaration() {
        let source = r#"
/**
 * Annotated docs.
 * @param value input
 */
@Tag(
  "value with )",
  other
)
@Other
export function f(value: Int): Int { return value }
"#;
        let index = DocCommentIndex::new(source);
        let start = source.find("export function").expect("declaration") as u32;
        let block = index.doc_before(start).expect("doc before annotations");
        assert!(block.inner_text().contains("Annotated docs."));
    }

    #[test]
    fn distinguishes_module_docs_from_first_declaration_docs() {
        let detached = "/** Module. */\n\nexport function f() {}\n";
        let index = DocCommentIndex::new(detached);
        let start = detached.find("export function").expect("declaration") as u32;
        assert!(index.module_doc(Some(start)).is_some());
        assert!(index.doc_before(start).is_none());

        let attached = "/** Function. */\nexport function f() {}\n";
        let index = DocCommentIndex::new(attached);
        let start = attached.find("export function").expect("declaration") as u32;
        assert!(index.module_doc(Some(start)).is_none());
        assert_eq!(
            index.doc_before(start).expect("attached doc").inner_text(),
            " Function. "
        );
    }

    #[test]
    fn normalizes_indentation_and_exposes_inner_text() {
        let raw = "/**\n   * Summary.\n   * @returns value\n   */";
        let block = DocBlock::new(raw, 0);
        assert_eq!(
            block.inner_text(),
            "\n   * Summary.\n   * @returns value\n   "
        );
        assert_eq!(
            normalize_block_indent(raw, "  "),
            "  /**\n   * Summary.\n   * @returns value\n   */"
        );
    }
}
