use super::{Anchor, Atom, ClassItem, ClassSet, Expr, Flags, Match, Parser, RegexError};

pub(crate) const MAX_PATTERN_DEPTH: usize = 64;
pub(crate) const MAX_AST_NODES: usize = 4096;
const MAX_STEPS: usize = 1_000_000;
const MAX_STATES: usize = 16_384;

#[derive(Clone, Debug)]
pub struct Regex {
    pub(crate) expr: Expr,
    pub flags: Flags,
    pub(crate) captures: usize,
}
#[derive(Clone)]
struct State {
    pos: usize,
    groups: Vec<Option<(usize, usize)>>,
}

impl Regex {
    pub fn compile(pattern: &str, flags: &str) -> Result<Self, RegexError> {
        let flags = Flags::parse(flags)?;
        let mut parser = Parser {
            chars: pattern.chars().collect(),
            at: 0,
            captures: 0,
            depth: 0,
            nodes: 0,
        };
        let expr = parser.alternation()?;
        if parser.at != parser.chars.len() {
            return Err(RegexError::Pattern("unexpected ')'".into()));
        }
        Ok(Self {
            expr,
            flags,
            captures: parser.captures,
        })
    }
    pub fn source(&self, original: &str) -> String {
        if original.is_empty() {
            "(?:)".into()
        } else {
            original.into()
        }
    }
    pub fn exec(&self, input: &str, start: usize) -> Option<Match> {
        if start > input.len() || !input.is_char_boundary(start) {
            return None;
        }
        let starts: Vec<usize> = if self.flags.sticky {
            vec![start]
        } else {
            let mut positions = vec![start];
            positions.extend(
                input[start..]
                    .char_indices()
                    .map(|(offset, _)| start + offset)
                    .filter(|&offset| offset > start),
            );
            positions
        };
        let empty = vec![None; self.captures + 1];
        let mut budget = MAX_STEPS;
        for position in starts {
            let states = self.match_expr(
                &self.expr,
                vec![State {
                    pos: position,
                    groups: empty.clone(),
                }],
                input,
                &mut budget,
            );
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
    fn match_expr(
        &self,
        expr: &Expr,
        mut states: Vec<State>,
        input: &str,
        budget: &mut usize,
    ) -> Vec<State> {
        if *budget == 0 || states.len() > MAX_STATES {
            return Vec::new();
        }
        match expr {
            Expr::Empty => states,
            Expr::Atom(atom) => {
                states.retain_mut(|state| {
                    if *budget == 0 {
                        return false;
                    }
                    *budget -= 1;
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
                    states = self.match_expr(item, states, input, budget);
                    if states.is_empty() {
                        break;
                    }
                }
                states
            }
            Expr::Alt(branches) => {
                let mut result = Vec::new();
                for branch in branches {
                    if *budget == 0 {
                        break;
                    }
                    result.extend(self.match_expr(branch, states.clone(), input, budget));
                    if result.len() > MAX_STATES {
                        result.truncate(MAX_STATES);
                        break;
                    }
                }
                result
            }
            Expr::Group { index, node } => {
                let starts: Vec<usize> = states.iter().map(|s| s.pos).collect();
                let mut next = Vec::new();
                for (state, start) in states.into_iter().zip(starts) {
                    let mut matched = self.match_expr(node, vec![state], input, budget);
                    if let Some(slot) = index {
                        for item in &mut matched {
                            item.groups[*slot] = Some((start, item.pos));
                        }
                    }
                    next.extend(matched);
                    if next.len() > MAX_STATES {
                        next.truncate(MAX_STATES);
                        break;
                    }
                }
                next
            }
            Expr::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                let mut layers = vec![states];
                let limit = max.unwrap_or(u32::MAX);
                let mut count = 0;
                while count < limit {
                    let mut next = Vec::new();
                    for state in &layers[count as usize] {
                        let mut matched = self.match_expr(node, vec![state.clone()], input, budget);
                        matched.retain(|candidate| candidate.pos != state.pos);
                        next.extend(matched);
                        if next.len() > MAX_STATES {
                            next.truncate(MAX_STATES);
                            break;
                        }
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
    ch.is_ascii_alphanumeric() || ch == '_'
}
fn class_set_matches(set: ClassSet, ch: char) -> bool {
    match set {
        ClassSet::Digit(negated) => ch.is_ascii_digit() != negated,
        ClassSet::Word(negated) => (ch.is_ascii_alphanumeric() || ch == '_') != negated,
        ClassSet::Space(negated) => {
            matches!(
                ch,
                '\t' | '\n'
                    | '\u{000B}'
                    | '\u{000C}'
                    | '\r'
                    | ' '
                    | '\u{00A0}'
                    | '\u{1680}'
                    | '\u{2000}'
                    ..='\u{200A}'
                        | '\u{2028}'
                        | '\u{2029}'
                        | '\u{202F}'
                        | '\u{205F}'
                        | '\u{3000}'
                        | '\u{FEFF}'
            ) != negated
        }
    }
}
