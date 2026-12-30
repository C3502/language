//! UTF-16 position conversion and URI/path helpers for the TSP language server.
//!
//! LSP positions are zero-based `(line, character)` pairs where `character`
//! counts UTF-16 code units. The compiler works with UTF-8 byte offsets, so
//! this module is the single translation layer between the two worlds,
//! including surrogate pairs for characters outside the Basic Multilingual
//! Plane.

use serde_json::{json, Value};
use tsp_diagnostics::Span;

/// A zero-based LSP position measured in UTF-16 code units.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

impl Position {
    pub const fn new(line: u32, character: u32) -> Self {
        Self { line, character }
    }

    /// Reads an LSP position from a JSON object.
    pub fn from_json(value: &Value) -> Option<Self> {
        let line = u32::try_from(value.get("line")?.as_u64()?).ok()?;
        let character = u32::try_from(value.get("character")?.as_u64()?).ok()?;
        Some(Self { line, character })
    }

    /// Serializes this position as a JSON object.
    pub fn to_json(self) -> Value {
        json!({ "line": self.line, "character": self.character })
    }
}

/// A half-open LSP range.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

impl Range {
    pub const fn new(start: Position, end: Position) -> Self {
        Self { start, end }
    }

    /// Serializes this range as a JSON object.
    pub fn to_json(self) -> Value {
        json!({
            "start": self.start.to_json(),
            "end": self.end.to_json(),
        })
    }
}

/// Precomputed line starts for byte-offset to UTF-16 position lookup.
#[derive(Clone)]
pub struct LineIndex {
    line_starts: Vec<u32>,
}

impl LineIndex {
    /// Builds a line index for `text`.
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        let bytes = text.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'\r' {
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 1;
                }
                line_starts.push((index + 1) as u32);
            } else if bytes[index] == b'\n' {
                line_starts.push((index + 1) as u32);
            }
            index += 1;
        }
        Self { line_starts }
    }

    /// Converts a UTF-8 byte offset into an LSP position.
    pub fn position(&self, text: &str, offset: u32) -> Position {
        let offset = clamp_boundary(text, offset) as usize;
        let line = self
            .line_starts
            .partition_point(|&start| start as usize <= offset)
            .saturating_sub(1);
        let line_start = self.line_starts[line] as usize;
        let prefix = &text[line_start..offset];
        // ASCII is a single UTF-16 code unit per byte, so the common case is a
        // subtraction rather than a UTF-16 re-encoding pass over the prefix.
        let character = if prefix.is_ascii() {
            prefix.len() as u32
        } else {
            prefix.encode_utf16().count() as u32
        };
        Position::new(line as u32, character)
    }

    /// Returns the UTF-16 code-unit length of `line` (excluding line terminators),
    /// or `None` if `line` is out of bounds.
    pub fn line_utf16_len(&self, text: &str, line: u32) -> Option<u32> {
        let &line_start = self.line_starts.get(line as usize)?;
        let line_start = line_start as usize;
        let line_end = self
            .line_starts
            .get(line as usize + 1)
            .map_or(text.len(), |&next| {
                let mut end = next as usize;
                if end > line_start && text.as_bytes().get(end - 1) == Some(&b'\n') {
                    end -= 1;
                }
                if end > line_start && text.as_bytes().get(end - 1) == Some(&b'\r') {
                    end -= 1;
                }
                end
            });
        let slice = &text[line_start..line_end];
        if slice.is_ascii() {
            Some(slice.len() as u32)
        } else {
            Some(slice.chars().map(|ch| ch.len_utf16() as u32).sum())
        }
    }

    /// Converts an LSP position into a UTF-8 byte offset.
    pub fn offset(&self, text: &str, position: Position) -> u32 {
        let Some(&line_start) = self.line_starts.get(position.line as usize) else {
            return text.len() as u32;
        };
        let line_start = line_start as usize;
        let line_end =
            self.line_starts
                .get(position.line as usize + 1)
                .map_or(text.len(), |&next| {
                    let mut end = next as usize;
                    if text.as_bytes().get(end - 1) == Some(&b'\n') {
                        end -= 1;
                    }
                    if text.as_bytes().get(end.wrapping_sub(1)) == Some(&b'\r') {
                        end -= 1;
                    }
                    end
                });
        let line = &text[line_start..line_end];
        if line.is_ascii() {
            let character = (position.character as usize).min(line.len());
            return (line_start + character) as u32;
        }
        let mut utf16 = 0u32;
        for (index, ch) in text[line_start..].char_indices() {
            if ch == '\n' || ch == '\r' || utf16 >= position.character {
                return (line_start + index) as u32;
            }
            utf16 += ch.len_utf16() as u32;
        }
        text.len() as u32
    }

    /// Converts a byte range in `text` into an LSP range.
    pub fn range(&self, text: &str, start: u32, end: u32) -> Range {
        Range::new(self.position(text, start), self.position(text, end))
    }

    /// Converts a compiler [`Span`] whose bytes belong to `text` to a range.
    pub fn span_range(&self, text: &str, span: Span) -> Range {
        self.range(text, span.start, span.end)
    }

    /// Applies an LSP range replacement to `text` and refreshes this index.
    ///
    /// Both range endpoints are interpreted as UTF-16 positions in the text
    /// before the edit; the line index is rebuilt so sequential edits in one
    /// `didChange` notification observe the freshly spliced buffer.
    pub fn apply_edit(&mut self, text: &mut String, range: Range, replacement: &str) {
        let mut start = self.offset(text, range.start) as usize;
        let mut end = self.offset(text, range.end) as usize;
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        start = start.min(text.len());
        end = end.min(text.len());
        while start > 0 && !text.is_char_boundary(start) {
            start -= 1;
        }
        while end < text.len() && !text.is_char_boundary(end) {
            end += 1;
        }
        if end < start {
            end = start;
        }
        text.replace_range(start..end, replacement);
        *self = Self::new(text);
    }
}

fn clamp_boundary(text: &str, offset: u32) -> u32 {
    let mut offset = (offset as usize).min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset as u32
}

/// Converts an LSP document URI into the canonical path used by `tsp-sema`.
///
/// `file://` URIs map to decoded absolute disk paths (including Windows drive
/// paths such as `file:///C:/...`), `tsp://stdlib/...` URIs map to embedded
/// standard-library module paths, and other `tsp://` URIs map into the virtual
/// `/...` workspace namespace.
pub fn uri_to_path(uri: &str) -> String {
    if let Some(rest) = uri.strip_prefix("file://") {
        let path = if let Some(local) = rest.strip_prefix("localhost/") {
            format!("/{local}")
        } else {
            rest.to_string()
        };
        return normalize_file_path(&percent_decode(&path));
    }
    if let Some(rest) = uri.strip_prefix("tsp://stdlib/") {
        return percent_decode(rest);
    }
    if let Some(rest) = uri.strip_prefix("tsp://") {
        let decoded = percent_decode(rest);
        if decoded.starts_with('/') {
            return decoded;
        }
        return format!("/{decoded}");
    }
    percent_decode(uri)
}

/// Normalizes a decoded `file://` path into the canonical forward-slash form.
///
/// Backslashes become `/`, and a leading `/` before a Windows drive letter
/// (`/C:/...`) is stripped so drive paths match `tsp-sema` module paths.
fn normalize_file_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return path[1..].to_string();
    }
    path
}

/// Converts a canonical module path into an LSP document URI.
pub fn path_to_uri(path: &str, is_stdlib: bool) -> String {
    let path = path.replace('\\', "/");
    if is_stdlib {
        return format!("tsp://stdlib/{}", percent_encode(&path));
    }
    if is_windows_drive_path(&path) {
        return format!("file:///{}", percent_encode(&path));
    }
    if path.starts_with('/') {
        return format!("file://{}", percent_encode(&path));
    }
    format!("tsp://workspace/{}", percent_encode(&path))
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                out.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if is_uri_unreserved(byte) {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_digit(byte >> 4));
            out.push(hex_digit(byte & 0x0f));
        }
    }
    out
}

fn is_uri_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b':')
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_digit(value: u8) -> char {
    char::from(b"0123456789ABCDEF"[value as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_offsets_round_trip() {
        let text = "let a = 1;\nlet b = 2;\n";
        let index = LineIndex::new(text);
        let position = index.position(text, 11);
        assert_eq!(position, Position::new(1, 0));
        assert_eq!(index.offset(text, position), 11);
        assert_eq!(index.position(text, 15), Position::new(1, 4));
    }

    #[test]
    fn chinese_characters_use_utf16_units() {
        let text = "let 名字 = 1;";
        let index = LineIndex::new(text);
        // "let " is 4 bytes; each CJK character is 1 UTF-16 code unit.
        let name_start = index.position(text, 4);
        assert_eq!(name_start, Position::new(0, 4));
        assert_eq!(index.offset(text, Position::new(0, 4)), 4);
        let equals = text.find('=').unwrap() as u32;
        assert_eq!(index.position(text, equals), Position::new(0, 7));
        assert_eq!(index.offset(text, Position::new(0, 7)), equals);
    }

    #[test]
    fn emoji_surrogate_pairs_are_two_utf16_units() {
        let text = "let s = \"😀x\";";
        let index = LineIndex::new(text);
        let x_offset = text.find('x').unwrap() as u32;
        let position = index.position(text, x_offset);
        let prefix = &text[..x_offset as usize];
        assert_eq!(position.character as usize, prefix.encode_utf16().count());
        assert_eq!(index.offset(text, position), x_offset);
    }

    #[test]
    fn offsets_inside_multibyte_characters_snap_to_boundary() {
        let text = "a中b";
        let index = LineIndex::new(text);
        assert_eq!(index.position(text, 2), Position::new(0, 1));
        assert_eq!(index.position(text, 3), Position::new(0, 1));
        assert_eq!(index.position(text, 4), Position::new(0, 2));
    }

    #[test]
    fn ascii_fast_paths_match_utf16_conversion_on_ascii_lines() {
        let text = "let a = 1;\nconst longAsciiLine = \"value\";\n";
        let index = LineIndex::new(text);
        for (offset, _) in text.char_indices().step_by(3) {
            let position = index.position(text, offset as u32);
            let line_start = text[..offset].rfind('\n').map_or(0, |index| index + 1);
            assert_eq!(position.character as usize, offset - line_start);
            assert_eq!(index.offset(text, position), offset as u32);
        }
        // Positions past the end of an ASCII line clamp to the line end.
        assert_eq!(index.offset(text, Position::new(0, 999)), 10);
        assert_eq!(index.offset(text, Position::new(99, 0)), text.len() as u32);
    }

    #[test]
    fn uris_round_trip_disk_and_virtual_paths() {
        assert_eq!(
            uri_to_path("file:///tmp/a%20b/main.tsp"),
            "/tmp/a b/main.tsp"
        );
        assert_eq!(
            uri_to_path("tsp://workspace/main.tsp"),
            "/workspace/main.tsp"
        );
        assert_eq!(
            uri_to_path("tsp://stdlib/std/index.d.tsp"),
            "std/index.d.tsp"
        );
        assert_eq!(
            path_to_uri("/tmp/a b/main.tsp", false),
            "file:///tmp/a%20b/main.tsp"
        );
        assert_eq!(
            path_to_uri("std/index.d.tsp", true),
            "tsp://stdlib/std/index.d.tsp"
        );
    }

    #[test]
    fn windows_file_uris_round_trip() {
        assert_eq!(
            uri_to_path("file:///C:/Users/foo/main.tsp"),
            "C:/Users/foo/main.tsp"
        );
        assert_eq!(
            uri_to_path("file:///c%3A/Users/foo/main.tsp"),
            "c:/Users/foo/main.tsp"
        );
        assert_eq!(
            uri_to_path("file:///C:\\Users\\foo\\main.tsp"),
            "C:/Users/foo/main.tsp"
        );
        assert_eq!(
            uri_to_path("file://localhost/C:/Users/foo/main.tsp"),
            "C:/Users/foo/main.tsp"
        );
        assert_eq!(
            path_to_uri("C:/Users/foo/main.tsp", false),
            "file:///C:/Users/foo/main.tsp"
        );
        assert_eq!(
            path_to_uri("C:\\Users\\foo\\main.tsp", false),
            "file:///C:/Users/foo/main.tsp"
        );
        assert_eq!(
            path_to_uri(&uri_to_path("file:///C:/Users/foo/main.tsp"), false),
            "file:///C:/Users/foo/main.tsp"
        );
        assert_eq!(
            path_to_uri(&uri_to_path("file:///c%3A/Users/foo/main.tsp"), false),
            "file:///c:/Users/foo/main.tsp"
        );
    }
}
