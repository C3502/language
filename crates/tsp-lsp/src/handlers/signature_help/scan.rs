//! Backward scan locating the innermost open call and its active parameter.
//!
//! The scanner walks the prefix up to the cursor while skipping comments,
//! string/template literals, and nested bracket groups, then counts top-level
//! commas on the enclosing call frame.

use tsp_syntax::token::Keyword;

/// The call parenthesis and top-level comma count found before the cursor.
pub(super) struct CallContext {
    /// Byte offset of the final identifier byte of the callee.
    pub(super) callee_offset: u32,
    /// Zero-based top-level argument index at the cursor.
    pub(super) active_parameter: usize,
}

struct Frame {
    open: u8,
    open_pos: usize,
    commas: usize,
    is_call: bool,
}

/// Scans `text[..offset]` for the innermost unclosed call parenthesis.
pub(super) fn locate_call(text: &str, offset: u32) -> Option<CallContext> {
    let bytes = text.as_bytes();
    let end = (offset as usize).min(bytes.len());
    let mut stack: Vec<Frame> = Vec::new();
    let mut trailing_call: Option<(usize, usize)> = None;
    let mut last_closed_call: Option<(usize, usize, usize)> = None;
    let mut index = 0;
    while index < end {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index = skip_line_comment(bytes, index, end);
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = skip_block_comment(bytes, index, end);
            }
            b'"' | b'\'' | b'`' => index = skip_quoted(bytes, index, end, bytes[index]),
            b'(' => {
                stack.push(Frame {
                    open: b'(',
                    open_pos: index,
                    commas: 0,
                    is_call: is_call_paren(text, index),
                });
                index += 1;
            }
            b'[' | b'{' => {
                if bytes[index] == b'{'
                    && last_closed_call
                        .is_some_and(|(_, _, close)| previous_nonspace(bytes, index) == Some(close))
                {
                    trailing_call = last_closed_call.map(|(open, commas, _)| (open, commas));
                }
                stack.push(Frame {
                    open: bytes[index],
                    open_pos: index,
                    commas: 0,
                    is_call: false,
                });
                index += 1;
            }
            b')' | b']' | b'}' => {
                if let Some(frame) = stack.pop_if(|top| {
                    matches!(
                        (top.open, bytes[index]),
                        (b'(', b')') | (b'[', b']') | (b'{', b'}')
                    )
                }) {
                    if frame.is_call {
                        last_closed_call = Some((frame.open_pos, frame.commas, index));
                    }
                }
                index += 1;
            }
            b',' => {
                if let Some(top) = stack.last_mut() {
                    top.commas += 1;
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    let frame = stack.iter().rev().find(|frame| frame.is_call);
    let (open_pos, commas) = frame
        .map(|frame| (frame.open_pos, frame.commas))
        .or(trailing_call)?;
    let callee_end = callee_ident_end(text, open_pos)?;
    let last = text[..callee_end].chars().next_back()?;
    Some(CallContext {
        callee_offset: (callee_end - last.len_utf8()) as u32,
        active_parameter: commas,
    })
}

fn previous_nonspace(bytes: &[u8], mut index: usize) -> Option<usize> {
    while index > 0 {
        index -= 1;
        if !bytes[index].is_ascii_whitespace() {
            return Some(index);
        }
    }
    None
}

fn skip_line_comment(bytes: &[u8], mut index: usize, end: usize) -> usize {
    index += 2;
    while index < end && bytes[index] != b'\n' {
        index += 1;
    }
    index
}

fn skip_block_comment(bytes: &[u8], mut index: usize, end: usize) -> usize {
    index += 2;
    while index + 1 < end {
        if bytes[index] == b'*' && bytes[index + 1] == b'/' {
            return index + 2;
        }
        index += 1;
    }
    end
}

fn skip_quoted(bytes: &[u8], mut index: usize, end: usize, quote: u8) -> usize {
    index += 1;
    while index < end {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == quote => return index + 1,
            _ => index += 1,
        }
    }
    end
}

fn is_call_paren(text: &str, open_pos: usize) -> bool {
    let Some((start, end)) = preceding_ident(text, open_pos) else {
        return false;
    };
    let ident = &text[start..end];
    // Member names are parsed as identifiers by the AST even when they spell
    // a language keyword (`value.match(...)`, `value?.match(...)`).  Only
    // reject keyword-shaped names when they are standalone control syntax.
    if Keyword::parse(ident).is_some() && !preceded_by_member_operator(text, start) {
        return false;
    }
    !preceded_by_keyword(text, start, "function")
}

fn preceded_by_member_operator(text: &str, start: usize) -> bool {
    let bytes = text.as_bytes();
    let mut index = start;
    while index > 0 && bytes[index - 1].is_ascii_whitespace() {
        index -= 1;
    }
    index > 0 && (bytes[index - 1] == b'.' || (index >= 2 && &text[index - 2..index] == "?."))
}

fn callee_ident_end(text: &str, open_pos: usize) -> Option<usize> {
    let (_, end) = preceding_ident(text, open_pos)?;
    Some(end)
}

fn preceding_ident(text: &str, open_pos: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut index = open_pos.min(bytes.len());
    while index > 0 && bytes[index - 1].is_ascii_whitespace() {
        index -= 1;
    }
    if index > 0 && bytes[index - 1] == b'>' {
        index = skip_generic_args_backward(bytes, index)?;
    }
    let end = index;
    while index > 0 && is_word_byte(bytes[index - 1]) {
        index -= 1;
    }
    if index == end {
        return None;
    }
    Some((index, end))
}

fn skip_generic_args_backward(bytes: &[u8], mut index: usize) -> Option<usize> {
    let mut depth = 0;
    while index > 0 {
        index -= 1;
        match bytes[index] {
            b'>' => depth += 1,
            b'<' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn preceded_by_keyword(text: &str, start: usize, keyword: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = start;
    while index > 0 && bytes[index - 1].is_ascii_whitespace() {
        index -= 1;
    }
    let end = index;
    while index > 0 && is_word_byte(bytes[index - 1]) {
        index -= 1;
    }
    &text[index..end] == keyword
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || byte >= 0x80
}
