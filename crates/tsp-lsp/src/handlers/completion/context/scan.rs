use tsp_syntax::{Keyword, Token, TokenKind};

/// Returns true when the cursor sits directly after an expression-introducing
/// operator, delimiter, or keyword (e.g. `+`, `=`, `(`, `,`, `:`, `=>`,
/// `return`), where statement/declaration keywords like `macro`, `while`, or
/// `import` are not valid syntax.
pub(super) fn is_expression_operand_position(before: &str, tokens: &[Token]) -> bool {
    let Some(last) = tokens
        .iter()
        .rev()
        .find(|token| token.kind != TokenKind::Eof && token.span.end as usize <= before.len())
    else {
        return false;
    };
    matches!(
        last.kind,
        TokenKind::Assign
            | TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::StarStar
            | TokenKind::PlusAssign
            | TokenKind::MinusAssign
            | TokenKind::StarAssign
            | TokenKind::SlashAssign
            | TokenKind::PercentAssign
            | TokenKind::StarStarAssign
            | TokenKind::AmpAssign
            | TokenKind::PipeAssign
            | TokenKind::CaretAssign
            | TokenKind::AmpAmpAssign
            | TokenKind::PipePipeAssign
            | TokenKind::QuestionQuestionAssign
            | TokenKind::LessLessAssign
            | TokenKind::GreaterGreaterAssign
            | TokenKind::GreaterGreaterGreaterAssign
            | TokenKind::Equal
            | TokenKind::StrictEqual
            | TokenKind::NotEqual
            | TokenKind::StrictNotEqual
            | TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::Greater
            | TokenKind::GreaterEqual
            | TokenKind::Amp
            | TokenKind::Pipe
            | TokenKind::Caret
            | TokenKind::AmpAmp
            | TokenKind::PipePipe
            | TokenKind::QuestionQuestion
            | TokenKind::LessLess
            | TokenKind::GreaterGreater
            | TokenKind::GreaterGreaterGreater
            | TokenKind::Bang
            | TokenKind::Tilde
            | TokenKind::Question
            | TokenKind::Colon
            | TokenKind::Arrow
            | TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::QuestionDotBracket
            | TokenKind::Comma
            | TokenKind::TemplateHead
            | TokenKind::TemplateMiddle
            | TokenKind::Keyword(
                Keyword::Return
                    | Keyword::Await
                    | Keyword::Yield
                    | Keyword::Typeof
                    | Keyword::New
                    | Keyword::In
                    | Keyword::Of
            )
    )
}

/// If the cursor is immediately after `.` / `?.` (optionally followed by an
/// in-progress identifier prefix with no intervening whitespace), returns the
/// slice of `before` strictly before that `.`.
pub(super) fn dot_receiver_prefix(before: &str) -> Option<&str> {
    let prefix_start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ch.is_alphanumeric() || *ch == '_' || *ch == '$')
        .last()
        .map_or(before.len(), |(index, _)| index);
    let head = before[..prefix_start].trim_end_matches([' ', '\t']);
    head.strip_suffix('.')
}

/// Returns true when `before_dot` ends with a bare decimal integer literal
/// (e.g. `2` in `const x = 2.`), so typing a float literal does not open
/// completion.
pub(super) fn ends_with_number_literal(before_dot: &str) -> bool {
    let mut chars = before_dot.chars().rev().peekable();
    let mut saw_digit = false;
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_digit() || ch == '_' {
            saw_digit |= ch.is_ascii_digit();
            chars.next();
        } else {
            break;
        }
    }
    if !saw_digit {
        return false;
    }
    // If preceded by an identifier character (e.g. `item2.`), it's an
    // identifier, not a number literal.
    !chars
        .peek()
        .is_some_and(|ch| ch.is_alphabetic() || *ch == '_' || *ch == '$')
}

pub(super) fn import_specifier_context(before: &str) -> bool {
    let start = before.rfind(';').map_or(0, |i| i + 1);
    let statement = &before[start..];
    let Some(open) = statement.rfind('{') else {
        return false;
    };
    let head = statement[..open].trim();
    (head == "import" || head == "export" || head == "import type")
        && !statement[open + 1..].contains('}')
}

/// Returns whether the cursor prefix is currently being parsed as a type.
pub(super) fn is_type_position(before: &str, tokens: &[Token]) -> bool {
    if before.trim().is_empty() {
        return false;
    }
    let frames = super::state_machine::scan_frames(before, tokens);
    frames
        .last()
        .is_some_and(|frame| frame.mode == super::state_machine::Mode::Type)
}

pub(super) fn suppressed_at(text: &str, cursor: usize) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut quote = None;
    let mut template = false;
    let mut interpolation = 0usize;
    while i < cursor.min(bytes.len()) {
        let b = bytes[i];
        let n = bytes.get(i + 1).copied();
        if line_comment {
            if b == b'\n' {
                line_comment = false;
            }
            i += 1;
            continue;
        }
        if block_comment {
            if b == b'*' && n == Some(b'/') {
                block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'/' && n == Some(b'/') {
            line_comment = true;
            i += 2;
            continue;
        }
        if b == b'/' && n == Some(b'*') {
            block_comment = true;
            i += 2;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b'`' {
            template = !template;
            i += 1;
            continue;
        }
        if template && b == b'$' && n == Some(b'{') {
            interpolation += 1;
            i += 2;
            continue;
        }
        if template && interpolation > 0 && b == b'}' {
            interpolation -= 1;
            i += 1;
            continue;
        }
        i += 1;
    }
    line_comment || block_comment || quote.is_some() || (template && interpolation == 0)
}
