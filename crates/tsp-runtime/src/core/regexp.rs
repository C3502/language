//! A compact, dependency-free regular-expression engine for TSP's `RegExp`.
//!
//! It operates on UTF-8 byte offsets and supports the core syntax used by
//! TSP: literals, classes, escapes, groups, alternation, anchors, and greedy
//! or lazy repetition. Case folding is Unicode-aware through `char`.

use std::fmt;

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
enum Expr {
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
enum Atom {
    Literal(char),
    Dot,
    Class(CharClass),
}

#[derive(Clone, Debug)]
struct CharClass {
    negated: bool,
    items: Vec<ClassItem>,
}

#[derive(Clone, Debug)]
enum ClassItem {
    Range(char, char),
    Set(ClassSet),
}

#[derive(Clone, Copy, Debug)]
enum ClassSet {
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Copy, Debug)]
enum Anchor {
    Start,
    End,
    WordBoundary(bool),
}

#[derive(Clone, Debug)]
pub struct Regex {
    expr: Expr,
    pub flags: Flags,
    captures: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    /// Capture zero is the whole match; unmatched groups are `None`.
    pub groups: Vec<Option<(usize, usize)>>,
}

#[derive(Clone)]
struct State {
    pos: usize,
    groups: Vec<Option<(usize, usize)>>,
}

impl Regex {
    pub fn compile(pattern: &str, flags: &str) -> Result<Self, RegexError> {
        let flags = Flags::parse(flags)?;
        let chars: Vec<char> = pattern.chars().collect();
        let mut parser = Parser {
            chars,
            at: 0,
            captures: 0,
        };
        let expr = parser.alternation()?;
        if parser.at != parser.chars.len() {
            return Err(RegexError::Pattern("unexpected ')'".to_string()));
        }
        Ok(Self {
            expr,
            flags,
            captures: parser.captures,
        })
    }

    pub fn source(&self, original: &str) -> String {
        if original.is_empty() {
            "(?:)".to_string()
        } else {
            original.to_string()
        }
    }

    pub fn exec(&self, input: &str, start: usize) -> Option<Match> {
        if start > input.len() || !input.is_char_boundary(start) {
            return None;
        }
        let starts: Vec<usize> = if self.flags.sticky {
            vec![start]
        } else {
            let mut positions = Vec::new();
            positions.push(start);
            positions.extend(
                input[start..]
                    .char_indices()
                    .map(|(offset, _)| start + offset)
                    .filter(|&offset| offset > start),
            );
            positions
        };
        let empty = vec![None; self.captures + 1];
        for position in starts {
            let mut states = vec![State {
                pos: position,
                groups: empty.clone(),
            }];
            states = self.match_expr(&self.expr, states, input);
            if let Some(mut state) = states.into_iter().next() {
                state.groups[0] = Some((position, state.pos));
                return Some(Match {
                    start: position,
                    end: state.pos,
                    groups: state.groups,
                });
            }
        }
        None
    }

    fn match_expr(&self, expr: &Expr, mut states: Vec<State>, input: &str) -> Vec<State> {
        match expr {
            Expr::Empty => states,
            Expr::Atom(atom) => {
                states.retain_mut(|state| {
                    let Some(ch) = input[state.pos..].chars().next() else {
                        return false;
                    };
                    if self.atom_matches(atom, ch) {
                        state.pos += ch.len_utf8();
                        true
                    } else {
                        false
                    }
                });
                states
            }
            Expr::Anchor(anchor) => {
                states.retain(|state| self.anchor_matches(*anchor, input, state.pos));
                states
            }
            Expr::Seq(items) => {
                for item in items {
                    states = self.match_expr(item, states, input);
                    if states.is_empty() {
                        break;
                    }
                }
                states
            }
            Expr::Alt(branches) => {
                let mut result = Vec::new();
                for branch in branches {
                    result.extend(self.match_expr(branch, states.clone(), input));
                }
                result
            }
            Expr::Group { index, node } => {
                let start_positions: Vec<usize> = states.iter().map(|s| s.pos).collect();
                let mut next = Vec::new();
                for (state, start) in states.into_iter().zip(start_positions) {
                    let mut matched = self.match_expr(node, vec![state], input);
                    if let Some(slot) = index {
                        for item in &mut matched {
                            item.groups[*slot] = Some((start, item.pos));
                        }
                    }
                    next.extend(matched);
                }
                next
            }
            Expr::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                let mut layers: Vec<Vec<State>> = vec![states];
                let limit = max.unwrap_or(u32::MAX);
                let mut count = 0;
                while count < limit {
                    let mut next = Vec::new();
                    for state in &layers[count as usize] {
                        let mut matched = self.match_expr(node, vec![state.clone()], input);
                        matched.retain(|candidate| candidate.pos != state.pos);
                        next.extend(matched);
                    }
                    if next.is_empty() {
                        break;
                    }
                    layers.push(next);
                    count += 1;
                }
                let mut result = Vec::new();
                if *greedy {
                    for (count, layer) in layers.into_iter().enumerate().rev() {
                        if count as u32 >= *min {
                            result.extend(layer);
                        }
                    }
                } else {
                    for (count, layer) in layers.into_iter().enumerate() {
                        if count as u32 >= *min {
                            result.extend(layer);
                        }
                    }
                }
                result
            }
        }
    }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    captures: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }
    fn take(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.at += 1;
        Some(ch)
    }
    fn alternation(&mut self) -> Result<Expr, RegexError> {
        let mut branches = vec![self.sequence()?];
        while self.peek() == Some('|') {
            self.at += 1;
            branches.push(self.sequence()?);
        }
        if branches.len() == 1 {
            Ok(branches.remove(0))
        } else {
            Ok(Expr::Alt(branches))
        }
    }
    fn sequence(&mut self) -> Result<Expr, RegexError> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            items.push(self.repetition()?);
        }
        if items.is_empty() {
            Ok(Expr::Empty)
        } else if items.len() == 1 {
            Ok(items.remove(0))
        } else {
            Ok(Expr::Seq(items))
        }
    }
    fn repetition(&mut self) -> Result<Expr, RegexError> {
        let node = self.atom()?;
        let (min, max) = match self.peek() {
            Some('*') => {
                self.at += 1;
                (0, None)
            }
            Some('+') => {
                self.at += 1;
                (1, None)
            }
            Some('?') => {
                self.at += 1;
                (0, Some(1))
            }
            Some('{') => self.quantifier()?,
            _ => return Ok(node),
        };
        let greedy = if self.peek() == Some('?') {
            self.at += 1;
            false
        } else {
            true
        };
        Ok(Expr::Repeat {
            node: Box::new(node),
            min,
            max,
            greedy,
        })
    }
    fn quantifier(&mut self) -> Result<(u32, Option<u32>), RegexError> {
        let save = self.at;
        self.at += 1;
        let Some(min) = self.number() else {
            self.at = save;
            return Err(RegexError::Pattern("invalid quantifier".into()));
        };
        let max = match self.peek() {
            Some('}') => {
                self.at += 1;
                Some(min)
            }
            Some(',') => {
                self.at += 1;
                let value = self.number();
                if self.take() != Some('}') {
                    self.at = save;
                    return Err(RegexError::Pattern("invalid quantifier".into()));
                }
                value
            }
            _ => {
                self.at = save;
                return Err(RegexError::Pattern("invalid quantifier".into()));
            }
        };
        if let Some(high) = max {
            if high < min {
                return Err(RegexError::Pattern("quantifier range out of order".into()));
            }
        }
        Ok((min, max))
    }
    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        let mut value: u32 = 0;
        while let Some(ch) = self.peek() {
            let Some(digit) = ch.to_digit(10) else {
                break;
            };
            value = value.checked_mul(10)?.checked_add(digit)?;
            self.at += 1;
        }
        if self.at == start {
            None
        } else {
            Some(value)
        }
    }
    fn atom(&mut self) -> Result<Expr, RegexError> {
        let ch = self
            .take()
            .ok_or_else(|| RegexError::Pattern("unexpected end".into()))?;
        match ch {
            '(' => {
                let index = if self.peek() == Some('?') {
                    self.at += 1;
                    if self.take() != Some(':') {
                        return Err(RegexError::Pattern("unsupported group".into()));
                    }
                    None
                } else {
                    self.captures += 1;
                    Some(self.captures)
                };
                let node = self.alternation()?;
                if self.take() != Some(')') {
                    return Err(RegexError::Pattern("missing ')'".into()));
                }
                Ok(Expr::Group {
                    index,
                    node: Box::new(node),
                })
            }
            '[' => Ok(Expr::Atom(Atom::Class(self.class()?))),
            '.' => Ok(Expr::Atom(Atom::Dot)),
            '^' => Ok(Expr::Anchor(Anchor::Start)),
            '$' => Ok(Expr::Anchor(Anchor::End)),
            '\\' => Ok(self.escape()?),
            '*' | '+' | '?' | '{' | '}' => Err(RegexError::Pattern("nothing to repeat".into())),
            ')' => Err(RegexError::Pattern("unexpected ')'".into())),
            _ => Ok(Expr::Atom(Atom::Literal(ch))),
        }
    }
    fn escape(&mut self) -> Result<Expr, RegexError> {
        let ch = self
            .take()
            .ok_or_else(|| RegexError::Pattern("trailing escape".into()))?;
        Ok(match ch {
            'b' => Expr::Anchor(Anchor::WordBoundary(true)),
            'B' => Expr::Anchor(Anchor::WordBoundary(false)),
            'd' | 'D' | 'w' | 'W' | 's' | 'S' => Expr::Atom(Atom::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Set(match ch {
                    'd' => ClassSet::Digit(false),
                    'D' => ClassSet::Digit(true),
                    'w' => ClassSet::Word(false),
                    'W' => ClassSet::Word(true),
                    's' => ClassSet::Space(false),
                    _ => ClassSet::Space(true),
                })],
            })),
            'n' => literal('\n'),
            'r' => literal('\r'),
            't' => literal('\t'),
            _ => literal(ch),
        })
    }
    fn class(&mut self) -> Result<CharClass, RegexError> {
        let negated = if self.peek() == Some('^') {
            self.at += 1;
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let ch = self
                .take()
                .ok_or_else(|| RegexError::Pattern("unterminated class".into()))?;
            if ch == ']' && !first {
                break;
            }
            first = false;
            let item = if ch == '\\' {
                let escape = self
                    .take()
                    .ok_or_else(|| RegexError::Pattern("trailing escape".into()))?;
                match escape {
                    'd' => ClassItem::Set(ClassSet::Digit(false)),
                    'D' => ClassItem::Set(ClassSet::Digit(true)),
                    'w' => ClassItem::Set(ClassSet::Word(false)),
                    'W' => ClassItem::Set(ClassSet::Word(true)),
                    's' => ClassItem::Set(ClassSet::Space(false)),
                    'S' => ClassItem::Set(ClassSet::Space(true)),
                    'n' => ClassItem::Range('\n', '\n'),
                    'r' => ClassItem::Range('\r', '\r'),
                    't' => ClassItem::Range('\t', '\t'),
                    other => ClassItem::Range(other, other),
                }
            } else {
                ClassItem::Range(ch, ch)
            };
            if let ClassItem::Range(low, low_hi) = item {
                if low == low_hi
                    && self.peek() == Some('-')
                    && self.chars.get(self.at + 1) != Some(&']')
                {
                    self.at += 1;
                    let high = self
                        .take()
                        .ok_or_else(|| RegexError::Pattern("unterminated range".into()))?;
                    let high = if high == '\\' {
                        self.take()
                            .ok_or_else(|| RegexError::Pattern("trailing escape".into()))?
                    } else {
                        high
                    };
                    if high < low {
                        return Err(RegexError::Pattern("class range out of order".into()));
                    }
                    items.push(ClassItem::Range(low, high));
                    continue;
                }
            }
            items.push(item);
        }
        Ok(CharClass { negated, items })
    }
}

fn literal(ch: char) -> Expr {
    Expr::Atom(Atom::Literal(ch))
}

impl Regex {
    fn atom_matches(&self, atom: &Atom, ch: char) -> bool {
        match atom {
            Atom::Literal(want) => self.eq_char(*want, ch),
            Atom::Dot => self.flags.dot_all || ch != '\n',
            Atom::Class(class) => {
                let found = class.items.iter().any(|item| match item {
                    ClassItem::Range(low, high) => {
                        if self.flags.ignore_case {
                            let value = ch.to_lowercase().next().unwrap_or(ch);
                            let lower = low.to_lowercase().next().unwrap_or(*low);
                            let upper = high.to_lowercase().next().unwrap_or(*high);
                            lower <= value && value <= upper
                        } else {
                            *low <= ch && ch <= *high
                        }
                    }
                    ClassItem::Set(set) => class_set_matches(*set, ch),
                });
                class.negated != found
            }
        }
    }
    fn eq_char(&self, left: char, right: char) -> bool {
        left == right || (self.flags.ignore_case && left.to_lowercase().eq(right.to_lowercase()))
    }
    fn anchor_matches(&self, anchor: Anchor, input: &str, pos: usize) -> bool {
        let prev = input[..pos].chars().next_back();
        let next = input[pos..].chars().next();
        match anchor {
            Anchor::Start => pos == 0 || (self.flags.multiline && prev == Some('\n')),
            Anchor::End => pos == input.len() || (self.flags.multiline && next == Some('\n')),
            Anchor::WordBoundary(positive) => {
                let a = prev.is_some_and(is_word);
                let b = next.is_some_and(is_word);
                (a != b) == positive
            }
        }
    }
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}
fn class_set_matches(set: ClassSet, ch: char) -> bool {
    match set {
        ClassSet::Digit(negated) => ch.is_ascii_digit() != negated,
        ClassSet::Word(negated) => (ch.is_alphanumeric() || ch == '_') != negated,
        ClassSet::Space(negated) => ch.is_whitespace() != negated,
    }
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii_punctuation() || ch.is_whitespace() {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}
