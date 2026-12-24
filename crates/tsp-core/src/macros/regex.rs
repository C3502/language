//! Macros: a small ECMAScript-flavoured regular expression engine.
//!
//! The macro evaluator has no external regex dependency, so `RegExp` values are
//! backed by this self-contained backtracking engine. Matching operates on
//! Unicode scalar values while capture offsets are reported in UTF-16 code
//! units, mirroring JavaScript's `lastIndex` and match `index` semantics.

use crate::annotations::Utf16String;
use std::collections::HashSet;
use std::rc::Rc;

const MAX_REGEX_STEPS: usize = 2_000_000;

#[derive(Debug, Clone)]
pub(crate) struct MacroRegExp {
    pub(super) source: String,
    pub(super) dot_all: bool,
    pub(super) global: bool,
    pub(super) has_indices: bool,
    pub(super) ignore_case: bool,
    pub(super) multiline: bool,
    pub(super) sticky: bool,
    pub(super) unicode: bool,
    pub(super) unicode_sets: bool,
    pub(super) last_index: usize,
    program: Rc<Vec<Inst>>,
    group_count: usize,
    group_names: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub(crate) struct MacroRegExpMatch {
    pub(super) input: Utf16String,
    /// Capture ranges in UTF-16 code units; index `0` is the whole match.
    pub(super) captures: Vec<Option<(usize, usize)>>,
    pub(super) named: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Copy, Default)]
struct RegExpFlags {
    dot_all: bool,
    global: bool,
    has_indices: bool,
    ignore_case: bool,
    multiline: bool,
    sticky: bool,
    unicode: bool,
    unicode_sets: bool,
}

#[derive(Debug, Clone)]
enum Inst {
    Char(char),
    Any,
    Class(CharClass),
    Start,
    End,
    WordBoundary(bool),
    Backref(usize),
    Save(usize),
    Split {
        first: usize,
        second: usize,
        prefer_first: bool,
    },
    Jump(usize),
    Lookahead {
        positive: bool,
        program: Rc<Vec<Inst>>,
    },
    Match,
}

#[derive(Debug, Clone, Copy)]
enum ClassKind {
    Digit,
    NotDigit,
    Word,
    NotWord,
    Space,
    NotSpace,
}

impl ClassKind {
    fn matches(self, ch: char) -> bool {
        match self {
            Self::Digit => ch.is_ascii_digit(),
            Self::NotDigit => !ch.is_ascii_digit(),
            Self::Word => is_word_char(ch),
            Self::NotWord => !is_word_char(ch),
            Self::Space => is_space_char(ch),
            Self::NotSpace => !is_space_char(ch),
        }
    }
}

#[derive(Debug, Clone)]
struct CharClass {
    negated: bool,
    ranges: Vec<(char, char)>,
    classes: Vec<ClassKind>,
}

impl CharClass {
    fn matches(&self, ch: char, ignore_case: bool) -> bool {
        let mut candidates = vec![ch];
        if ignore_case {
            for variant in ch.to_lowercase().chain(ch.to_uppercase()) {
                if !candidates.contains(&variant) {
                    candidates.push(variant);
                }
            }
        }
        let inner = |candidate: char| {
            self.classes.iter().any(|kind| kind.matches(candidate))
                || self
                    .ranges
                    .iter()
                    .any(|(start, end)| *start <= candidate && candidate <= *end)
        };
        if self.negated {
            !candidates.iter().copied().any(inner)
        } else {
            candidates.iter().copied().any(inner)
        }
    }
}

#[derive(Debug, Clone)]
enum RegNode {
    Empty,
    Literal(char),
    Dot,
    Class(CharClass),
    Start,
    End,
    WordBoundary(bool),
    Backref(usize),
    Sequence(Vec<RegNode>),
    Alternation(Vec<RegNode>),
    Group {
        index: Option<usize>,
        node: Box<RegNode>,
    },
    Lookahead {
        positive: bool,
        node: Box<RegNode>,
    },
    Repeat {
        node: Box<RegNode>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
}

fn is_line_terminator(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_space_char(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

fn char_eq(left: char, right: char, ignore_case: bool) -> bool {
    if left == right {
        return true;
    }
    if !ignore_case {
        return false;
    }
    left.to_lowercase().eq(right.to_lowercase())
}

impl MacroRegExp {
    pub(super) fn compile(pattern: &str, flags: &str) -> Result<Self, String> {
        let parsed_flags = RegExpFlags::parse(flags)?;
        let chars: Vec<char> = pattern.chars().collect();
        let mut parser = Parser {
            chars: &chars,
            pos: 0,
            group_count: 0,
            group_names: Vec::new(),
        };
        let node = parser.parse_pattern()?;
        if parser.pos != chars.len() {
            return Err(format!(
                "invalid regular expression `{pattern}`: unexpected `{}`",
                chars[parser.pos]
            ));
        }
        let group_count = parser.group_count;
        let mut program = Vec::new();
        program.push(Inst::Save(0));
        compile_node(&node, &mut program, group_count)?;
        program.push(Inst::Save(1));
        program.push(Inst::Match);
        Ok(Self {
            source: pattern.to_owned(),
            dot_all: parsed_flags.dot_all,
            global: parsed_flags.global,
            has_indices: parsed_flags.has_indices,
            ignore_case: parsed_flags.ignore_case,
            multiline: parsed_flags.multiline,
            sticky: parsed_flags.sticky,
            unicode: parsed_flags.unicode,
            unicode_sets: parsed_flags.unicode_sets,
            last_index: 0,
            program: Rc::new(program),
            group_count,
            group_names: parser.group_names,
        })
    }

    pub(super) fn flags_string(&self) -> String {
        let mut text = String::new();
        if self.has_indices {
            text.push('d');
        }
        if self.global {
            text.push('g');
        }
        if self.ignore_case {
            text.push('i');
        }
        if self.multiline {
            text.push('m');
        }
        if self.dot_all {
            text.push('s');
        }
        if self.unicode {
            text.push('u');
        }
        if self.unicode_sets {
            text.push('v');
        }
        if self.sticky {
            text.push('y');
        }
        text
    }

    pub(super) fn source_display(&self) -> String {
        if self.source.is_empty() {
            "(?:)".to_owned()
        } else {
            self.source.clone()
        }
    }

    pub(super) fn display(&self) -> String {
        format!("/{}/{}", self.source_display(), self.flags_string())
    }

    pub(super) fn set_last_index(&mut self, value: usize) {
        self.last_index = value;
    }

    pub(super) fn exec(&mut self, input: &Utf16String) -> Option<Rc<MacroRegExpMatch>> {
        let uses_cursor = self.global || self.sticky;
        let total_units = input.units().len();
        let start_units = if uses_cursor { self.last_index } else { 0 };
        let result = if uses_cursor && start_units > total_units {
            None
        } else {
            self.find_from(input, start_units)
        };
        if uses_cursor {
            self.last_index = match &result {
                Some(found) => found.captures[0].map_or(0, |(_, end)| end),
                None => 0,
            };
        }
        result
    }

    pub(super) fn find_from(
        &self,
        input: &Utf16String,
        start_units: usize,
    ) -> Option<Rc<MacroRegExpMatch>> {
        let (chars, offsets) = utf16_chars(input);
        let total_units = *offsets.last().unwrap_or(&0);
        if start_units > total_units {
            return None;
        }
        let start_char = offsets.partition_point(|offset| *offset < start_units);
        let last_start = if self.sticky { start_char } else { chars.len() };
        if start_char > chars.len() {
            return None;
        }
        let mut budget = MAX_REGEX_STEPS;
        for start in start_char..=last_start {
            if let Some((end_char, slots)) = run_program(
                &self.program,
                &chars,
                start,
                &self.flags(),
                self.group_count,
                &mut budget,
            ) {
                let mut captures = Vec::with_capacity(self.group_count + 1);
                for index in 0..=self.group_count {
                    let open = slots.get(index * 2).copied().flatten();
                    let close = slots.get(index * 2 + 1).copied().flatten();
                    captures.push(match (open, close) {
                        (Some(open), Some(close)) if open <= close => {
                            Some((offsets[open], offsets[close]))
                        }
                        _ => None,
                    });
                }
                let _ = end_char;
                return Some(Rc::new(MacroRegExpMatch {
                    input: input.clone(),
                    captures,
                    named: self.group_names.clone(),
                }));
            }
        }
        None
    }

    fn flags(&self) -> RegExpFlags {
        RegExpFlags {
            dot_all: self.dot_all,
            global: self.global,
            has_indices: self.has_indices,
            ignore_case: self.ignore_case,
            multiline: self.multiline,
            sticky: self.sticky,
            unicode: self.unicode,
            unicode_sets: self.unicode_sets,
        }
    }
}

impl RegExpFlags {
    fn parse(flags: &str) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut seen = HashSet::new();
        for ch in flags.chars() {
            if !seen.insert(ch) {
                return Err(format!(
                    "invalid regular expression flags: duplicate `{ch}`"
                ));
            }
            match ch {
                'd' => parsed.has_indices = true,
                'g' => parsed.global = true,
                'i' => parsed.ignore_case = true,
                'm' => parsed.multiline = true,
                's' => parsed.dot_all = true,
                'u' => parsed.unicode = true,
                'v' => parsed.unicode_sets = true,
                'y' => parsed.sticky = true,
                _ => return Err(format!("invalid regular expression flag `{ch}`")),
            }
        }
        if parsed.unicode && parsed.unicode_sets {
            return Err(
                "invalid regular expression flags: `u` and `v` are mutually exclusive".to_owned(),
            );
        }
        Ok(parsed)
    }
}

fn utf16_chars(input: &Utf16String) -> (Vec<char>, Vec<usize>) {
    let units = input.units();
    let mut chars = Vec::new();
    let mut offsets = Vec::new();
    let mut offset = 0usize;
    for decoded in char::decode_utf16(units.iter().copied()) {
        let ch = match decoded {
            Ok(ch) => ch,
            Err(error) => char::from_u32(error.unpaired_surrogate() as u32).unwrap_or('\u{fffd}'),
        };
        offsets.push(offset);
        chars.push(ch);
        offset += ch.len_utf16();
    }
    offsets.push(offset);
    (chars, offsets)
}

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
    group_count: usize,
    group_names: Vec<(String, usize)>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn eat(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_pattern(&mut self) -> Result<RegNode, String> {
        let node = self.parse_alternation()?;
        if self.peek() == Some(')') {
            return Err("invalid regular expression: unmatched `)`".to_owned());
        }
        Ok(node)
    }

    fn parse_alternation(&mut self) -> Result<RegNode, String> {
        let mut branches = vec![self.parse_sequence()?];
        while self.eat('|') {
            branches.push(self.parse_sequence()?);
        }
        if branches.len() == 1 {
            Ok(branches.remove(0))
        } else {
            Ok(RegNode::Alternation(branches))
        }
    }

    fn parse_sequence(&mut self) -> Result<RegNode, String> {
        let mut nodes = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            nodes.push(self.parse_quantified()?);
        }
        Ok(match nodes.len() {
            0 => RegNode::Empty,
            1 => nodes.remove(0),
            _ => RegNode::Sequence(nodes),
        })
    }

    fn parse_quantified(&mut self) -> Result<RegNode, String> {
        let atom = self.parse_atom()?;
        let (min, max) = match self.peek() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => match self.try_parse_braced_quantifier()? {
                Some(bounds) => bounds,
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        let greedy = !self.eat('?');
        if matches!(self.peek(), Some('*' | '+' | '?')) {
            return Err("invalid regular expression: nothing to repeat".to_owned());
        }
        Ok(RegNode::Repeat {
            node: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    fn try_parse_braced_quantifier(&mut self) -> Result<Option<(u32, Option<u32>)>, String> {
        let saved = self.pos;
        self.pos += 1; // consume '{'
        let Some(min) = self.parse_decimal() else {
            self.pos = saved;
            return Ok(None);
        };
        if self.eat('}') {
            return Ok(Some((min, Some(min))));
        }
        if !self.eat(',') {
            self.pos = saved;
            return Ok(None);
        }
        if self.eat('}') {
            return Ok(Some((min, None)));
        }
        let Some(max) = self.parse_decimal() else {
            self.pos = saved;
            return Ok(None);
        };
        if !self.eat('}') {
            self.pos = saved;
            return Ok(None);
        }
        if max < min {
            return Err("invalid regular expression: quantifier range out of order".to_owned());
        }
        Ok(Some((min, Some(max))))
    }

    fn parse_decimal(&mut self) -> Option<u32> {
        let start = self.pos;
        let mut value: u32 = 0;
        while let Some(ch) = self.peek() {
            if !ch.is_ascii_digit() {
                break;
            }
            value = value
                .saturating_mul(10)
                .saturating_add(ch as u32 - '0' as u32);
            self.pos += 1;
        }
        (self.pos > start).then_some(value)
    }

    fn parse_atom(&mut self) -> Result<RegNode, String> {
        let ch = self
            .next()
            .ok_or_else(|| "invalid regular expression: unexpected end".to_owned())?;
        match ch {
            '(' => {
                if self.eat('?') {
                    if self.eat(':') {
                        let node = self.parse_alternation()?;
                        self.expect(')')?;
                        return Ok(RegNode::Group {
                            index: None,
                            node: Box::new(node),
                        });
                    }
                    if self.eat('=') {
                        let node = self.parse_alternation()?;
                        self.expect(')')?;
                        return Ok(RegNode::Lookahead {
                            positive: true,
                            node: Box::new(node),
                        });
                    }
                    if self.eat('!') {
                        let node = self.parse_alternation()?;
                        self.expect(')')?;
                        return Ok(RegNode::Lookahead {
                            positive: false,
                            node: Box::new(node),
                        });
                    }
                    if self.eat('<') {
                        if matches!(self.peek(), Some('=' | '!')) {
                            return Err("invalid regular expression: lookbehind is not supported"
                                .to_owned());
                        }
                        let name = self.parse_group_name()?;
                        self.group_count += 1;
                        let index = self.group_count;
                        self.group_names.push((name, index));
                        let node = self.parse_alternation()?;
                        self.expect(')')?;
                        return Ok(RegNode::Group {
                            index: Some(index),
                            node: Box::new(node),
                        });
                    }
                    return Err("invalid regular expression: unsupported group syntax".to_owned());
                }
                self.group_count += 1;
                let index = self.group_count;
                let node = self.parse_alternation()?;
                self.expect(')')?;
                Ok(RegNode::Group {
                    index: Some(index),
                    node: Box::new(node),
                })
            }
            '[' => self.parse_class(),
            '.' => Ok(RegNode::Dot),
            '^' => Ok(RegNode::Start),
            '$' => Ok(RegNode::End),
            '\\' => self.parse_escape(),
            '*' | '+' | '?' => Err("invalid regular expression: nothing to repeat".to_owned()),
            other => Ok(RegNode::Literal(other)),
        }
    }

    fn parse_group_name(&mut self) -> Result<String, String> {
        let mut name = String::new();
        while let Some(ch) = self.peek() {
            if ch == '>' {
                self.pos += 1;
                if name.is_empty() {
                    return Err("invalid regular expression: empty group name".to_owned());
                }
                return Ok(name);
            }
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '$' {
                name.push(ch);
                self.pos += 1;
            } else {
                return Err("invalid regular expression: invalid group name".to_owned());
            }
        }
        Err("invalid regular expression: unterminated group name".to_owned())
    }

    fn expect(&mut self, expected: char) -> Result<(), String> {
        if self.eat(expected) {
            Ok(())
        } else {
            Err(format!("invalid regular expression: expected `{expected}`"))
        }
    }

    fn parse_class(&mut self) -> Result<RegNode, String> {
        let negated = self.eat('^');
        let mut class = CharClass {
            negated,
            ranges: Vec::new(),
            classes: Vec::new(),
        };
        let mut first = true;
        loop {
            let Some(ch) = self.peek() else {
                return Err("invalid regular expression: unterminated character class".to_owned());
            };
            if ch == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            let atom = self.parse_class_atom()?;
            match atom {
                ClassAtom::Kind(kind) => class.classes.push(kind),
                ClassAtom::Char(start) => {
                    if self.peek() == Some('-')
                        && self.chars.get(self.pos + 1).is_some_and(|ch| *ch != ']')
                    {
                        self.pos += 1;
                        let end = match self.parse_class_atom()? {
                            ClassAtom::Char(end) => end,
                            ClassAtom::Kind(kind) => {
                                class.classes.push(kind);
                                continue;
                            }
                        };
                        if end < start {
                            return Err(
                                "invalid regular expression: character class range out of order"
                                    .to_owned(),
                            );
                        }
                        class.ranges.push((start, end));
                    } else {
                        class.ranges.push((start, start));
                    }
                }
            }
        }
        Ok(RegNode::Class(class))
    }

    fn parse_class_atom(&mut self) -> Result<ClassAtom, String> {
        let ch = self
            .next()
            .ok_or_else(|| "invalid regular expression: unterminated character class".to_owned())?;
        if ch != '\\' {
            return Ok(ClassAtom::Char(ch));
        }
        let escaped = self
            .next()
            .ok_or_else(|| "invalid regular expression: trailing backslash".to_owned())?;
        Ok(match escaped {
            'd' => ClassAtom::Kind(ClassKind::Digit),
            'D' => ClassAtom::Kind(ClassKind::NotDigit),
            'w' => ClassAtom::Kind(ClassKind::Word),
            'W' => ClassAtom::Kind(ClassKind::NotWord),
            's' => ClassAtom::Kind(ClassKind::Space),
            'S' => ClassAtom::Kind(ClassKind::NotSpace),
            'n' => ClassAtom::Char('\n'),
            'r' => ClassAtom::Char('\r'),
            't' => ClassAtom::Char('\t'),
            'f' => ClassAtom::Char('\u{0c}'),
            'v' => ClassAtom::Char('\u{0b}'),
            '0' => ClassAtom::Char('\0'),
            'b' => ClassAtom::Char('\u{08}'),
            'x' => ClassAtom::Char(self.parse_hex(2)?),
            'u' => ClassAtom::Char(self.parse_unicode_escape()?),
            other => ClassAtom::Char(other),
        })
    }

    fn parse_escape(&mut self) -> Result<RegNode, String> {
        let escaped = self
            .next()
            .ok_or_else(|| "invalid regular expression: trailing backslash".to_owned())?;
        Ok(match escaped {
            'd' => RegNode::Class(CharClass {
                negated: false,
                ranges: Vec::new(),
                classes: vec![ClassKind::Digit],
            }),
            'D' => RegNode::Class(CharClass {
                negated: false,
                ranges: Vec::new(),
                classes: vec![ClassKind::NotDigit],
            }),
            'w' => RegNode::Class(CharClass {
                negated: false,
                ranges: Vec::new(),
                classes: vec![ClassKind::Word],
            }),
            'W' => RegNode::Class(CharClass {
                negated: false,
                ranges: Vec::new(),
                classes: vec![ClassKind::NotWord],
            }),
            's' => RegNode::Class(CharClass {
                negated: false,
                ranges: Vec::new(),
                classes: vec![ClassKind::Space],
            }),
            'S' => RegNode::Class(CharClass {
                negated: false,
                ranges: Vec::new(),
                classes: vec![ClassKind::NotSpace],
            }),
            'b' => RegNode::WordBoundary(true),
            'B' => RegNode::WordBoundary(false),
            'n' => RegNode::Literal('\n'),
            'r' => RegNode::Literal('\r'),
            't' => RegNode::Literal('\t'),
            'f' => RegNode::Literal('\u{0c}'),
            'v' => RegNode::Literal('\u{0b}'),
            '0' => RegNode::Literal('\0'),
            'x' => RegNode::Literal(self.parse_hex(2)?),
            'u' => RegNode::Literal(self.parse_unicode_escape()?),
            'k' => {
                if self.eat('<') {
                    let name = self.parse_group_name()?;
                    let Some(index) = self
                        .group_names
                        .iter()
                        .find(|(candidate, _)| *candidate == name)
                        .map(|(_, index)| *index)
                    else {
                        return Err(format!(
                            "invalid regular expression: unknown group name `{name}`"
                        ));
                    };
                    RegNode::Backref(index)
                } else {
                    RegNode::Literal('k')
                }
            }
            digit if digit.is_ascii_digit() && digit != '0' => {
                let mut value = digit as u32 - '0' as u32;
                while let Some(next) = self.peek() {
                    if !next.is_ascii_digit() {
                        break;
                    }
                    let candidate = value * 10 + (next as u32 - '0' as u32);
                    if candidate > self.group_count.max(9) as u32 {
                        break;
                    }
                    value = candidate;
                    self.pos += 1;
                }
                RegNode::Backref(value as usize)
            }
            other => RegNode::Literal(other),
        })
    }

    fn parse_hex(&mut self, count: usize) -> Result<char, String> {
        let mut value = 0u32;
        for _ in 0..count {
            let ch = self
                .next()
                .ok_or_else(|| "invalid regular expression: incomplete hex escape".to_owned())?;
            let digit = ch
                .to_digit(16)
                .ok_or_else(|| "invalid regular expression: invalid hex escape".to_owned())?;
            value = value * 16 + digit;
        }
        char::from_u32(value)
            .ok_or_else(|| "invalid regular expression: invalid code point escape".to_owned())
    }

    fn parse_unicode_escape(&mut self) -> Result<char, String> {
        if self.eat('{') {
            let mut value = 0u32;
            let mut digits = 0usize;
            while let Some(ch) = self.peek() {
                if ch == '}' {
                    self.pos += 1;
                    if digits == 0 {
                        return Err(
                            "invalid regular expression: empty code point escape".to_owned()
                        );
                    }
                    return char::from_u32(value).ok_or_else(|| {
                        "invalid regular expression: invalid code point escape".to_owned()
                    });
                }
                let digit = ch.to_digit(16).ok_or_else(|| {
                    "invalid regular expression: invalid code point escape".to_owned()
                })?;
                value = value.saturating_mul(16).saturating_add(digit);
                digits += 1;
                self.pos += 1;
            }
            return Err("invalid regular expression: unterminated code point escape".to_owned());
        }
        self.parse_hex(4)
    }
}

enum ClassAtom {
    Char(char),
    Kind(ClassKind),
}

fn compile_node(node: &RegNode, out: &mut Vec<Inst>, group_count: usize) -> Result<(), String> {
    match node {
        RegNode::Empty => {}
        RegNode::Literal(ch) => out.push(Inst::Char(*ch)),
        RegNode::Dot => out.push(Inst::Any),
        RegNode::Class(class) => out.push(Inst::Class(class.clone())),
        RegNode::Start => out.push(Inst::Start),
        RegNode::End => out.push(Inst::End),
        RegNode::WordBoundary(positive) => out.push(Inst::WordBoundary(*positive)),
        RegNode::Backref(index) => {
            if *index == 0 || *index > group_count {
                return Err(format!(
                    "invalid regular expression: invalid backreference `\\{index}`"
                ));
            }
            out.push(Inst::Backref(*index));
        }
        RegNode::Sequence(nodes) => {
            for node in nodes {
                compile_node(node, out, group_count)?;
            }
        }
        RegNode::Alternation(branches) => {
            let mut jumps = Vec::new();
            for (index, branch) in branches.iter().enumerate() {
                let split = if index + 1 < branches.len() {
                    let pc = out.len();
                    out.push(Inst::Split {
                        first: pc + 1,
                        second: 0,
                        prefer_first: true,
                    });
                    Some(pc)
                } else {
                    None
                };
                compile_node(branch, out, group_count)?;
                if split.is_some() {
                    jumps.push(out.len());
                    out.push(Inst::Jump(0));
                }
                if let Some(split) = split {
                    let next = out.len();
                    if let Inst::Split { second, .. } = &mut out[split] {
                        *second = next;
                    }
                }
            }
            let end = out.len();
            for jump in jumps {
                if let Inst::Jump(target) = &mut out[jump] {
                    *target = end;
                }
            }
        }
        RegNode::Group { index, node } => {
            if let Some(index) = index {
                out.push(Inst::Save(index * 2));
                compile_node(node, out, group_count)?;
                out.push(Inst::Save(index * 2 + 1));
            } else {
                compile_node(node, out, group_count)?;
            }
        }
        RegNode::Lookahead { positive, node } => {
            let mut program = Vec::new();
            compile_node(node, &mut program, group_count)?;
            program.push(Inst::Match);
            out.push(Inst::Lookahead {
                positive: *positive,
                program: Rc::new(program),
            });
        }
        RegNode::Repeat {
            node,
            min,
            max,
            greedy,
        } => {
            for _ in 0..*min {
                compile_node(node, out, group_count)?;
            }
            match max {
                None => {
                    let split = out.len();
                    out.push(Inst::Split {
                        first: split + 1,
                        second: 0,
                        prefer_first: *greedy,
                    });
                    compile_node(node, out, group_count)?;
                    out.push(Inst::Jump(split));
                    let end = out.len();
                    if let Inst::Split { second, .. } = &mut out[split] {
                        *second = end;
                    }
                }
                Some(max) => {
                    for _ in *min..*max {
                        let split = out.len();
                        out.push(Inst::Split {
                            first: split + 1,
                            second: 0,
                            prefer_first: *greedy,
                        });
                        compile_node(node, out, group_count)?;
                        let end = out.len();
                        if let Inst::Split { second, .. } = &mut out[split] {
                            *second = end;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
struct VmState {
    pc: usize,
    pos: usize,
    slots: Vec<Option<usize>>,
    visited: HashSet<(usize, usize)>,
}

fn run_program(
    program: &[Inst],
    chars: &[char],
    start_pos: usize,
    flags: &RegExpFlags,
    group_count: usize,
    budget: &mut usize,
) -> Option<(usize, Vec<Option<usize>>)> {
    let mut stack = vec![VmState {
        pc: 0,
        pos: start_pos,
        slots: vec![None; (group_count + 1) * 2],
        visited: HashSet::new(),
    }];
    while let Some(mut state) = stack.pop() {
        loop {
            let remaining = budget.checked_sub(1)?;
            *budget = remaining;
            if !state.visited.insert((state.pc, state.pos)) {
                break;
            }
            match &program[state.pc] {
                Inst::Char(expected) => {
                    if state.pos < chars.len()
                        && char_eq(chars[state.pos], *expected, flags.ignore_case)
                    {
                        state.pos += 1;
                        state.pc += 1;
                    } else {
                        break;
                    }
                }
                Inst::Any => {
                    if state.pos < chars.len()
                        && (flags.dot_all || !is_line_terminator(chars[state.pos]))
                    {
                        state.pos += 1;
                        state.pc += 1;
                    } else {
                        break;
                    }
                }
                Inst::Class(class) => {
                    if state.pos < chars.len() && class.matches(chars[state.pos], flags.ignore_case)
                    {
                        state.pos += 1;
                        state.pc += 1;
                    } else {
                        break;
                    }
                }
                Inst::Start => {
                    if state.pos == 0
                        || (flags.multiline && is_line_terminator(chars[state.pos - 1]))
                    {
                        state.pc += 1;
                    } else {
                        break;
                    }
                }
                Inst::End => {
                    if state.pos == chars.len()
                        || (flags.multiline && is_line_terminator(chars[state.pos]))
                    {
                        state.pc += 1;
                    } else {
                        break;
                    }
                }
                Inst::WordBoundary(positive) => {
                    let before = state.pos > 0 && is_word_char(chars[state.pos - 1]);
                    let after = state.pos < chars.len() && is_word_char(chars[state.pos]);
                    if (before != after) == *positive {
                        state.pc += 1;
                    } else {
                        break;
                    }
                }
                Inst::Backref(index) => {
                    let open = state.slots.get(index * 2).copied().flatten();
                    let close = state.slots.get(index * 2 + 1).copied().flatten();
                    match (open, close) {
                        (Some(open), Some(close)) => {
                            let length = close.saturating_sub(open);
                            if state.pos + length <= chars.len()
                                && chars[open..close]
                                    .iter()
                                    .zip(&chars[state.pos..state.pos + length])
                                    .all(|(left, right)| char_eq(*left, *right, flags.ignore_case))
                            {
                                state.pos += length;
                                state.pc += 1;
                            } else {
                                break;
                            }
                        }
                        _ => state.pc += 1,
                    }
                }
                Inst::Save(slot) => {
                    if let Some(cell) = state.slots.get_mut(*slot) {
                        *cell = Some(state.pos);
                    }
                    state.pc += 1;
                }
                Inst::Split {
                    first,
                    second,
                    prefer_first,
                } => {
                    let (go, alternate) = if *prefer_first {
                        (*first, *second)
                    } else {
                        (*second, *first)
                    };
                    let mut other = state.clone();
                    other.pc = alternate;
                    stack.push(other);
                    state.pc = go;
                }
                Inst::Jump(target) => state.pc = *target,
                Inst::Lookahead { positive, program } => {
                    let matched =
                        run_program(program, chars, state.pos, flags, group_count, budget)
                            .is_some();
                    if matched == *positive {
                        state.pc += 1;
                    } else {
                        break;
                    }
                }
                Inst::Match => return Some((state.pos, state.slots)),
            }
        }
    }
    None
}

/// `RegExp.escape` — produce a pattern fragment that matches `text` literally.
pub(super) fn escape(text: &str) -> String {
    let mut escaped = String::new();
    for ch in text.chars() {
        match ch {
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            | '/' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '\u{0c}' => escaped.push_str("\\f"),
            '\u{0b}' => escaped.push_str("\\v"),
            '\0' => escaped.push_str("\\x00"),
            ch if ch.is_whitespace() => {
                let code = ch as u32;
                if code <= 0xffff {
                    escaped.push_str(&format!("\\u{code:04x}"));
                } else {
                    escaped.push_str(&format!("\\u{{{code:x}}}"));
                }
            }
            ch if ch.is_ascii() && !ch.is_ascii_alphanumeric() && ch != '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            ch => escaped.push(ch),
        }
    }
    escaped
}
