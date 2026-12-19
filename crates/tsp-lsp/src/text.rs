use tsp::Span;

#[derive(Debug, Clone)]
pub struct LineIndex {
    line_starts: Vec<usize>,
    source_len: usize,
}

impl LineIndex {
    pub fn new(source: &str) -> Self {
        let mut line_starts = vec![0];
        let mut characters = source.char_indices().peekable();
        while let Some((index, character)) = characters.next() {
            match character {
                '\r' => {
                    let width = if characters.peek().is_some_and(|(_, next)| *next == '\n') {
                        characters.next();
                        2
                    } else {
                        1
                    };
                    line_starts.push(index + width);
                }
                '\n' => line_starts.push(index + 1),
                '\u{2028}' | '\u{2029}' => line_starts.push(index + character.len_utf8()),
                _ => {}
            }
        }
        Self {
            line_starts,
            source_len: source.len(),
        }
    }

    pub fn position(&self, source: &str, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.source_len);
        let line = self.line_for_offset(offset);
        let line_start = self.line_starts[line];
        let line_end = self.line_content_end(source, line);
        let clamped = floor_char_boundary(source, offset.min(line_end));
        let character = source[line_start..clamped].encode_utf16().count();
        (line, character)
    }

    pub fn offset(&self, source: &str, line: usize, character: usize) -> usize {
        let Some(&line_start) = self.line_starts.get(line) else {
            return self.source_len;
        };
        let line_end = self.line_content_end(source, line);
        let mut utf16_units = 0usize;
        for (relative, current) in source[line_start..line_end].char_indices() {
            if utf16_units >= character {
                return line_start + relative;
            }
            utf16_units += current.len_utf16();
        }
        line_end
    }

    pub fn range(&self, source: &str, span: Span) -> ((usize, usize), (usize, usize)) {
        let start = self.position(source, span.start);
        let mut end = self.position(source, span.end);
        if end == start && span.start < self.source_len {
            let next = source[span.start..]
                .chars()
                .next()
                .map(|character| span.start + character.len_utf8())
                .unwrap_or(source.len());
            end = self.position(source, next);
        }
        (start, end)
    }

    pub fn line_content_ranges(&self, source: &str) -> Vec<(usize, usize)> {
        (0..self.line_starts.len())
            .map(|line| {
                let start = self.line_starts[line];
                (start, self.line_content_end(source, line))
            })
            .collect()
    }

    fn line_for_offset(&self, offset: usize) -> usize {
        self.line_starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1)
    }

    fn line_content_end(&self, source: &str, line: usize) -> usize {
        let Some(next_start) = self.line_starts.get(line + 1).copied() else {
            return source.len();
        };
        let prefix = &source[..next_start];
        if prefix.ends_with("\r\n") {
            next_start - 2
        } else if prefix.ends_with(['\r', '\n']) {
            next_start - 1
        } else if prefix.ends_with(['\u{2028}', '\u{2029}']) {
            next_start - '\u{2028}'.len_utf8()
        } else {
            next_start
        }
    }
}

fn floor_char_boundary(source: &str, mut offset: usize) -> usize {
    offset = offset.min(source.len());
    while offset > 0 && !source.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

#[cfg(test)]
mod tests {
    use super::LineIndex;
    use tsp::Span;

    #[test]
    fn converts_utf16_positions_and_crlf_ranges() {
        let source = "let emoji = \"😀\"\r\nconst value = 1\r\n";
        let index = LineIndex::new(source);

        assert_eq!(index.position(source, 0), (0, 0));
        assert_eq!(index.position(source, source.find('😀').unwrap()), (0, 13));
        assert_eq!(
            index.position(source, source.find('😀').unwrap() + '😀'.len_utf8()),
            (0, 15)
        );
        assert_eq!(index.position(source, source.find('\n').unwrap()), (0, 16));
        assert_eq!(
            index.position(source, source.find("const").unwrap()),
            (1, 0)
        );

        assert_eq!(index.offset(source, 0, 13), source.find('😀').unwrap());
        assert_eq!(
            index.offset(source, 0, 14),
            source.find('😀').unwrap() + '😀'.len_utf8()
        );
        assert_eq!(index.offset(source, 1, 6), source.find("value").unwrap());
        assert_eq!(index.offset(source, 99, 99), source.len());

        assert_eq!(
            index.range(
                source,
                Span::new(
                    source.find("value").unwrap(),
                    source.find("value").unwrap() + 5
                )
            ),
            ((1, 6), (1, 11))
        );
    }

    #[test]
    fn handles_cr_unicode_separators_and_empty_utf8_ranges() {
        let source = "one\rTwo\u{2028}三\u{2029}😀";
        let index = LineIndex::new(source);

        assert_eq!(index.position(source, source.find("Two").unwrap()), (1, 0));
        assert_eq!(index.position(source, source.find('三').unwrap()), (2, 0));
        assert_eq!(index.position(source, source.find('😀').unwrap()), (3, 0));
        assert_eq!(
            index.range(source, Span::empty(source.find('😀').unwrap())),
            ((3, 0), (3, 2))
        );
    }
}
