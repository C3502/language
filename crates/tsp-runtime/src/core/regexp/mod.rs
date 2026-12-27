//! A compact, dependency-free regular-expression engine for TSP's `RegExp`.
//!
//! Patterns, flags, and subjects are decoded from canonical WTF-8 into UTF-16
//! code units before parsing or matching. All public offsets remain UTF-16
//! code-unit indexes, matching ECMAScript.

use std::fmt;

mod case_fold;
mod engine;
mod parser;
pub(crate) mod wtf8;

pub use engine::Regex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub has_indices: bool,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub unicode_sets: bool,
    pub sticky: bool,
}

impl Flags {
    pub fn parse(text: &str) -> Result<Self, RegexError> {
        let units: Vec<u16> = text.encode_utf16().collect();
        Self::parse_units(&units)
    }

    pub(crate) fn parse_units(units: &[u16]) -> Result<Self, RegexError> {
        let mut flags = Self::default();
        for &unit in units {
            let flag = char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}');
            let slot = match flag {
                'd' => &mut flags.has_indices,
                'g' => &mut flags.global,
                'i' => &mut flags.ignore_case,
                'm' => &mut flags.multiline,
                's' => &mut flags.dot_all,
                'u' => &mut flags.unicode,
                'v' => &mut flags.unicode_sets,
                'y' => &mut flags.sticky,
                _ => return Err(RegexError::Flag(flag)),
            };
            if *slot {
                return Err(RegexError::Flag(flag));
            }
            *slot = true;
        }
        if flags.unicode && flags.unicode_sets {
            return Err(RegexError::Flag('u'));
        }
        Ok(flags)
    }

    pub fn unicode_mode(&self) -> bool {
        self.unicode || self.unicode_sets
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for (enabled, flag) in [
            (self.has_indices, 'd'),
            (self.global, 'g'),
            (self.ignore_case, 'i'),
            (self.multiline, 'm'),
            (self.dot_all, 's'),
            (self.unicode, 'u'),
            (self.unicode_sets, 'v'),
            (self.sticky, 'y'),
        ] {
            if enabled {
                out.push(flag);
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegexError {
    Flag(char),
    Pattern(String),
}

impl fmt::Display for RegexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flag(flag) => write!(f, "invalid regular expression flag: {flag}"),
            Self::Pattern(message) => write!(f, "invalid regular expression: {message}"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Empty,
    Alt(Vec<Expr>),
    Seq(Vec<Expr>),
    Repeat {
        node: Box<Expr>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
    Group {
        index: Option<usize>,
        node: Box<Expr>,
    },
    Lookaround {
        positive: bool,
        behind: bool,
        node: Box<Expr>,
    },
    Backref(usize),
    NamedBackref(Vec<usize>),
    NamedRef(String),
    NumericRef(usize),
    Atom(Atom),
    Anchor(Anchor),
}

#[derive(Clone, Debug)]
pub(crate) enum Atom {
    /// A UTF-16 code unit in legacy mode, or a Unicode scalar value (possibly
    /// a lone surrogate code unit) in `u`/`v` mode.
    Literal(u32),
    Dot,
    Class(CharClass),
    StringSet(Vec<Vec<u32>>),
}

#[derive(Clone, Debug)]
pub(crate) struct CharClass {
    pub(crate) negated: bool,
    pub(crate) expr: ClassExpr,
}

#[derive(Clone, Debug)]
pub(crate) enum ClassExpr {
    Union(Vec<ClassItem>),
    Intersection(Vec<ClassItem>),
    Subtraction(Vec<ClassItem>),
}

#[derive(Clone, Debug)]
pub(crate) enum ClassItem {
    Range(u32, u32),
    Set(ClassSet),
    Class(CharClass),
    String(Vec<u32>),
}

#[derive(Clone, Debug)]
pub(crate) enum ClassSet {
    Digit(bool),
    Word(bool),
    Space(bool),
    Property(String, bool),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Anchor {
    Start,
    End,
    WordBoundary(bool),
}

#[derive(Clone, Debug)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    /// Capture zero is the whole match; unmatched groups are `None`.
    pub groups: Vec<Option<(usize, usize)>>,
    /// Result of `AdvanceStringIndex` after this match (equal to `end` for a
    /// non-empty match, or the next cursor after an empty match).
    pub next_index: usize,
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ".*+?^${}()|[]\\".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Escapes a UTF-16 string without repairing lone surrogates.  This is kept
/// separate from [`escape`] because the C ABI carries canonical WTF-8, which
/// may losslessly contain surrogate code units that Rust `str` cannot hold.
fn push_hex(out: &mut Vec<u16>, value: u16, digits: usize) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for shift in (0..digits).rev().map(|i| i * 4) {
        out.push(u16::from(HEX[((value >> shift) & 0xF) as usize]));
    }
}

fn push_x(out: &mut Vec<u16>, value: u16) {
    out.extend_from_slice(&[b'\\' as u16, b'x' as u16]);
    push_hex(out, value, 2);
}

fn push_u(out: &mut Vec<u16>, value: u16) {
    out.extend_from_slice(&[b'\\' as u16, b'u' as u16]);
    push_hex(out, value, 4);
}

/// TC39 `RegExp.escape` over UTF-16 code units.
pub fn escape_units(units: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if (0xD800..=0xDBFF).contains(&unit)
            && units
                .get(index + 1)
                .is_some_and(|next| (0xDC00..=0xDFFF).contains(next))
        {
            out.push(unit);
            out.push(units[index + 1]);
            index += 2;
            continue;
        }
        if (0xD800..=0xDFFF).contains(&unit) {
            push_u(&mut out, unit);
            index += 1;
            continue;
        }
        let ch = char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}');
        if index == 0 && ch.is_ascii_alphanumeric() {
            push_x(&mut out, unit);
        } else if matches!(
            ch,
            '^' | '$'
                | '\\'
                | '.'
                | '*'
                | '+'
                | '?'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '|'
                | '/'
        ) {
            out.push(b'\\' as u16);
            out.push(unit);
        } else if matches!(unit, 0x09..=0x0D) {
            out.extend_from_slice(&[
                b'\\' as u16,
                match unit {
                    0x09 => b't',
                    0x0A => b'n',
                    0x0B => b'v',
                    0x0C => b'f',
                    _ => b'r',
                } as u16,
            ]);
        } else if matches!(unit, 0x20 | 0xA0)
            || matches!(
                unit,
                0x2C | 0x2D
                    | 0x3D
                    | 0x3C
                    | 0x3E
                    | 0x23
                    | 0x26
                    | 0x21
                    | 0x25
                    | 0x3A
                    | 0x3B
                    | 0x40
                    | 0x7E
                    | 0x27
                    | 0x60
                    | 0x22
            )
        {
            push_x(&mut out, unit);
        } else if matches!(
            unit,
            0xFEFF | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000 | 0x2028 | 0x2029
        ) {
            push_u(&mut out, unit);
        } else {
            out.push(unit);
        }
        index += 1;
    }
    out
}

/// ECMAScript `EscapeRegExpPattern`, used for the observable `source` field.
pub(crate) fn escape_pattern_units(units: &[u16]) -> Vec<u16> {
    if units.is_empty() {
        return "(?:)".encode_utf16().collect();
    }
    let mut out = Vec::with_capacity(units.len());
    let mut class_depth = 0usize;
    let mut escaped = false;
    for &unit in units {
        if matches!(unit, 0x0A | 0x0D | 0x2028 | 0x2029) {
            if escaped && out.last() == Some(&(b'\\' as u16)) {
                out.pop();
            }
            match unit {
                0x0A => out.extend_from_slice(
                    b"\\n"
                        .iter()
                        .map(|b| u16::from(*b))
                        .collect::<Vec<_>>()
                        .as_slice(),
                ),
                0x0D => out.extend_from_slice(
                    b"\\r"
                        .iter()
                        .map(|b| u16::from(*b))
                        .collect::<Vec<_>>()
                        .as_slice(),
                ),
                0x2028 => out.extend_from_slice(
                    b"\\u2028"
                        .iter()
                        .map(|b| u16::from(*b))
                        .collect::<Vec<_>>()
                        .as_slice(),
                ),
                _ => out.extend_from_slice(
                    b"\\u2029"
                        .iter()
                        .map(|b| u16::from(*b))
                        .collect::<Vec<_>>()
                        .as_slice(),
                ),
            }
            escaped = false;
            continue;
        }
        if escaped {
            out.push(unit);
            escaped = false;
            continue;
        }
        if unit == b'\\' as u16 {
            out.push(unit);
            escaped = true;
            continue;
        }
        if unit == b'[' as u16 {
            class_depth += 1;
        } else if unit == b']' as u16 && class_depth != 0 {
            class_depth -= 1;
        } else if unit == b'/' as u16 && class_depth == 0 {
            out.push(b'\\' as u16);
        }
        out.push(unit);
    }
    out
}
