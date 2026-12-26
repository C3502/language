use super::case_fold::{range_contains_fold, simple_case_fold};
use super::parser::Parser;
use super::{
    Anchor, Atom, CharClass, ClassExpr, ClassItem, ClassSet, Expr, Flags, Match, RegexError,
};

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

fn is_high_surrogate(unit: u16) -> bool {
    (0xD800..=0xDBFF).contains(&unit)
}

fn is_low_surrogate(unit: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&unit)
}

fn combine_pair(high: u16, low: u16) -> u32 {
    0x10000 + (((u32::from(high) - 0xD800) << 10) | (u32::from(low) - 0xDC00))
}

fn is_line_terminator(value: u32) -> bool {
    matches!(value, 0x0A | 0x0D | 0x2028 | 0x2029)
}

fn is_word(value: u32) -> bool {
    matches!(value, 0x30..=0x39 | 0x41..=0x5A | 0x61..=0x7A | 0x5F)
}

impl Regex {
    pub fn compile(pattern: &str, flags: &str) -> Result<Self, RegexError> {
        let pattern: Vec<u16> = pattern.encode_utf16().collect();
        let flags: Vec<u16> = flags.encode_utf16().collect();
        Self::compile_units(&pattern, &flags)
    }

    pub(crate) fn compile_units(pattern: &[u16], flags: &[u16]) -> Result<Self, RegexError> {
        let flags = Flags::parse_units(flags)?;
        let mut parser = Parser::new(pattern, flags.unicode_mode(), flags.unicode_sets);
        let mut expr = parser.alternation()?;
        if parser.at != parser.units.len() {
            return Err(RegexError::Pattern("unexpected ')'".into()));
        }
        parser.finish(&mut expr)?;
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

    pub fn advance_string_index(&self, input: &[u16], index: usize) -> usize {
        if !self.flags.unicode_mode() {
            return index.saturating_add(1);
        }
        let Some(&first) = input.get(index) else {
            return index.saturating_add(1);
        };
        let Some(&second) = input.get(index + 1) else {
            return index.saturating_add(1);
        };
        if is_high_surrogate(first) && is_low_surrogate(second) {
            index + 2
        } else {
            index + 1
        }
    }

    fn read_code(&self, input: &[u16], pos: usize) -> Option<(u32, usize)> {
        let first = *input.get(pos)?;
        if self.flags.unicode_mode() && is_high_surrogate(first) {
            if let Some(&second) = input.get(pos + 1) {
                if is_low_surrogate(second) {
                    return Some((combine_pair(first, second), pos + 2));
                }
            }
        }
        Some((u32::from(first), pos + 1))
    }

    pub fn exec(&self, input: &str, start: usize) -> Option<Match> {
        let units: Vec<u16> = input.encode_utf16().collect();
        self.exec_utf16(&units, start)
    }

    pub fn exec_utf16(&self, input: &[u16], start: usize) -> Option<Match> {
        if start > input.len() {
            return None;
        }
        /*
         * ECMAScript's Unicode RegExp execution starts matching at a
         * code-point boundary. A caller may still provide any
         * UTF-16 code-unit index (including the low half of a surrogate
         * pair); normalize that cursor back to the pair's lead unit rather
         * than rejecting or trapping it.
         */
        let start = if self.flags.unicode_mode()
            && start > 0
            && start < input.len()
            && is_high_surrogate(input[start - 1])
            && is_low_surrogate(input[start])
        {
            start - 1
        } else {
            start
        };
        let mut positions = vec![start];
        if !self.flags.sticky {
            let mut cursor = start;
            while cursor < input.len() {
                cursor = self.advance_string_index(input, cursor);
                positions.push(cursor);
            }
        }
        let empty = vec![None; self.captures + 1];
        let mut budget = MAX_STEPS;
        for position in positions {
            if budget == 0 {
                break;
            }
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
                let end = state.pos;
                let next_index = if end > position {
                    end
                } else {
                    self.advance_string_index(input, end)
                };
                return Some(Match {
                    start: position,
                    end,
                    groups: state.groups,
                    next_index,
                });
            }
        }
        None
    }

    fn match_expr(
        &self,
        expr: &Expr,
        mut states: Vec<State>,
        input: &[u16],
        budget: &mut usize,
    ) -> Vec<State> {
        if *budget == 0 || states.is_empty() || states.len() > MAX_STATES {
            return Vec::new();
        }
        *budget -= 1;
        match expr {
            Expr::Empty => states,
            Expr::Atom(atom) => {
                let mut out = Vec::with_capacity(states.len());
                for mut state in states.drain(..) {
                    if *budget == 0 {
                        break;
                    }
                    *budget -= 1;
                    let Some((code, next)) = self.read_code(input, state.pos) else {
                        continue;
                    };
                    if self.atom_matches(atom, code) {
                        state.pos = next;
                        out.push(state);
                    }
                }
                out
            }
            Expr::Anchor(anchor) => {
                states.retain(|state| self.anchor_matches(*anchor, input, state.pos));
                states
            }
            Expr::Seq(items) => {
                for item in items {
                    if *budget == 0 {
                        return Vec::new();
                    }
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
                let mut next = Vec::new();
                for state in states {
                    if *budget == 0 {
                        break;
                    }
                    let start = state.pos;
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
            Expr::Lookaround {
                positive,
                behind,
                node,
            } => {
                let mut output = Vec::new();
                for state in states {
                    if *budget == 0 {
                        break;
                    }
                    if !behind {
                        let candidates = self.match_expr(node, vec![state.clone()], input, budget);
                        if *positive {
                            for candidate in candidates {
                                output.push(State {
                                    pos: state.pos,
                                    groups: candidate.groups,
                                });
                            }
                        } else if candidates.is_empty() {
                            output.push(state);
                        }
                    } else {
                        let mut matched_groups = Vec::new();
                        for start in 0..=state.pos {
                            if *budget == 0 {
                                break;
                            }
                            if self.flags.unicode_mode()
                                && start > 0
                                && start < input.len()
                                && is_low_surrogate(input[start])
                                && is_high_surrogate(input[start - 1])
                            {
                                continue;
                            }
                            let candidates = self.match_expr(
                                node,
                                vec![State {
                                    pos: start,
                                    groups: state.groups.clone(),
                                }],
                                input,
                                budget,
                            );
                            for candidate in candidates {
                                if candidate.pos == state.pos {
                                    matched_groups.push(candidate.groups);
                                }
                            }
                        }
                        if *positive {
                            for groups in matched_groups {
                                output.push(State {
                                    pos: state.pos,
                                    groups,
                                });
                            }
                        } else if matched_groups.is_empty() {
                            output.push(state);
                        }
                    }
                    if output.len() > MAX_STATES {
                        output.truncate(MAX_STATES);
                        break;
                    }
                }
                output
            }
            Expr::Backref(index) => {
                let mut out = Vec::new();
                for state in states {
                    if *budget == 0 {
                        break;
                    }
                    *budget -= 1;
                    if let Some(pos) = self.match_backref(input, &state, *index) {
                        let mut next = state;
                        next.pos = pos;
                        out.push(next);
                    }
                }
                out
            }
            Expr::NamedRef(_) | Expr::NumericRef(_) => Vec::new(),
            Expr::NamedBackref(indices) => {
                let mut out = Vec::new();
                for state in states {
                    if *budget == 0 {
                        break;
                    }
                    *budget -= 1;
                    let mut matched = false;
                    for index in indices {
                        if state.groups.get(*index).copied().flatten().is_some() {
                            if let Some(pos) = self.match_backref(input, &state, *index) {
                                let mut next = state.clone();
                                next.pos = pos;
                                out.push(next);
                                matched = true;
                            }
                            break;
                        }
                    }
                    if !matched
                        && indices
                            .iter()
                            .all(|index| state.groups.get(*index).copied().flatten().is_none())
                    {
                        out.push(state);
                    }
                }
                out
            }
            Expr::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                let mut layers = vec![states];
                let limit = max.unwrap_or(u32::MAX);
                let mut count = 0u32;
                while count < limit {
                    if *budget == 0 {
                        return Vec::new();
                    }
                    let mut next = Vec::new();
                    for state in &layers[count as usize] {
                        if *budget == 0 {
                            break;
                        }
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
                if *budget == 0 {
                    return Vec::new();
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

    fn match_backref(&self, input: &[u16], state: &State, index: usize) -> Option<usize> {
        let Some(Some((start, end))) = state.groups.get(index).copied() else {
            // An unmatched or undefined group matches the empty string.
            return Some(state.pos);
        };
        if start > end || end > input.len() {
            return None;
        }
        let captured = &input[start..end];
        if captured.is_empty() {
            return Some(state.pos);
        }
        if !self.flags.ignore_case {
            let end_pos = state.pos.checked_add(captured.len())?;
            if end_pos <= input.len() && &input[state.pos..end_pos] == captured {
                return Some(end_pos);
            }
            return None;
        }
        let mut left = start;
        let mut right = state.pos;
        while left < end {
            let (left_code, next_left) = self.read_code(input, left)?;
            let (right_code, next_right) = self.read_code(input, right)?;
            if !self.eq_code(left_code, right_code) {
                return None;
            }
            left = next_left;
            right = next_right;
        }
        Some(right)
    }

    fn atom_matches(&self, atom: &Atom, code: u32) -> bool {
        match atom {
            Atom::Literal(want) => self.eq_code(*want, code),
            Atom::Dot => self.flags.dot_all || !is_line_terminator(code),
            Atom::Class(class) => {
                let found = self.class_matches(class, code);
                class.negated != found
            }
        }
    }

    fn eq_code(&self, left: u32, right: u32) -> bool {
        left == right
            || (self.flags.ignore_case && self.canonicalize(left) == self.canonicalize(right))
    }

    fn canonicalize(&self, value: u32) -> u32 {
        if !self.flags.ignore_case {
            return value;
        }
        if self.flags.unicode_mode() {
            return simple_case_fold(value);
        }
        let Some(ch) = char::from_u32(value) else {
            return value;
        };
        let mut uppercase = ch.to_uppercase();
        let upper = uppercase.next().unwrap_or(ch) as u32;
        if uppercase.next().is_some() || (value >= 0x80 && upper < 0x80) {
            value
        } else {
            upper
        }
    }

    fn class_matches(&self, class: &CharClass, code: u32) -> bool {
        fn item(regex: &Regex, value: &ClassItem, code: u32) -> bool {
            match value {
                ClassItem::Range(low, high) => {
                    if (*low..=*high).contains(&code) {
                        return true;
                    }
                    if !regex.flags.ignore_case {
                        return false;
                    }
                    let c = regex.canonicalize(code);
                    if regex.flags.unicode_mode() {
                        return range_contains_fold(*low, *high, c);
                    }
                    let l = regex.canonicalize(*low);
                    let h = regex.canonicalize(*high);
                    (l.min(h)..=l.max(h)).contains(&c)
                }
                ClassItem::Set(set) => regex.class_set_matches(*set, code),
                ClassItem::Class(nested) => nested.negated != regex.class_matches(nested, code),
            }
        }
        match &class.expr {
            ClassExpr::Union(items) => items.iter().any(|it| item(self, it, code)),
            ClassExpr::Intersection(items) => items.iter().all(|it| item(self, it, code)),
            ClassExpr::Subtraction(items) => {
                let Some((first, rest)) = items.split_first() else {
                    return false;
                };
                item(self, first, code) && rest.iter().all(|it| !item(self, it, code))
            }
        }
    }

    fn class_set_matches(&self, set: ClassSet, code: u32) -> bool {
        match set {
            ClassSet::Digit(negated) => matches!(code, 0x30..=0x39) != negated,
            ClassSet::Word(negated) => {
                let base = is_word(code)
                    || (self.flags.unicode_mode()
                        && self.flags.ignore_case
                        && matches!(self.canonicalize(code), 0x73 | 0x6B));
                base != negated
            }
            ClassSet::Space(negated) => {
                matches!(code, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A |
                    0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
                    != negated
            }
        }
    }

    fn anchor_matches(&self, anchor: Anchor, input: &[u16], pos: usize) -> bool {
        let prev = pos
            .checked_sub(1)
            .and_then(|index| input.get(index))
            .copied();
        let next = input.get(pos).copied();
        match anchor {
            Anchor::Start => {
                pos == 0
                    || (self.flags.multiline
                        && prev.is_some_and(|unit| is_line_terminator(u32::from(unit))))
            }
            Anchor::End => {
                pos == input.len()
                    || (self.flags.multiline
                        && next.is_some_and(|unit| is_line_terminator(u32::from(unit))))
            }
            Anchor::WordBoundary(positive) => {
                let left = prev.is_some_and(|unit| {
                    self.class_set_matches(ClassSet::Word(false), u32::from(unit))
                });
                let right = next.is_some_and(|unit| {
                    self.class_set_matches(ClassSet::Word(false), u32::from(unit))
                });
                (left != right) == positive
            }
        }
    }
}
