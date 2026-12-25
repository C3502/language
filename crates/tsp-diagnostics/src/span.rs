//! Source locations: file ids, byte spans, and 1-based line/column positions.

/// Identifies a source file registered in a [`crate::SourceMap`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceId(pub u32);

/// A half-open byte range `[start, end)` within a source file.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub source: SourceId,
    pub start: u32,
    pub end: u32,
}

impl Span {
    /// Creates a span, normalizing reversed bounds so that `start <= end`.
    pub fn new(source: SourceId, start: u32, end: u32) -> Self {
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        Self { source, start, end }
    }

    /// Creates an empty span pointing at `offset`.
    pub fn empty(source: SourceId, offset: u32) -> Self {
        Self {
            source,
            start: offset,
            end: offset,
        }
    }

    /// Returns the smallest span covering both `self` and `other`.
    ///
    /// Spans from different source files cannot be merged, so in that case
    /// `self` is returned unchanged.
    pub fn merge(self, other: Self) -> Self {
        if self.source != other.source {
            return self;
        }
        Self::new(
            self.source,
            self.start.min(other.start),
            self.end.max(other.end),
        )
    }

    /// Length of the span in bytes.
    pub fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    /// Returns `true` when the span covers no bytes.
    pub fn is_empty(self) -> bool {
        self.start >= self.end
    }
}

/// A 1-based line and column position, with columns counted in Unicode scalar values.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LineCol {
    pub line: u32,
    pub column: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_basics() {
        let source = SourceId(0);
        let span = Span::new(source, 10, 20);
        assert_eq!(span.len(), 10);
        assert!(!span.is_empty());

        let empty = Span::empty(source, 7);
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert_eq!(empty.start, 7);
        assert_eq!(empty.end, 7);
    }

    #[test]
    fn span_new_normalizes_reversed_bounds() {
        let span = Span::new(SourceId(1), 20, 10);
        assert_eq!((span.start, span.end), (10, 20));
    }

    #[test]
    fn span_merge_covers_both() {
        let source = SourceId(0);
        let left = Span::new(source, 2, 8);
        let right = Span::new(source, 5, 12);
        assert_eq!(left.merge(right), Span::new(source, 2, 12));

        let disjoint = Span::new(source, 20, 25);
        assert_eq!(left.merge(disjoint), Span::new(source, 2, 25));

        let inner = Span::new(source, 3, 4);
        assert_eq!(left.merge(inner), left);
    }

    #[test]
    fn span_merge_across_sources_keeps_left() {
        let left = Span::new(SourceId(0), 2, 8);
        let right = Span::new(SourceId(1), 5, 12);
        assert_eq!(left.merge(right), left);
        assert_eq!(right.merge(left), right);
    }
}
