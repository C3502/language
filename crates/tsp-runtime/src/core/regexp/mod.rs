//! A compact, dependency-free regular-expression engine for TSP's `RegExp`.

use std::fmt;

mod engine;
mod parser;

pub use engine::Regex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub ignore_case: bool,
    pub global: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub sticky: bool,
}

impl Flags {
    pub fn parse(text: &str) -> Result<Self, RegexError> {
        let mut flags = Self::default();
        for flag in text.chars() {
            let slot = match flag {
                'g' => &mut flags.global,
                'i' => &mut flags.ignore_case,
                'm' => &mut flags.multiline,
                's' => &mut flags.dot_all,
                'u' => &mut flags.unicode,
                'y' => &mut flags.sticky,
                _ => return Err(RegexError::Flag(flag)),
            };
            if *slot {
                return Err(RegexError::Flag(flag));
            }
            *slot = true;
        }
        Ok(flags)
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for (enabled, flag) in [
            (self.global, 'g'),
            (self.ignore_case, 'i'),
            (self.multiline, 'm'),
            (self.dot_all, 's'),
            (self.unicode, 'u'),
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
    Atom(Atom),
    Anchor(Anchor),
}

#[derive(Clone, Debug)]
pub(crate) enum Atom {
    Literal(char),
    Dot,
    Class(CharClass),
}

#[derive(Clone, Debug)]
pub(crate) struct CharClass {
    pub(crate) negated: bool,
    pub(crate) items: Vec<ClassItem>,
}

#[derive(Clone, Debug)]
pub(crate) enum ClassItem {
    Range(char, char),
    Set(ClassSet),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ClassSet {
    Digit(bool),
    Word(bool),
    Space(bool),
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
}

pub(crate) struct Parser {
    pub(crate) chars: Vec<char>,
    pub(crate) at: usize,
    pub(crate) captures: usize,
    pub(crate) depth: usize,
    pub(crate) nodes: usize,
}

pub(crate) fn literal(ch: char) -> Expr {
    Expr::Atom(Atom::Literal(ch))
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
