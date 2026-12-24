//! Source files and byte-offset to line/column mapping.

use crate::{LineCol, SourceId, Span};

/// A single source file with precomputed line starts.
#[derive(Clone, Debug)]
pub struct SourceFile {
    id: SourceId,
    path: String,
    text: String,
    /// Byte offset of the first character of each line. Always starts with `0`.
    line_starts: Vec<u32>,
}

impl SourceFile {
    fn new(id: SourceId, path: String, text: String) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(
            text.bytes()
                .enumerate()
                .filter(|&(_, byte)| byte == b'\n')
                .map(|(index, _)| (index + 1) as u32),
        );
        Self {
            id,
            path,
            text,
            line_starts,
        }
    }

    pub fn id(&self) -> SourceId {
        self.id
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Number of lines; always at least 1, even for empty text.
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Converts a byte offset into a 1-based line and column.
    ///
    /// Offsets past the end are clamped. Columns count Unicode scalar values,
    /// and offsets inside a multi-byte character snap back to its start.
    pub fn line_col(&self, offset: u32) -> LineCol {
        let offset = self.clamp_boundary(offset) as usize;
        let line_index = self
            .line_starts
            .partition_point(|&start| start as usize <= offset)
            .saturating_sub(1);
        let line_start = self.line_starts[line_index] as usize;
        let column = self.text[line_start..offset].chars().count() as u32 + 1;
        LineCol {
            line: line_index as u32 + 1,
            column,
        }
    }

    /// Returns the text of a 0-based line without its trailing line ending.
    ///
    /// Returns an empty string when `line_index` is out of range.
    pub fn line_text(&self, line_index: usize) -> &str {
        let Some(&start) = self.line_starts.get(line_index) else {
            return "";
        };
        let end = self
            .line_starts
            .get(line_index + 1)
            .map_or(self.text.len(), |&next| next as usize);
        self.text[start as usize..end].trim_end_matches(['\r', '\n'])
    }

    /// Returns the text covered by `span`, clamped to this file.
    ///
    /// Returns an empty string if the span belongs to another source.
    pub fn slice(&self, span: Span) -> &str {
        if span.source != self.id {
            return "";
        }
        let start = self.clamp_boundary(span.start) as usize;
        let end = self.clamp_boundary(span.end) as usize;
        &self.text[start..end.max(start)]
    }

    /// Clamps `offset` to the text length and snaps it down to a char boundary.
    fn clamp_boundary(&self, offset: u32) -> u32 {
        let mut offset = (offset as usize).min(self.text.len());
        while offset > 0 && !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset as u32
    }
}

/// Owns all source files loaded by the compiler.
#[derive(Clone, Debug, Default)]
pub struct SourceMap {
    files: Vec<SourceFile>,
}

impl SourceMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a file and returns its id.
    pub fn add_file(&mut self, path: impl Into<String>, text: impl Into<String>) -> SourceId {
        let id = SourceId(self.files.len() as u32);
        self.files
            .push(SourceFile::new(id, path.into(), text.into()));
        id
    }

    /// Returns the file for `id`.
    ///
    /// # Panics
    /// Panics if `id` was not created by this map.
    pub fn get(&self, id: SourceId) -> &SourceFile {
        self.try_get(id).expect("unknown source id")
    }

    /// Returns the file for `id`, or `None` if it does not exist.
    pub fn try_get(&self, id: SourceId) -> Option<&SourceFile> {
        self.files.get(id.0 as usize)
    }

    pub fn line_col(&self, id: SourceId, offset: u32) -> LineCol {
        self.get(id).line_col(offset)
    }

    pub fn files(&self) -> &[SourceFile] {
        &self.files
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lf_lines_and_columns() {
        let mut map = SourceMap::new();
        let id = map.add_file("lf.tsp", "let a = 1;\nlet b = 2;\n");
        let file = map.get(id);

        assert_eq!(file.line_count(), 3);
        assert_eq!(file.line_text(0), "let a = 1;");
        assert_eq!(file.line_text(1), "let b = 2;");
        assert_eq!(file.line_text(2), "");
        assert_eq!(file.line_text(99), "");

        assert_eq!(map.line_col(id, 0), LineCol { line: 1, column: 1 });
        assert_eq!(map.line_col(id, 4), LineCol { line: 1, column: 5 });
        assert_eq!(map.line_col(id, 11), LineCol { line: 2, column: 1 });
        assert_eq!(map.line_col(id, 15), LineCol { line: 2, column: 5 });
        assert_eq!(map.line_col(id, 22), LineCol { line: 3, column: 1 });
    }

    #[test]
    fn crlf_lines_and_columns() {
        let mut map = SourceMap::new();
        let id = map.add_file("crlf.tsp", "a\r\nb\r\nc");
        let file = map.get(id);

        assert_eq!(file.line_count(), 3);
        assert_eq!(file.line_text(0), "a");
        assert_eq!(file.line_text(1), "b");
        assert_eq!(file.line_text(2), "c");

        assert_eq!(file.line_col(0), LineCol { line: 1, column: 1 });
        assert_eq!(file.line_col(1), LineCol { line: 1, column: 2 });
        assert_eq!(file.line_col(2), LineCol { line: 1, column: 3 });
        assert_eq!(file.line_col(3), LineCol { line: 2, column: 1 });
        assert_eq!(file.line_col(6), LineCol { line: 3, column: 1 });
    }

    #[test]
    fn utf8_columns_use_characters_and_snap_offsets() {
        let mut map = SourceMap::new();
        let id = map.add_file("utf8.tsp", "let 名字 = ;");
        let file = map.get(id);

        // "let " = 4 bytes; 名 starts at 4, 字 at 7, ';' at 13.
        assert_eq!(file.line_col(4), LineCol { line: 1, column: 5 });
        assert_eq!(file.line_col(5), LineCol { line: 1, column: 5 });
        assert_eq!(
            file.line_col(13),
            LineCol {
                line: 1,
                column: 10
            }
        );
        assert_eq!(
            file.line_col(999),
            LineCol {
                line: 1,
                column: 11
            }
        );

        assert_eq!(file.slice(Span::new(id, 4, 10)), "名字");
        assert_eq!(file.slice(Span::new(id, 0, 999)), "let 名字 = ;");
        assert_eq!(file.slice(Span::new(SourceId(9), 0, 1)), "");
    }

    #[test]
    fn empty_source_has_one_empty_line() {
        let mut map = SourceMap::new();
        let id = map.add_file("empty.tsp", "");
        let file = map.get(id);

        assert_eq!(file.line_count(), 1);
        assert_eq!(file.line_text(0), "");
        assert_eq!(file.line_col(0), LineCol { line: 1, column: 1 });
        assert_eq!(file.line_col(10), LineCol { line: 1, column: 1 });
        assert_eq!(map.files().len(), 1);
    }
}
