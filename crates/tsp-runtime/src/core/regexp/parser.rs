use std::collections::HashMap;

use super::{Anchor, Atom, CharClass, ClassExpr, ClassItem, ClassSet, Expr, RegexError};

const MAX_PATTERN_DEPTH: usize = super::engine::MAX_PATTERN_DEPTH;

pub(crate) struct Parser<'a> {
    pub(crate) units: &'a [u16],
    pub(crate) at: usize,
    pub(crate) captures: usize,
    pub(crate) depth: usize,
    pub(crate) nodes: usize,
    pub(crate) unicode: bool,
    pub(crate) unicode_sets: bool,
    pub(crate) names: HashMap<String, Vec<usize>>,
    pub(crate) group_names: Vec<(String, usize)>,
    name_paths: HashMap<String, Vec<Vec<usize>>>,
    branch_path: Vec<usize>,
}

impl<'a> Parser<'a> {
    pub(crate) fn new(units: &'a [u16], unicode: bool, unicode_sets: bool) -> Self {
        Self {
            units,
            at: 0,
            captures: 0,
            depth: 0,
            nodes: 0,
            unicode,
            unicode_sets,
            names: HashMap::new(),
            group_names: Vec::new(),
            name_paths: HashMap::new(),
            branch_path: Vec::new(),
        }
    }

    pub(crate) fn finish(&self, expr: &mut Expr) -> Result<(), RegexError> {
        resolve_refs(expr, &self.names, self.captures)?;
        Ok(())
    }

    fn error(message: &str) -> RegexError {
        RegexError::Pattern(message.to_owned())
    }

    fn node(&mut self) -> Result<(), RegexError> {
        self.nodes += 1;
        if self.nodes > super::engine::MAX_AST_NODES {
            return Err(Self::error("regular expression is too complex"));
        }
        Ok(())
    }

    fn peek(&self) -> Option<u16> {
        self.units.get(self.at).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u16> {
        self.units.get(self.at + offset).copied()
    }

    fn take(&mut self) -> Option<u16> {
        let unit = self.peek()?;
        self.at += 1;
        Some(unit)
    }

    fn take_char(&mut self) -> Result<u32, RegexError> {
        let first = self.take().ok_or_else(|| Self::error("unexpected end"))?;
        if self.unicode
            && (0xD800..=0xDBFF).contains(&first)
            && self
                .peek()
                .is_some_and(|unit| (0xDC00..=0xDFFF).contains(&unit))
        {
            let low = self.take().ok_or_else(|| Self::error("unexpected end"))?;
            return Ok(0x10000 + (((u32::from(first) - 0xD800) << 10) | (u32::from(low) - 0xDC00)));
        }
        Ok(u32::from(first))
    }

    pub(crate) fn alternation(&mut self) -> Result<Expr, RegexError> {
        self.branch_path.push(0);
        let mut branches = vec![self.sequence()?];
        self.branch_path.pop();
        let mut branch = 0usize;
        while self.peek() == Some(u16::from(b'|')) {
            self.at += 1;
            branch += 1;
            self.branch_path.push(branch);
            branches.push(self.sequence()?);
            self.branch_path.pop();
        }
        if branches.len() == 1 {
            Ok(branches.remove(0))
        } else {
            Ok(Expr::Alt(branches))
        }
    }

    fn sequence(&mut self) -> Result<Expr, RegexError> {
        let mut items = Vec::new();
        while let Some(unit) = self.peek() {
            if unit == u16::from(b')') || unit == u16::from(b'|') {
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
            Some(unit) if unit == u16::from(b'*') => {
                self.at += 1;
                (0, None)
            }
            Some(unit) if unit == u16::from(b'+') => {
                self.at += 1;
                (1, None)
            }
            Some(unit) if unit == u16::from(b'?') => {
                self.at += 1;
                (0, Some(1))
            }
            Some(unit) if unit == u16::from(b'{') => self.quantifier()?,
            _ => return Ok(node),
        };
        let greedy = if self.peek() == Some(u16::from(b'?')) {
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
            return Err(Self::error("invalid quantifier"));
        };
        let max = match self.peek() {
            Some(unit) if unit == u16::from(b'}') => {
                self.at += 1;
                Some(min)
            }
            Some(unit) if unit == u16::from(b',') => {
                self.at += 1;
                let value = self.number();
                if self.take() != Some(u16::from(b'}')) {
                    self.at = save;
                    return Err(Self::error("invalid quantifier"));
                }
                value
            }
            _ => return Err(Self::error("invalid quantifier")),
        };
        if max.is_some_and(|high| high < min) {
            return Err(Self::error("quantifier range out of order"));
        }
        Ok((min, max))
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        let mut value = 0u32;
        while let Some(unit) = self.peek() {
            let Some(digit) = char::from_u32(u32::from(unit))?.to_digit(10) else {
                break;
            };
            value = value.checked_mul(10)?.checked_add(digit)?;
            self.at += 1;
        }
        (self.at != start).then_some(value)
    }

    fn atom(&mut self) -> Result<Expr, RegexError> {
        self.node()?;
        let unit = self.take().ok_or_else(|| Self::error("unexpected end"))?;
        let ascii = char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}');
        match ascii {
            '(' => self.group(),
            '[' => {
                let class = self.class()?;
                if class.negated {
                    if class_contains_string(&class) {
                        return Err(Self::error(
                            "negated Unicode set cannot contain multi-code-point strings",
                        ));
                    }
                } else if let Some(strings) = class_to_strings(&class) {
                    if !strings.is_empty() {
                        return Ok(Expr::Atom(Atom::StringSet(strings)));
                    }
                }
                Ok(Expr::Atom(Atom::Class(class)))
            }
            '.' => Ok(Expr::Atom(Atom::Dot)),
            '^' => Ok(Expr::Anchor(Anchor::Start)),
            '$' => Ok(Expr::Anchor(Anchor::End)),
            '\\' => self.escape(),
            '*' | '+' | '?' | '{' | '}' => Err(Self::error("nothing to repeat")),
            ')' => Err(Self::error("unexpected ')'")),
            _ => {
                // Put a UTF-16 code unit back so `take_char` can combine an
                // adjacent surrogate pair according to the active mode.
                self.at -= 1;
                let value = self.take_char()?;
                Ok(Expr::Atom(Atom::Literal(value)))
            }
        }
    }

    fn group(&mut self) -> Result<Expr, RegexError> {
        self.depth += 1;
        if self.depth > MAX_PATTERN_DEPTH {
            return Err(Self::error("regular expression nesting is too deep"));
        }
        let mut index = None;
        let mut lookaround = None;
        let mut name = None;
        if self.peek() == Some(u16::from(b'?')) {
            self.at += 1;
            match self.peek() {
                Some(unit) if unit == u16::from(b':') => {
                    self.at += 1;
                }
                Some(unit) if unit == u16::from(b'=') => {
                    self.at += 1;
                    lookaround = Some((true, false));
                }
                Some(unit) if unit == u16::from(b'!') => {
                    self.at += 1;
                    lookaround = Some((false, false));
                }
                Some(unit) if unit == u16::from(b'<') => {
                    self.at += 1;
                    match self.peek() {
                        Some(unit) if unit == u16::from(b'=') => {
                            self.at += 1;
                            lookaround = Some((true, true));
                        }
                        Some(unit) if unit == u16::from(b'!') => {
                            self.at += 1;
                            lookaround = Some((false, true));
                        }
                        _ => {
                            let group_name = self.group_name()?;
                            self.captures += 1;
                            let captured = self.captures;
                            let slots = self.names.entry(group_name.clone()).or_default();
                            let paths = self.name_paths.entry(group_name.clone()).or_default();
                            let current = self.branch_path.clone();
                            if paths
                                .iter()
                                .any(|path| path.iter().zip(current.iter()).all(|(a, b)| a == b))
                            {
                                return Err(Self::error("duplicate capture group name"));
                            }
                            slots.push(captured);
                            paths.push(current);
                            self.group_names.push((group_name.clone(), captured));
                            index = Some(captured);
                            name = Some(group_name);
                        }
                    }
                }
                _ => return Err(Self::error("unsupported group")),
            }
        } else {
            self.captures += 1;
            index = Some(self.captures);
        }
        let node = self.alternation()?;
        if self.take() != Some(u16::from(b')')) {
            return Err(Self::error("missing ')'"));
        }
        self.depth -= 1;
        let _ = name;
        if let Some((positive, behind)) = lookaround {
            Ok(Expr::Lookaround {
                positive,
                behind,
                node: Box::new(node),
            })
        } else {
            Ok(Expr::Group {
                index,
                node: Box::new(node),
            })
        }
    }

    fn group_name(&mut self) -> Result<String, RegexError> {
        let mut units = Vec::new();
        loop {
            let unit = self
                .take()
                .ok_or_else(|| Self::error("unterminated group name"))?;
            if unit == u16::from(b'>') {
                break;
            }
            units.push(unit);
        }
        if units.is_empty() {
            return Err(Self::error("empty capture group name"));
        }
        let name =
            String::from_utf16(&units).map_err(|_| Self::error("invalid capture group name"))?;
        let mut chars = name.chars();
        let Some(first) = chars.next() else {
            return Err(Self::error("empty capture group name"));
        };
        let valid_start = first == '_' || first == '$' || first.is_alphabetic();
        let valid_rest = chars.all(|ch| ch == '_' || ch == '$' || ch.is_alphanumeric());
        if !valid_start || !valid_rest {
            return Err(Self::error("invalid capture group name"));
        }
        Ok(name)
    }

    fn read_hex(&mut self, count: usize) -> Result<u32, RegexError> {
        let mut value = 0u32;
        for _ in 0..count {
            let unit = self
                .take()
                .ok_or_else(|| Self::error("incomplete hexadecimal escape"))?;
            let Some(digit) = char::from_u32(u32::from(unit)).and_then(|ch| ch.to_digit(16)) else {
                return Err(Self::error("invalid hexadecimal escape"));
            };
            value = (value << 4) | digit;
        }
        Ok(value)
    }

    fn unicode_escape(&mut self) -> Result<u32, RegexError> {
        if self.peek() == Some(u16::from(b'{')) {
            if !self.unicode {
                return Err(Self::error("invalid Unicode escape"));
            }
            self.at += 1;
            let mut value = 0u32;
            let mut digits = 0usize;
            loop {
                let unit = self
                    .take()
                    .ok_or_else(|| Self::error("unterminated Unicode escape"))?;
                if unit == u16::from(b'}') {
                    break;
                }
                let Some(digit) = char::from_u32(u32::from(unit)).and_then(|ch| ch.to_digit(16))
                else {
                    return Err(Self::error("invalid Unicode escape"));
                };
                digits += 1;
                if digits > 6 {
                    return Err(Self::error("Unicode code point is out of range"));
                }
                value = (value << 4) | digit;
            }
            if digits == 0 || value > 0x10FFFF || (0xD800..=0xDFFF).contains(&value) {
                return Err(Self::error("Unicode code point is out of range"));
            }
            return Ok(value);
        }
        let value = self.read_hex(4)?;
        if self.unicode && (0xD800..=0xDBFF).contains(&value) {
            // Combine adjacent `\uD8xx\uDCxx` surrogate escapes in Unicode mode.
            if self.peek_at(0) == Some(u16::from(b'\\')) && self.peek_at(1) == Some(u16::from(b'u'))
            {
                let saved = self.at;
                self.at += 2;
                if let Ok(low) = self.read_hex(4) {
                    if (0xDC00..=0xDFFF).contains(&low) {
                        return Ok(0x10000 + (((value - 0xD800) << 10) | (low - 0xDC00)));
                    }
                }
                self.at = saved;
            }
        }
        Ok(value)
    }

    fn property_escape(&mut self, negated: bool) -> Result<ClassSet, RegexError> {
        if !self.unicode {
            return Err(Self::error("Unicode property escapes require Unicode mode"));
        }
        if self.take() != Some(u16::from(b'{')) {
            return Err(Self::error("invalid Unicode property escape"));
        }
        let start = self.at;
        while let Some(unit) = self.peek() {
            if unit == u16::from(b'}') {
                break;
            }
            self.at += 1;
        }
        if self.take() != Some(u16::from(b'}')) || self.at - start == 0 {
            return Err(Self::error("invalid Unicode property escape"));
        }
        let text = String::from_utf16(&self.units[start..self.at - 1])
            .map_err(|_| Self::error("invalid Unicode property escape"))?;
        let (name, value) = text.split_once('=').unwrap_or(("", text.as_str()));
        let value = value.trim();
        let canonical = match (
            name.to_ascii_lowercase().as_str(),
            value.to_ascii_lowercase().as_str(),
        ) {
            ("general_category", v) | ("gc", v) => v.to_owned(),
            ("", v) => v.to_owned(),
            _ => return Err(Self::error("unsupported Unicode property")),
        };
        if !matches!(
            canonical.as_str(),
            "any"
                | "basic_emoji"
                | "ascii"
                | "ascii_hex_digit"
                | "assigned"
                | "white_space"
                | "whitespace"
                | "alphabetic"
                | "alpha"
                | "lowercase"
                | "uppercase"
                | "id_start"
                | "id_continue"
                | "hex_digit"
                | "letter"
                | "l"
                | "uppercase_letter"
                | "lu"
                | "lowercase_letter"
                | "ll"
                | "number"
                | "n"
                | "decimal_number"
                | "nd"
                | "mark"
                | "m"
                | "punctuation"
                | "p"
                | "symbol"
                | "s"
                | "separator"
                | "z"
                | "control"
                | "cc"
                | "other"
                | "c"
        ) {
            return Err(Self::error("unsupported Unicode property"));
        }
        Ok(ClassSet::Property(canonical, negated))
    }

    fn string_disjunction(&mut self) -> Result<Vec<Vec<u32>>, RegexError> {
        if !self.unicode_sets || self.take() != Some(u16::from(b'{')) {
            return Err(Self::error("\\q{} is only valid in Unicode-sets mode"));
        }
        let mut strings = Vec::new();
        let mut current = Vec::new();
        loop {
            let unit = self
                .peek()
                .ok_or_else(|| Self::error("unterminated \\q{}"))?;
            if unit == u16::from(b'}') {
                self.at += 1;
                if current.is_empty() {
                    return Err(Self::error("empty \\q alternative"));
                }
                strings.push(current);
                break;
            }
            if unit == u16::from(b'|') {
                self.at += 1;
                if current.is_empty() {
                    return Err(Self::error("empty \\q alternative"));
                }
                strings.push(std::mem::take(&mut current));
                continue;
            }
            if unit == u16::from(b'\\') {
                self.at += 1;
                match self.class_escape()? {
                    ClassAtom::Value(value) => current.push(value),
                    _ => return Err(Self::error("sets are not valid in \\q strings")),
                }
            } else {
                current.push(self.take_char()?);
            }
        }
        strings.sort_by_key(|value| std::cmp::Reverse(value.len()));
        Ok(strings)
    }

    fn named_reference(&mut self) -> Result<Expr, RegexError> {
        if self.take() != Some(u16::from(b'<')) {
            return Err(Self::error("invalid named backreference"));
        }
        let name = self.group_name()?;
        Ok(Expr::NamedRef(name))
    }

    fn escape(&mut self) -> Result<Expr, RegexError> {
        let unit = self.take().ok_or_else(|| Self::error("trailing escape"))?;
        let ascii = char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}');
        Ok(match ascii {
            'q' => {
                return Err(Self::error(
                    "\\q{} is only valid inside a Unicode-sets character class",
                ))
            }
            'b' => Expr::Anchor(Anchor::WordBoundary(true)),
            'B' => Expr::Anchor(Anchor::WordBoundary(false)),
            'd' | 'D' | 'w' | 'W' | 's' | 'S' => Expr::Atom(Atom::Class(CharClass {
                negated: false,
                expr: ClassExpr::Union(vec![ClassItem::Set(match ascii {
                    'd' => ClassSet::Digit(false),
                    'D' => ClassSet::Digit(true),
                    'w' => ClassSet::Word(false),
                    'W' => ClassSet::Word(true),
                    's' => ClassSet::Space(false),
                    _ => ClassSet::Space(true),
                })]),
            })),
            'f' => Expr::Atom(Atom::Literal(0x0C)),
            'n' => Expr::Atom(Atom::Literal(0x0A)),
            'r' => Expr::Atom(Atom::Literal(0x0D)),
            't' => Expr::Atom(Atom::Literal(0x09)),
            'v' => Expr::Atom(Atom::Literal(0x0B)),
            '0' => {
                if self.peek().is_some_and(|unit| {
                    char::from_u32(u32::from(unit)).is_some_and(|ch| ch.is_ascii_digit())
                }) {
                    return Err(Self::error("invalid null escape"));
                }
                Expr::Atom(Atom::Literal(0))
            }
            '1'..='9' => {
                let mut value = ascii.to_digit(10).unwrap_or(0) as usize;
                while let Some(unit) = self.peek() {
                    let Some(digit) =
                        char::from_u32(u32::from(unit)).and_then(|ch| ch.to_digit(10))
                    else {
                        break;
                    };
                    self.at += 1;
                    value = value
                        .checked_mul(10)
                        .and_then(|v| v.checked_add(digit as usize))
                        .ok_or_else(|| Self::error("backreference out of range"))?;
                }
                Expr::NumericRef(value)
            }
            'k' => self.named_reference()?,
            'p' => Expr::Atom(Atom::Class(CharClass {
                negated: false,
                expr: ClassExpr::Union(vec![ClassItem::Set(self.property_escape(false)?)]),
            })),
            'P' => Expr::Atom(Atom::Class(CharClass {
                negated: false,
                expr: ClassExpr::Union(vec![ClassItem::Set(self.property_escape(true)?)]),
            })),
            'c' => {
                let letter = self
                    .take()
                    .and_then(|unit| char::from_u32(u32::from(unit)))
                    .ok_or_else(|| Self::error("invalid control escape"))?;
                if !letter.is_ascii_alphabetic() {
                    return Err(Self::error("invalid control escape"));
                }
                Expr::Atom(Atom::Literal(u32::from(
                    letter.to_ascii_uppercase() as u8 & 0x1F,
                )))
            }
            'x' => Expr::Atom(Atom::Literal(self.read_hex(2)?)),
            'u' => Expr::Atom(Atom::Literal(self.unicode_escape()?)),
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            | '/' | '-' => Expr::Atom(Atom::Literal(u32::from(unit))),
            _ if ascii.is_ascii_alphabetic() => {
                return Err(RegexError::Pattern(format!(
                    "unsupported escape: \\{ascii}"
                )))
            }
            _ => Expr::Atom(Atom::Literal(u32::from(unit))),
        })
    }

    fn class_escape(&mut self) -> Result<ClassAtom, RegexError> {
        let unit = self.take().ok_or_else(|| Self::error("trailing escape"))?;
        let ascii = char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}');
        Ok(match ascii {
            'q' => ClassAtom::Strings(self.string_disjunction()?),
            'd' => ClassAtom::Set(ClassSet::Digit(false)),
            'D' => ClassAtom::Set(ClassSet::Digit(true)),
            'w' => ClassAtom::Set(ClassSet::Word(false)),
            'W' => ClassAtom::Set(ClassSet::Word(true)),
            's' => ClassAtom::Set(ClassSet::Space(false)),
            'S' => ClassAtom::Set(ClassSet::Space(true)),
            'b' => ClassAtom::Value(0x08),
            'f' => ClassAtom::Value(0x0C),
            'n' => ClassAtom::Value(0x0A),
            'r' => ClassAtom::Value(0x0D),
            't' => ClassAtom::Value(0x09),
            'v' => ClassAtom::Value(0x0B),
            '0' => {
                if self.peek().is_some_and(|unit| {
                    char::from_u32(u32::from(unit)).is_some_and(|ch| ch.is_ascii_digit())
                }) {
                    return Err(Self::error("invalid null escape in character class"));
                }
                ClassAtom::Value(0)
            }
            'c' => {
                let letter = self
                    .take()
                    .and_then(|unit| char::from_u32(u32::from(unit)))
                    .ok_or_else(|| Self::error("invalid control escape"))?;
                if !letter.is_ascii_alphabetic() {
                    return Err(Self::error("invalid control escape"));
                }
                ClassAtom::Value(u32::from(letter.to_ascii_uppercase() as u8 & 0x1F))
            }
            'x' => ClassAtom::Value(self.read_hex(2)?),
            'u' => ClassAtom::Value(self.unicode_escape()?),
            'p' => ClassAtom::Set(self.property_escape(false)?),
            'P' => ClassAtom::Set(self.property_escape(true)?),
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            | '/' | '-' => ClassAtom::Value(u32::from(unit)),
            '1'..='9' => {
                return Err(Self::error(
                    "backreferences are not allowed inside a character class",
                ))
            }
            _ if ascii.is_ascii_alphabetic() => {
                return Err(RegexError::Pattern(format!(
                    "unsupported character class escape: \\{ascii}"
                )))
            }
            _ => ClassAtom::Value(u32::from(unit)),
        })
    }

    fn class(&mut self) -> Result<CharClass, RegexError> {
        let negated = if self.peek() == Some(u16::from(b'^')) {
            self.at += 1;
            true
        } else {
            false
        };
        let mut operands: Vec<Vec<ClassItem>> = vec![Vec::new()];
        let mut operator: Option<u16> = None;
        loop {
            let Some(unit) = self.peek() else {
                return Err(Self::error("unterminated character class"));
            };
            if unit == u16::from(b']') {
                self.at += 1;
                break;
            }
            if self.unicode_sets
                && ((unit == u16::from(b'&') && self.peek_at(1) == Some(u16::from(b'&')))
                    || (unit == u16::from(b'-') && self.peek_at(1) == Some(u16::from(b'-'))))
            {
                let op = unit;
                if operator.is_some_and(|old| old != op) {
                    return Err(Self::error("mixed character-class set operators"));
                }
                operator = Some(op);
                self.at += 2;
                operands.push(Vec::new());
                continue;
            }
            if self.unicode_sets && unit == u16::from(b'-') {
                // In `v` mode `-` is reserved syntax.  A single hyphen is
                // only consumed by the range parser below when it appears
                // between two single-code-point class atoms; at this point a
                // standalone hyphen is therefore always invalid.
                return Err(Self::error("unescaped '-' is not valid in Unicode sets"));
            }
            if self.unicode_sets && matches!(unit, 0x28 | 0x29 | 0x7B | 0x7D | 0x2F | 0x7C) {
                return Err(Self::error(
                    "unescaped class-set syntax character is not valid in Unicode sets",
                ));
            }
            if self.unicode_sets
                && self.peek_at(1).is_some_and(|next| {
                    matches!(
                        (unit, next),
                        (0x21, 0x21)
                            | (0x23, 0x23)
                            | (0x24, 0x24)
                            | (0x25, 0x25)
                            | (0x2A, 0x2A)
                            | (0x2B, 0x2B)
                            | (0x2C, 0x2C)
                            | (0x2E, 0x2E)
                            | (0x3A, 0x3A)
                            | (0x3B, 0x3B)
                            | (0x3C, 0x3C)
                            | (0x3D, 0x3D)
                            | (0x3E, 0x3E)
                            | (0x3F, 0x3F)
                            | (0x40, 0x40)
                            | (0x5E, 0x5E)
                            | (0x60, 0x60)
                            | (0x7E, 0x7E)
                    )
                })
            {
                return Err(Self::error(
                    "unescaped class-set reserved punctuator is not valid in Unicode sets",
                ));
            }
            if unit == u16::from(b'[') {
                self.at += 1;
                operands
                    .last_mut()
                    .unwrap()
                    .push(ClassItem::Class(self.class()?));
                continue;
            }
            let low = if unit == u16::from(b'\\') {
                self.at += 1;
                match self.class_escape()? {
                    ClassAtom::Set(set) => {
                        operands.last_mut().unwrap().push(ClassItem::Set(set));
                        continue;
                    }
                    ClassAtom::Strings(strings) => {
                        for value in strings {
                            operands.last_mut().unwrap().push(ClassItem::String(value));
                        }
                        continue;
                    }
                    ClassAtom::Value(value) => value,
                }
            } else {
                self.take_char()?
            };
            if self.peek() == Some(u16::from(b'-'))
                && self.peek_at(1).is_some_and(|next| {
                    next != u16::from(b']') && (!self.unicode_sets || next != u16::from(b'-'))
                })
            {
                self.at += 1;
                let high = if self.peek() == Some(u16::from(b'\\')) {
                    self.at += 1;
                    match self.class_escape()? {
                        ClassAtom::Set(_) => {
                            return Err(Self::error("invalid character class range endpoint"))
                        }
                        ClassAtom::Strings(_) => {
                            return Err(Self::error("invalid character class range endpoint"))
                        }
                        ClassAtom::Value(value) => value,
                    }
                } else {
                    self.take_char()?
                };
                if high < low {
                    return Err(Self::error("character class range out of order"));
                }
                operands
                    .last_mut()
                    .unwrap()
                    .push(ClassItem::Range(low, high));
            } else {
                operands
                    .last_mut()
                    .unwrap()
                    .push(ClassItem::Range(low, low));
            }
        }
        if operands.iter().any(Vec::is_empty) {
            return Err(Self::error("empty character-class set operand"));
        }
        let expr = match operator {
            None => ClassExpr::Union(operands.into_iter().flatten().collect()),
            Some(op) => {
                let mut items = Vec::new();
                for operand in operands {
                    let nested = CharClass {
                        negated: false,
                        expr: ClassExpr::Union(operand),
                    };
                    items.push(ClassItem::Class(nested));
                }
                if op == u16::from(b'&') {
                    ClassExpr::Intersection(items)
                } else {
                    ClassExpr::Subtraction(items)
                }
            }
        };
        Ok(CharClass { negated, expr })
    }
}

enum ClassAtom {
    Value(u32),
    Set(ClassSet),
    Strings(Vec<Vec<u32>>),
}

fn class_contains_string(class: &CharClass) -> bool {
    fn item_contains(item: &ClassItem) -> bool {
        match item {
            ClassItem::String(_) => true,
            ClassItem::Class(class) => class_contains_string(class),
            ClassItem::Range(_, _) | ClassItem::Set(_) => false,
        }
    }
    match &class.expr {
        ClassExpr::Union(items)
        | ClassExpr::Intersection(items)
        | ClassExpr::Subtraction(items) => items.iter().any(item_contains),
    }
}

fn class_to_strings(class: &CharClass) -> Option<Vec<Vec<u32>>> {
    fn item_strings(item: &ClassItem) -> Option<Vec<Vec<u32>>> {
        match item {
            ClassItem::String(value) => Some(vec![value.clone()]),
            ClassItem::Class(class) => class_to_strings(class),
            ClassItem::Range(_, _) | ClassItem::Set(_) => None,
        }
    }
    fn dedup(mut values: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
        values.sort();
        values.dedup();
        values
    }
    match &class.expr {
        ClassExpr::Union(items) => {
            let mut result = Vec::new();
            for item in items {
                result.extend(item_strings(item)?);
            }
            Some(dedup(result))
        }
        ClassExpr::Intersection(items) => {
            let mut iter = items.iter();
            let mut result = item_strings(iter.next()?)?;
            for item in iter {
                let other = item_strings(item)?;
                result.retain(|value| other.contains(value));
            }
            Some(dedup(result))
        }
        ClassExpr::Subtraction(items) => {
            let mut iter = items.iter();
            let mut result = item_strings(iter.next()?)?;
            for item in iter {
                let other = item_strings(item)?;
                result.retain(|value| !other.contains(value));
            }
            Some(dedup(result))
        }
    }
}

fn resolve_refs(
    expr: &mut Expr,
    names: &HashMap<String, Vec<usize>>,
    captures: usize,
) -> Result<(), RegexError> {
    match expr {
        Expr::NamedRef(name) => {
            let indices = names
                .get(name)
                .ok_or_else(|| RegexError::Pattern(format!("unknown group name: {name}")))?;
            *expr = Expr::NamedBackref(indices.clone());
        }
        Expr::NumericRef(index) => {
            if *index == 0 || *index > captures {
                return Err(RegexError::Pattern(
                    "backreference refers to an unknown group".into(),
                ));
            }
            let index = *index;
            *expr = Expr::Backref(index);
        }
        Expr::Alt(items) | Expr::Seq(items) => {
            for item in items {
                resolve_refs(item, names, captures)?;
            }
        }
        Expr::Repeat { node, .. } | Expr::Group { node, .. } | Expr::Lookaround { node, .. } => {
            resolve_refs(node, names, captures)?
        }
        Expr::Empty
        | Expr::Backref(_)
        | Expr::NamedBackref(_)
        | Expr::Atom(_)
        | Expr::Anchor(_) => {}
    }
    Ok(())
}
