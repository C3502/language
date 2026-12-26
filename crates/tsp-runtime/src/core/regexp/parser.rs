use super::{literal, Anchor, Atom, CharClass, ClassItem, ClassSet, Expr, Parser, RegexError};

impl Parser {
    fn node(&mut self) -> Result<(), RegexError> {
        self.nodes += 1;
        if self.nodes > super::engine::MAX_AST_NODES {
            return Err(RegexError::Pattern(
                "regular expression is too complex".into(),
            ));
        }
        Ok(())
    }
    pub(crate) fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }
    pub(crate) fn take(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.at += 1;
        Some(ch)
    }
    pub(crate) fn alternation(&mut self) -> Result<Expr, RegexError> {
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
        if max.is_some_and(|high| high < min) {
            return Err(RegexError::Pattern("quantifier range out of order".into()));
        }
        Ok((min, max))
    }
    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        let mut value = 0u32;
        while let Some(ch) = self.peek() {
            let Some(digit) = ch.to_digit(10) else { break };
            value = value.checked_mul(10)?.checked_add(digit)?;
            self.at += 1;
        }
        (self.at != start).then_some(value)
    }
    fn atom(&mut self) -> Result<Expr, RegexError> {
        self.node()?;
        let ch = self
            .take()
            .ok_or_else(|| RegexError::Pattern("unexpected end".into()))?;
        match ch {
            '(' => {
                self.depth += 1;
                if self.depth > super::engine::MAX_PATTERN_DEPTH {
                    return Err(RegexError::Pattern(
                        "regular expression nesting is too deep".into(),
                    ));
                }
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
                self.depth -= 1;
                Ok(Expr::Group {
                    index,
                    node: Box::new(node),
                })
            }
            '[' => Ok(Expr::Atom(Atom::Class(self.class()?))),
            '.' => Ok(Expr::Atom(Atom::Dot)),
            '^' => Ok(Expr::Anchor(Anchor::Start)),
            '$' => Ok(Expr::Anchor(Anchor::End)),
            '\\' => self.escape(),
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
            if let ClassItem::Range(low, high0) = item {
                if low == high0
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
