use tsp_syntax::{Keyword, Token, TokenKind};

pub(super) fn scan_frames(before: &str, tokens: &[Token]) -> Vec<Frame> {
    let mut frames = vec![Frame::new(FrameKind::Root)];
    let tokens: Vec<&Token> = tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Eof && token.span.end as usize <= before.len())
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        let text = &before[token.span.start as usize..token.span.end as usize];
        let prev = index.checked_sub(1).map(|previous| {
            let previous_token = tokens[previous];
            Prev {
                kind: previous_token.kind,
                text: &before[previous_token.span.start as usize..previous_token.span.end as usize],
                ends_annotation_name: annotation_name_ends_at(&tokens, index),
            }
        });

        // Maximal munch lexes nested generic closers as `>>` / `>>>`.
        let close_count = match token.kind {
            TokenKind::Greater => 1,
            TokenKind::GreaterGreater => 2,
            TokenKind::GreaterGreaterGreater => 3,
            _ => 0,
        };
        let mut remaining = close_count;
        while remaining > 0
            && frames
                .last()
                .is_some_and(|frame| matches!(frame.kind, FrameKind::Angle { .. }))
        {
            frames.pop();
            remaining -= 1;
        }
        if close_count > 0 && remaining == 0 {
            continue;
        }

        let mut frame = frames.pop().expect("root frame");
        let mut child = None;
        let mut exit = None;
        step_frame(&mut frame, token, text, prev, &mut child, &mut exit);
        if let Some(exit) = exit {
            if let Some(parent) = frames.last_mut() {
                apply_exit(parent, exit);
            }
        } else {
            frames.push(frame);
            if let Some(child) = child {
                frames.push(child);
            }
        }
    }
    frames
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Value,
    Type,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ValueParenRole {
    Group,
    Call,
    Control,
    MatchSubject,
    AnnotationArgs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FrameKind {
    Root,
    Block,
    NamespaceBody,
    ClassBody,
    InterfaceBody,
    EnumBody,
    ObjectLiteral,
    MatchBody { is_type: bool },
    Params { pattern: bool },
    ValueParen { role: ValueParenRole },
    TypeParen,
    ValueBracket,
    TypeBracket,
    BindingBracket,
    Angle { params: bool },
    TypeBlock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Normal,
    VarBinding,
    TypeAliasName,
    TypeAliasHeader,
    TypeAliasBody,
    ClassHeader,
    InterfaceHeader,
    EnumHeader,
    NamespaceHeader,
    AnnotationHeader,
    FunctionHeader,
    AfterParams,
    CallClosed,
    ControlClosed,
    MatchSubjectClosed,
    MemberStart,
    MemberName,
    MemberType,
    MemberValue,
    ParamStart,
    ParamAnnotation,
    ParamBinding,
    ParamType,
    ParamDefault,
    MatchArmStart,
    MatchArmBody,
    TypeParamName,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub(super) kind: FrameKind,
    pub(super) mode: Mode,
    pub(super) state: State,
    ternary: u32,
    arrow_body: Mode,
}

impl Frame {
    fn new(kind: FrameKind) -> Self {
        let (mode, state) = match kind {
            FrameKind::Root | FrameKind::Block | FrameKind::NamespaceBody => {
                (Mode::Value, State::Normal)
            }
            FrameKind::ClassBody | FrameKind::InterfaceBody | FrameKind::EnumBody => {
                (Mode::Value, State::MemberStart)
            }
            FrameKind::ObjectLiteral => (Mode::Value, State::Normal),
            FrameKind::MatchBody { is_type } => {
                if is_type {
                    (Mode::Type, State::Normal)
                } else {
                    (Mode::Value, State::MatchArmStart)
                }
            }
            FrameKind::Params { .. } => (Mode::Value, State::ParamStart),
            FrameKind::ValueParen { .. } => (Mode::Value, State::Normal),
            FrameKind::TypeParen | FrameKind::TypeBracket | FrameKind::TypeBlock => {
                (Mode::Type, State::Normal)
            }
            FrameKind::ValueBracket | FrameKind::BindingBracket => (Mode::Value, State::Normal),
            FrameKind::Angle { params: true } => (Mode::Value, State::TypeParamName),
            FrameKind::Angle { params: false } => (Mode::Type, State::Normal),
        };
        Self {
            kind,
            mode,
            state,
            ternary: 0,
            arrow_body: Mode::Value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameExit {
    Block,
    NamespaceBody,
    ClassBody,
    InterfaceBody,
    EnumBody,
    ObjectLiteral,
    MatchBody,
    Params { pattern: bool },
    ValueParen { role: ValueParenRole },
    TypeParen,
    ValueBracket,
    TypeBracket,
    BindingBracket,
    TypeBlock,
}

#[derive(Clone, Copy)]
struct Prev<'a> {
    kind: TokenKind,
    text: &'a str,
    ends_annotation_name: bool,
}

impl Prev<'_> {
    fn is_keyword(self, keyword: Keyword) -> bool {
        self.kind == TokenKind::Keyword(keyword)
    }
}

fn apply_exit(parent: &mut Frame, exit: FrameExit) {
    match exit {
        FrameExit::Block | FrameExit::NamespaceBody => {
            parent.mode = Mode::Value;
            parent.state = match parent.kind {
                FrameKind::ClassBody | FrameKind::InterfaceBody | FrameKind::EnumBody => {
                    State::MemberStart
                }
                FrameKind::MatchBody { is_type: false } => State::MatchArmBody,
                _ => State::Normal,
            };
        }
        FrameExit::ClassBody | FrameExit::InterfaceBody | FrameExit::EnumBody => {
            parent.mode = Mode::Value;
            parent.state = State::Normal;
        }
        FrameExit::TypeBlock => {
            parent.mode = Mode::Value;
            parent.state = State::Normal;
        }
        FrameExit::Params { pattern } => {
            parent.mode = Mode::Value;
            if pattern {
                parent.state = State::MatchArmStart;
            } else {
                parent.state = State::AfterParams;
                parent.arrow_body = Mode::Value;
            }
        }
        FrameExit::ValueParen { role } => {
            parent.mode = Mode::Value;
            match role {
                ValueParenRole::Group => {
                    parent.state = State::AfterParams;
                    parent.arrow_body = Mode::Value;
                }
                ValueParenRole::Call | ValueParenRole::Control => {
                    parent.state = match parent.kind {
                        FrameKind::ClassBody | FrameKind::InterfaceBody | FrameKind::EnumBody => {
                            State::MemberValue
                        }
                        FrameKind::MatchBody { is_type: false }
                            if parent.state == State::MatchArmBody =>
                        {
                            State::MatchArmBody
                        }
                        _ if role == ValueParenRole::Call => State::CallClosed,
                        _ => State::ControlClosed,
                    };
                }
                ValueParenRole::MatchSubject => {
                    parent.state = State::MatchSubjectClosed;
                }
                // Annotation arguments are transparent to the context that
                // owns the annotation: a declaration, member, or parameter
                // resumes exactly where it left off.
                ValueParenRole::AnnotationArgs => {}
            }
        }
        // These delimiters restore the enclosing frame's pre-existing context.
        FrameExit::ObjectLiteral
        | FrameExit::MatchBody
        | FrameExit::TypeParen
        | FrameExit::ValueBracket
        | FrameExit::TypeBracket
        | FrameExit::BindingBracket => {}
    }
}

fn is_word(kind: TokenKind) -> bool {
    matches!(kind, TokenKind::Ident | TokenKind::Keyword(_))
}

fn prev_is_question(prev: Option<Prev<'_>>) -> bool {
    prev.is_some_and(|previous| previous.kind == TokenKind::Question)
}

fn can_end_value(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Ident
            | TokenKind::IntLiteral
            | TokenKind::FloatLiteral
            | TokenKind::StringLiteral
            | TokenKind::RegExpLiteral
            | TokenKind::TemplateNoSub
            | TokenKind::TemplateTail
            | TokenKind::RightParen
            | TokenKind::RightBracket
            | TokenKind::RightBrace
            | TokenKind::Keyword(Keyword::This)
            | TokenKind::Keyword(Keyword::Super)
            | TokenKind::Keyword(Keyword::True)
            | TokenKind::Keyword(Keyword::False)
            | TokenKind::Keyword(Keyword::Null)
            | TokenKind::Keyword(Keyword::Undefined)
    )
}

fn continues_type(kind: TokenKind, text: &str) -> bool {
    matches!(
        kind,
        TokenKind::Colon
            | TokenKind::Pipe
            | TokenKind::Amp
            | TokenKind::Comma
            | TokenKind::Less
            | TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::Arrow
            | TokenKind::Question
            | TokenKind::Assign
            | TokenKind::Dot
            | TokenKind::Keyword(Keyword::As)
            | TokenKind::Keyword(Keyword::Extends)
            | TokenKind::Keyword(Keyword::Implements)
            | TokenKind::Keyword(Keyword::Readonly)
            | TokenKind::Keyword(Keyword::Typeof)
            | TokenKind::Keyword(Keyword::Infer)
            | TokenKind::Keyword(Keyword::Instanceof)
    ) || matches!(text, "keyof" | "satisfies")
}

fn should_reset_on_newline(frame: &Frame) -> bool {
    if frame.mode != Mode::Type {
        return false;
    }
    match frame.kind {
        FrameKind::Root | FrameKind::Block | FrameKind::NamespaceBody => matches!(
            frame.state,
            State::Normal | State::VarBinding | State::TypeAliasBody
        ),
        FrameKind::ClassBody | FrameKind::InterfaceBody => {
            matches!(frame.state, State::MemberType | State::MemberValue)
        }
        FrameKind::EnumBody => true,
        FrameKind::ObjectLiteral | FrameKind::ValueBracket | FrameKind::ValueParen { .. } => true,
        _ => false,
    }
}

fn expression_done_state(frame: &Frame) -> State {
    match frame.kind {
        FrameKind::ClassBody | FrameKind::InterfaceBody | FrameKind::EnumBody => State::MemberValue,
        FrameKind::MatchBody { is_type: false } => State::MatchArmBody,
        _ => State::Normal,
    }
}

fn value_paren_role(prev: Option<Prev<'_>>) -> ValueParenRole {
    match prev {
        Some(previous) if previous.ends_annotation_name => ValueParenRole::AnnotationArgs,
        Some(previous)
            if matches!(
                previous.kind,
                TokenKind::Keyword(Keyword::If)
                    | TokenKind::Keyword(Keyword::While)
                    | TokenKind::Keyword(Keyword::For)
                    | TokenKind::Keyword(Keyword::Catch)
            ) =>
        {
            ValueParenRole::Control
        }
        Some(previous) if previous.is_keyword(Keyword::Match) => ValueParenRole::MatchSubject,
        Some(previous) if can_end_value(previous.kind) => ValueParenRole::Call,
        _ => ValueParenRole::Group,
    }
}

fn brace_kind_for_value(prev: Option<Prev<'_>>) -> FrameKind {
    let Some(previous) = prev else {
        return FrameKind::Block;
    };
    if matches!(previous.kind, TokenKind::Arrow)
        || matches!(
            previous.kind,
            TokenKind::Keyword(Keyword::Else)
                | TokenKind::Keyword(Keyword::Try)
                | TokenKind::Keyword(Keyword::Finally)
                | TokenKind::Keyword(Keyword::Do)
        )
    {
        return FrameKind::Block;
    }
    if previous.is_keyword(Keyword::Return) || previous.is_keyword(Keyword::Yield) {
        return FrameKind::ObjectLiteral;
    }
    if matches!(
        previous.kind,
        TokenKind::Assign
            | TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::Comma
            | TokenKind::Colon
            | TokenKind::Question
            | TokenKind::Pipe
            | TokenKind::Amp
            | TokenKind::PipePipe
            | TokenKind::AmpAmp
            | TokenKind::QuestionQuestion
            | TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::StarStar
            | TokenKind::Equal
            | TokenKind::NotEqual
            | TokenKind::StrictEqual
            | TokenKind::StrictNotEqual
            | TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::Greater
            | TokenKind::GreaterEqual
            | TokenKind::Bang
            | TokenKind::Tilde
            | TokenKind::Caret
    ) {
        return FrameKind::ObjectLiteral;
    }
    FrameKind::Block
}

fn type_container_child(kind: TokenKind) -> Option<Frame> {
    match kind {
        TokenKind::LeftParen => Some(Frame::new(FrameKind::TypeParen)),
        TokenKind::LeftBracket => Some(Frame::new(FrameKind::TypeBracket)),
        TokenKind::Less => Some(Frame::new(FrameKind::Angle { params: false })),
        _ => None,
    }
}

/// A `<` that can only start a generic arrow function's type parameter list
/// (never a comparison) because no left-hand operand precedes it.
fn is_expression_start(prev: Option<Prev<'_>>) -> bool {
    let Some(previous) = prev else {
        return true;
    };
    matches!(
        previous.kind,
        TokenKind::Assign
            | TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::LeftBrace
            | TokenKind::Comma
            | TokenKind::Colon
            | TokenKind::Semicolon
            | TokenKind::Arrow
            | TokenKind::Question
            | TokenKind::Pipe
            | TokenKind::Amp
            | TokenKind::PipePipe
            | TokenKind::AmpAmp
            | TokenKind::QuestionQuestion
            | TokenKind::Keyword(Keyword::Return)
            | TokenKind::Keyword(Keyword::Yield)
            | TokenKind::Keyword(Keyword::Else)
            | TokenKind::Keyword(Keyword::Do)
            | TokenKind::Keyword(Keyword::Try)
            | TokenKind::Keyword(Keyword::Finally)
            | TokenKind::Keyword(Keyword::Async)
    )
}

fn handle_value_token(
    frame: &mut Frame,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) -> bool {
    match kind {
        TokenKind::LeftParen => {
            *child = Some(Frame::new(FrameKind::ValueParen {
                role: value_paren_role(prev),
            }));
            true
        }
        TokenKind::LeftBracket => {
            *child = Some(Frame::new(FrameKind::ValueBracket));
            true
        }
        TokenKind::LeftBrace => {
            *child = Some(Frame::new(brace_kind_for_value(prev)));
            true
        }
        TokenKind::Less if is_expression_start(prev) => {
            *child = Some(Frame::new(FrameKind::Angle { params: true }));
            true
        }
        TokenKind::Arrow => {
            frame.mode = Mode::Value;
            frame.state = expression_done_state(frame);
            true
        }
        TokenKind::Keyword(Keyword::As | Keyword::Instanceof)
            if prev.is_some_and(|previous| can_end_value(previous.kind)) =>
        {
            frame.mode = Mode::Type;
            frame.state = State::Normal;
            true
        }
        TokenKind::Ident
            if text == "satisfies" && prev.is_some_and(|previous| can_end_value(previous.kind)) =>
        {
            frame.mode = Mode::Type;
            frame.state = State::Normal;
            true
        }
        _ => false,
    }
}

/// Feeds a token that belongs to the current type expression into the active
/// type frame.  Nested `(...)`, `[...]`, and `<...>` containers push a child
/// frame so combinators inside them keep their own delimiter state.
fn step_type_token(kind: TokenKind, child: &mut Option<Frame>) {
    if let Some(nested) = type_container_child(kind) {
        *child = Some(nested);
    }
}

fn reset_on_newline(
    frame: &mut Frame,
    token: &Token,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
) {
    if !token.preceded_by_newline {
        return;
    }
    if matches!(
        frame.kind,
        FrameKind::ClassBody | FrameKind::InterfaceBody | FrameKind::EnumBody
    ) && frame.mode == Mode::Value
        && matches!(frame.state, State::MemberValue | State::MemberName)
        && !continues_type(kind, text)
    {
        frame.state = State::MemberStart;
        frame.ternary = 0;
        return;
    }
    if !should_reset_on_newline(frame) {
        return;
    }
    if prev.is_some_and(|previous| continues_type(previous.kind, previous.text))
        || continues_type(kind, text)
    {
        return;
    }
    frame.mode = Mode::Value;
    frame.state = if matches!(
        frame.kind,
        FrameKind::ClassBody | FrameKind::InterfaceBody | FrameKind::EnumBody
    ) {
        State::MemberStart
    } else {
        State::Normal
    };
    frame.ternary = 0;
}

fn step_frame(
    frame: &mut Frame,
    token: &Token,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
    exit: &mut Option<FrameExit>,
) {
    let kind = token.kind;
    let closing = match frame.kind {
        FrameKind::Block if kind == TokenKind::RightBrace => Some(FrameExit::Block),
        FrameKind::NamespaceBody if kind == TokenKind::RightBrace => Some(FrameExit::NamespaceBody),
        FrameKind::ClassBody if kind == TokenKind::RightBrace => Some(FrameExit::ClassBody),
        FrameKind::InterfaceBody if kind == TokenKind::RightBrace => Some(FrameExit::InterfaceBody),
        FrameKind::EnumBody if kind == TokenKind::RightBrace => Some(FrameExit::EnumBody),
        FrameKind::ObjectLiteral if kind == TokenKind::RightBrace => Some(FrameExit::ObjectLiteral),
        FrameKind::MatchBody { .. } if kind == TokenKind::RightBrace => Some(FrameExit::MatchBody),
        FrameKind::Params { pattern } if kind == TokenKind::RightParen => {
            Some(FrameExit::Params { pattern })
        }
        FrameKind::ValueParen { role } if kind == TokenKind::RightParen => {
            Some(FrameExit::ValueParen { role })
        }
        FrameKind::TypeParen if kind == TokenKind::RightParen => Some(FrameExit::TypeParen),
        FrameKind::ValueBracket if kind == TokenKind::RightBracket => Some(FrameExit::ValueBracket),
        FrameKind::TypeBracket if kind == TokenKind::RightBracket => Some(FrameExit::TypeBracket),
        FrameKind::BindingBracket if kind == TokenKind::RightBracket => {
            Some(FrameExit::BindingBracket)
        }
        FrameKind::TypeBlock if kind == TokenKind::RightBrace => Some(FrameExit::TypeBlock),
        _ => None,
    };
    if let Some(closing) = closing {
        *exit = Some(closing);
        return;
    }

    reset_on_newline(frame, token, kind, text, prev);

    if frame.state == State::AfterParams {
        if kind == TokenKind::Arrow {
            frame.mode = frame.arrow_body;
            frame.state = State::Normal;
            return;
        }
        if frame.mode == Mode::Value && kind == TokenKind::Colon {
            if frame.ternary > 0 {
                let optional = prev_is_question(prev);
                frame.ternary -= 1;
                if optional {
                    frame.mode = Mode::Type;
                    frame.state = State::AfterParams;
                } else {
                    frame.state = expression_done_state(frame);
                }
                return;
            }
            frame.mode = Mode::Type;
            frame.state = State::AfterParams;
            return;
        }
        if kind == TokenKind::LeftBrace {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            *child = Some(Frame::new(FrameKind::Block));
            return;
        }
        if kind == TokenKind::Semicolon {
            frame.mode = Mode::Value;
            frame.state = expression_done_state(frame);
            frame.ternary = 0;
            return;
        }
        if frame.mode == Mode::Value {
            frame.state = expression_done_state(frame);
        }
    }

    if frame.mode == Mode::Value {
        match frame.state {
            State::CallClosed | State::ControlClosed => {
                if kind == TokenKind::LeftBrace {
                    frame.state = State::Normal;
                    *child = Some(Frame::new(FrameKind::Block));
                    return;
                }
                frame.state = State::Normal;
            }
            State::MatchSubjectClosed => {
                if kind == TokenKind::LeftBrace {
                    frame.state = State::Normal;
                    *child = Some(Frame::new(FrameKind::MatchBody { is_type: false }));
                    return;
                }
                frame.state = State::Normal;
            }
            _ => {}
        }
    }

    match frame.kind {
        FrameKind::Root | FrameKind::Block | FrameKind::NamespaceBody => {
            step_statements(frame, kind, text, prev, token.preceded_by_newline, child);
        }
        FrameKind::ClassBody | FrameKind::InterfaceBody => {
            step_members(frame, kind, text, prev, child);
        }
        FrameKind::EnumBody => step_enum(frame, kind, text, prev, child),
        FrameKind::ObjectLiteral => step_object(frame, kind, text, prev, child),
        FrameKind::MatchBody { is_type } => {
            step_match(frame, is_type, kind, text, prev, child);
        }
        FrameKind::Params { .. } => step_params(frame, kind, text, prev, child),
        FrameKind::ValueParen { role } => step_value_paren(frame, role, kind, text, prev, child),
        FrameKind::TypeParen | FrameKind::TypeBracket | FrameKind::TypeBlock => {
            step_type_token(kind, child);
        }
        FrameKind::ValueBracket => step_value_bracket(frame, kind, text, prev, child),
        FrameKind::BindingBracket => {}
        FrameKind::Angle { params } => step_angle(frame, params, kind, text, prev, child),
    }
}

fn type_alias_starter(prev: Option<Prev<'_>>, preceded_by_newline: bool) -> bool {
    match prev {
        None => true,
        Some(previous) => {
            matches!(previous.kind, TokenKind::Semicolon | TokenKind::RightBrace)
                || previous.is_keyword(Keyword::Export)
                || previous.is_keyword(Keyword::Declare)
                || preceded_by_newline
        }
    }
}

fn step_statements(
    frame: &mut Frame,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    preceded_by_newline: bool,
    child: &mut Option<Frame>,
) {
    // Declaration and statement starters always begin a fresh statement.
    match kind {
        TokenKind::Keyword(Keyword::Const | Keyword::Let | Keyword::Using) => {
            frame.mode = Mode::Value;
            frame.state = State::VarBinding;
            frame.ternary = 0;
            return;
        }
        TokenKind::Keyword(Keyword::Class) => {
            frame.mode = Mode::Value;
            frame.state = State::ClassHeader;
            frame.ternary = 0;
            return;
        }
        TokenKind::Keyword(Keyword::Interface) => {
            frame.mode = Mode::Value;
            frame.state = State::InterfaceHeader;
            frame.ternary = 0;
            return;
        }
        TokenKind::Keyword(Keyword::Enum) => {
            frame.mode = Mode::Value;
            frame.state = State::EnumHeader;
            frame.ternary = 0;
            return;
        }
        TokenKind::Keyword(Keyword::Namespace) => {
            frame.mode = Mode::Value;
            frame.state = State::NamespaceHeader;
            frame.ternary = 0;
            return;
        }
        TokenKind::Keyword(Keyword::Function | Keyword::Macro) => {
            frame.mode = Mode::Value;
            frame.state = State::FunctionHeader;
            frame.ternary = 0;
            return;
        }
        TokenKind::Keyword(Keyword::Annotation) => {
            frame.mode = Mode::Value;
            frame.state = State::AnnotationHeader;
            frame.ternary = 0;
            return;
        }
        TokenKind::Keyword(Keyword::Export)
        | TokenKind::Keyword(Keyword::Import)
        | TokenKind::Keyword(Keyword::Return)
        | TokenKind::Keyword(Keyword::Break)
        | TokenKind::Keyword(Keyword::Continue)
        | TokenKind::Keyword(Keyword::If)
        | TokenKind::Keyword(Keyword::While)
        | TokenKind::Keyword(Keyword::For)
        | TokenKind::Keyword(Keyword::Try)
        | TokenKind::Keyword(Keyword::Do)
        | TokenKind::Keyword(Keyword::Else)
        | TokenKind::Keyword(Keyword::Finally)
        | TokenKind::Keyword(Keyword::Catch)
        | TokenKind::Keyword(Keyword::Declare) => {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            frame.ternary = 0;
            return;
        }
        TokenKind::Keyword(Keyword::Type) if type_alias_starter(prev, preceded_by_newline) => {
            frame.mode = Mode::Value;
            frame.state = State::TypeAliasName;
            frame.ternary = 0;
            return;
        }
        _ => {}
    }

    if frame.mode == Mode::Value {
        match frame.state {
            State::TypeAliasName => {
                if kind == TokenKind::Less {
                    frame.state = State::TypeAliasHeader;
                    *child = Some(Frame::new(FrameKind::Angle { params: true }));
                } else if kind == TokenKind::Assign || kind == TokenKind::Colon {
                    frame.mode = Mode::Type;
                    frame.state = State::TypeAliasBody;
                } else if kind == TokenKind::LeftBrace {
                    frame.mode = Mode::Type;
                    frame.state = State::Normal;
                    *child = Some(Frame::new(FrameKind::TypeBlock));
                } else if is_word(kind) {
                    frame.state = State::TypeAliasHeader;
                }
                return;
            }
            State::TypeAliasHeader => {
                if kind == TokenKind::Less {
                    *child = Some(Frame::new(FrameKind::Angle { params: true }));
                } else if kind == TokenKind::Assign || kind == TokenKind::Colon {
                    frame.mode = Mode::Type;
                    frame.state = State::TypeAliasBody;
                } else if kind == TokenKind::LeftBrace {
                    frame.mode = Mode::Type;
                    frame.state = State::Normal;
                    *child = Some(Frame::new(FrameKind::TypeBlock));
                }
                return;
            }
            State::ClassHeader => {
                if kind == TokenKind::Less {
                    *child = Some(Frame::new(FrameKind::Angle { params: true }));
                } else if matches!(
                    kind,
                    TokenKind::Keyword(Keyword::Extends | Keyword::Implements)
                ) {
                    frame.mode = Mode::Type;
                } else if kind == TokenKind::LeftBrace {
                    frame.mode = Mode::Value;
                    frame.state = State::Normal;
                    *child = Some(Frame::new(FrameKind::ClassBody));
                }
                return;
            }
            State::InterfaceHeader => {
                if kind == TokenKind::Less {
                    *child = Some(Frame::new(FrameKind::Angle { params: true }));
                } else if kind == TokenKind::Keyword(Keyword::Extends) {
                    frame.mode = Mode::Type;
                } else if kind == TokenKind::LeftBrace {
                    frame.mode = Mode::Value;
                    frame.state = State::Normal;
                    *child = Some(Frame::new(FrameKind::InterfaceBody));
                }
                return;
            }
            State::EnumHeader => {
                if kind == TokenKind::Less {
                    *child = Some(Frame::new(FrameKind::Angle { params: true }));
                } else if kind == TokenKind::LeftBrace {
                    frame.mode = Mode::Value;
                    frame.state = State::Normal;
                    *child = Some(Frame::new(FrameKind::EnumBody));
                }
                return;
            }
            State::NamespaceHeader => {
                if kind == TokenKind::LeftBrace {
                    frame.mode = Mode::Value;
                    frame.state = State::Normal;
                    *child = Some(Frame::new(FrameKind::NamespaceBody));
                }
                return;
            }
            State::FunctionHeader => {
                if kind == TokenKind::Less {
                    *child = Some(Frame::new(FrameKind::Angle { params: true }));
                } else if kind == TokenKind::LeftParen {
                    *child = Some(Frame::new(FrameKind::Params { pattern: false }));
                }
                return;
            }
            State::VarBinding => {
                match kind {
                    TokenKind::Colon => {
                        frame.mode = Mode::Type;
                    }
                    TokenKind::Assign => {
                        frame.mode = Mode::Value;
                        frame.state = State::Normal;
                        frame.ternary = 0;
                    }
                    TokenKind::LeftBracket => {
                        *child = Some(Frame::new(FrameKind::BindingBracket));
                    }
                    TokenKind::Question => {
                        frame.ternary += 1;
                    }
                    _ => {}
                }
                return;
            }
            _ => {}
        }

        match kind {
            TokenKind::Colon => {
                if frame.ternary > 0 {
                    let optional = prev_is_question(prev);
                    frame.ternary -= 1;
                    if optional {
                        frame.mode = Mode::Type;
                    }
                }
            }
            TokenKind::Question => frame.ternary += 1,
            TokenKind::Semicolon => {
                frame.mode = Mode::Value;
                frame.state = State::Normal;
                frame.ternary = 0;
            }
            _ => {
                let _ = handle_value_token(frame, kind, text, prev, child);
            }
        }
        return;
    }

    // Mode::Type
    if frame.state == State::ClassHeader {
        if kind == TokenKind::LeftBrace {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            *child = Some(Frame::new(FrameKind::ClassBody));
        } else if kind == TokenKind::Semicolon {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
        } else if kind == TokenKind::Less {
            *child = Some(Frame::new(FrameKind::Angle { params: false }));
        }
        return;
    }
    if frame.state == State::InterfaceHeader {
        if kind == TokenKind::LeftBrace {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            *child = Some(Frame::new(FrameKind::InterfaceBody));
        } else if kind == TokenKind::Semicolon {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
        } else if kind == TokenKind::Less {
            *child = Some(Frame::new(FrameKind::Angle { params: false }));
        }
        return;
    }
    match kind {
        TokenKind::Semicolon => {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            frame.ternary = 0;
        }
        TokenKind::Comma if frame.state == State::VarBinding => {
            frame.mode = Mode::Value;
            frame.state = State::VarBinding;
            frame.ternary = 0;
        }
        TokenKind::Assign if frame.state == State::VarBinding => {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            frame.ternary = 0;
        }
        TokenKind::LeftBrace
            if matches!(frame.state, State::TypeAliasBody | State::TypeAliasHeader) =>
        {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            *child = Some(Frame::new(FrameKind::TypeBlock));
        }
        _ => {
            step_type_token(kind, child);
        }
    }
}

fn is_member_modifier(kind: TokenKind, _text: &str) -> bool {
    matches!(
        kind,
        TokenKind::Keyword(Keyword::Public)
            | TokenKind::Keyword(Keyword::Protected)
            | TokenKind::Keyword(Keyword::Private)
            | TokenKind::Keyword(Keyword::Static)
            | TokenKind::Keyword(Keyword::Abstract)
            | TokenKind::Keyword(Keyword::Async)
            | TokenKind::Keyword(Keyword::Readonly)
            | TokenKind::Keyword(Keyword::Get)
            | TokenKind::Keyword(Keyword::Set)
            | TokenKind::Keyword(Keyword::Default)
    )
}

fn is_param_modifier(kind: TokenKind, _text: &str) -> bool {
    matches!(
        kind,
        TokenKind::Keyword(Keyword::Public)
            | TokenKind::Keyword(Keyword::Protected)
            | TokenKind::Keyword(Keyword::Private)
            | TokenKind::Keyword(Keyword::Readonly)
            | TokenKind::Keyword(Keyword::Let)
    )
}

fn step_members(
    frame: &mut Frame,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) {
    if frame.mode == Mode::Type {
        match frame.state {
            State::MemberType => {
                if kind == TokenKind::Assign {
                    frame.mode = Mode::Value;
                    frame.state = State::MemberValue;
                    frame.ternary = 0;
                    return;
                }
                if kind == TokenKind::Semicolon {
                    frame.mode = Mode::Value;
                    frame.state = State::MemberStart;
                    frame.ternary = 0;
                    return;
                }
                step_type_token(kind, child);
                return;
            }
            _ => {
                if kind == TokenKind::Semicolon {
                    frame.mode = Mode::Value;
                    frame.state = State::MemberStart;
                    frame.ternary = 0;
                    return;
                }
                step_type_token(kind, child);
                return;
            }
        }
    }

    match frame.state {
        State::MemberStart | State::MemberName => match kind {
            TokenKind::LeftParen => {
                *child = Some(Frame::new(FrameKind::Params { pattern: false }));
            }
            TokenKind::Less => {
                *child = Some(Frame::new(FrameKind::Angle { params: true }));
            }
            TokenKind::Colon => {
                if frame.ternary > 0 {
                    let optional = prev_is_question(prev);
                    frame.ternary -= 1;
                    if optional {
                        frame.mode = Mode::Type;
                        frame.state = State::MemberType;
                    }
                } else {
                    frame.mode = Mode::Type;
                    frame.state = State::MemberType;
                }
            }
            TokenKind::Question => frame.ternary += 1,
            TokenKind::Assign => {
                frame.mode = Mode::Value;
                frame.state = State::MemberValue;
                frame.ternary = 0;
            }
            TokenKind::Semicolon => {
                frame.mode = Mode::Value;
                frame.state = State::MemberStart;
                frame.ternary = 0;
            }
            TokenKind::LeftBrace => {
                frame.mode = Mode::Value;
                frame.state = State::Normal;
                *child = Some(Frame::new(FrameKind::Block));
            }
            _ if is_word(kind) && !is_member_modifier(kind, text) => {
                frame.state = State::MemberName;
            }
            _ => {}
        },
        State::MemberValue => {
            if kind == TokenKind::Semicolon {
                frame.mode = Mode::Value;
                frame.state = State::MemberStart;
                frame.ternary = 0;
                return;
            }
            if kind == TokenKind::Question {
                frame.ternary += 1;
                return;
            }
            if kind == TokenKind::Colon {
                if frame.ternary > 0 {
                    frame.ternary -= 1;
                }
                return;
            }
            let _ = handle_value_token(frame, kind, text, prev, child);
        }
        _ => {
            if kind == TokenKind::Semicolon {
                frame.mode = Mode::Value;
                frame.state = State::MemberStart;
                frame.ternary = 0;
                return;
            }
            if kind == TokenKind::Question {
                frame.ternary += 1;
                return;
            }
            if kind == TokenKind::Colon {
                if frame.ternary > 0 {
                    frame.ternary -= 1;
                }
                return;
            }
            let _ = handle_value_token(frame, kind, text, prev, child);
        }
    }
}

fn step_enum(
    frame: &mut Frame,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) {
    if frame.mode == Mode::Type {
        if matches!(kind, TokenKind::Comma | TokenKind::Semicolon) {
            frame.mode = Mode::Value;
            frame.state = State::MemberStart;
            frame.ternary = 0;
        } else {
            step_type_token(kind, child);
        }
        return;
    }
    match frame.state {
        State::MemberStart | State::MemberName => {
            if kind == TokenKind::LeftParen {
                *child = Some(Frame::new(FrameKind::Params { pattern: false }));
            } else if kind == TokenKind::Assign {
                frame.mode = Mode::Value;
                frame.state = State::Normal;
                frame.ternary = 0;
            } else if matches!(kind, TokenKind::Comma | TokenKind::Semicolon) {
                frame.state = State::MemberStart;
                frame.ternary = 0;
            } else if is_word(kind) {
                frame.state = State::MemberName;
            }
        }
        _ => {
            if matches!(kind, TokenKind::Comma | TokenKind::Semicolon) {
                frame.mode = Mode::Value;
                frame.state = State::MemberStart;
                frame.ternary = 0;
                return;
            }
            if kind == TokenKind::Question {
                frame.ternary += 1;
                return;
            }
            if kind == TokenKind::Colon {
                if frame.ternary > 0 {
                    frame.ternary -= 1;
                }
                return;
            }
            let _ = handle_value_token(frame, kind, text, prev, child);
        }
    }
}

fn step_object(
    frame: &mut Frame,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) {
    if frame.mode == Mode::Type {
        if matches!(kind, TokenKind::Comma | TokenKind::Semicolon) {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            frame.ternary = 0;
        } else {
            step_type_token(kind, child);
        }
        return;
    }
    if kind == TokenKind::Colon {
        if frame.ternary > 0 {
            frame.ternary -= 1;
        }
        return;
    }
    if kind == TokenKind::Question {
        frame.ternary += 1;
        return;
    }
    let _ = handle_value_token(frame, kind, text, prev, child);
}

fn step_match(
    frame: &mut Frame,
    is_type: bool,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) {
    if is_type {
        step_type_token(kind, child);
        return;
    }
    match frame.state {
        State::MatchArmStart => {
            if kind == TokenKind::LeftParen {
                *child = Some(Frame::new(FrameKind::Params { pattern: true }));
            } else if kind == TokenKind::LeftBracket {
                *child = Some(Frame::new(FrameKind::ValueBracket));
            } else if kind == TokenKind::Arrow {
                frame.mode = Mode::Value;
                frame.state = State::MatchArmBody;
                frame.ternary = 0;
            } else if kind == TokenKind::Comma {
                frame.ternary = 0;
            }
        }
        State::MatchArmBody => {
            if kind == TokenKind::Comma {
                frame.mode = Mode::Value;
                frame.state = State::MatchArmStart;
                frame.ternary = 0;
            } else if kind == TokenKind::Question {
                frame.ternary += 1;
            } else if kind == TokenKind::Colon {
                if frame.ternary > 0 {
                    frame.ternary -= 1;
                }
            } else {
                let _ = handle_value_token(frame, kind, text, prev, child);
            }
        }
        _ => {
            if kind == TokenKind::Comma {
                frame.mode = Mode::Value;
                frame.state = State::MatchArmStart;
                frame.ternary = 0;
                return;
            }
            if kind == TokenKind::Question {
                frame.ternary += 1;
                return;
            }
            if kind == TokenKind::Colon {
                if frame.ternary > 0 {
                    frame.ternary -= 1;
                }
                return;
            }
            let _ = handle_value_token(frame, kind, text, prev, child);
        }
    }
}

fn step_params(
    frame: &mut Frame,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) {
    if frame.mode == Mode::Type {
        if kind == TokenKind::Comma {
            frame.mode = Mode::Value;
            frame.state = State::ParamStart;
            frame.ternary = 0;
            return;
        }
        if kind == TokenKind::Assign {
            frame.mode = Mode::Value;
            frame.state = State::ParamDefault;
            frame.ternary = 0;
            return;
        }
        step_type_token(kind, child);
        return;
    }
    if frame.state == State::ParamAnnotation
        && !(kind == TokenKind::Dot
            || (is_word(kind)
                && prev.is_some_and(|previous| {
                    matches!(previous.kind, TokenKind::At | TokenKind::Dot)
                })))
    {
        frame.state = State::ParamStart;
    }
    match kind {
        TokenKind::At if frame.state == State::ParamStart => {
            frame.state = State::ParamAnnotation;
            frame.ternary = 0;
        }
        TokenKind::Dot if frame.state == State::ParamAnnotation => {}
        TokenKind::LeftParen if frame.state == State::ParamAnnotation => {
            frame.state = State::ParamStart;
            *child = Some(Frame::new(FrameKind::ValueParen {
                role: ValueParenRole::AnnotationArgs,
            }));
        }
        TokenKind::Colon => {
            if frame.ternary > 0 {
                let optional = prev_is_question(prev);
                frame.ternary -= 1;
                if optional {
                    frame.mode = Mode::Type;
                    frame.state = State::ParamType;
                }
            } else if matches!(frame.state, State::ParamStart | State::ParamBinding) {
                frame.mode = Mode::Type;
                frame.state = State::ParamType;
            }
        }
        TokenKind::Question => frame.ternary += 1,
        TokenKind::Comma => {
            frame.mode = Mode::Value;
            frame.state = State::ParamStart;
            frame.ternary = 0;
        }
        TokenKind::Assign => {
            frame.mode = Mode::Value;
            frame.state = State::ParamDefault;
            frame.ternary = 0;
        }
        TokenKind::Ellipsis => {
            frame.mode = Mode::Value;
            frame.state = State::ParamBinding;
        }
        TokenKind::LeftBracket
            if matches!(frame.state, State::ParamStart | State::ParamBinding) =>
        {
            *child = Some(Frame::new(FrameKind::BindingBracket));
        }
        _ if is_word(kind) => {
            if frame.state == State::ParamAnnotation {
                return;
            }
            if frame.state == State::ParamStart && !is_param_modifier(kind, text) {
                frame.state = State::ParamBinding;
            }
        }
        _ => {
            let _ = handle_value_token(frame, kind, text, prev, child);
        }
    }
}

/// Whether `tokens[..end]` ends with an annotation/qualified annotation name,
/// such as `@Throws` or `@Ns.Macro`.
fn annotation_name_ends_at(tokens: &[&Token], mut end: usize) -> bool {
    if end == 0 || !is_word(tokens[end - 1].kind) {
        return false;
    }
    end -= 1;
    loop {
        if end == 0 {
            return false;
        }
        end -= 1;
        match tokens[end].kind {
            TokenKind::At => return true,
            TokenKind::Dot => {
                if end == 0 || !is_word(tokens[end - 1].kind) {
                    return false;
                }
                end -= 1;
            }
            _ => return false,
        }
    }
}

fn step_value_paren(
    frame: &mut Frame,
    role: ValueParenRole,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) {
    if frame.mode == Mode::Type {
        if matches!(kind, TokenKind::Comma | TokenKind::Assign) {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            frame.ternary = 0;
            return;
        }
        // `for (let x: T of xs)` / `for (let x: T in xs)` / `for (let x: T; ...)`
        // end the annotation and resume value/expression mode.
        if role == ValueParenRole::Control
            && matches!(
                kind,
                TokenKind::Semicolon | TokenKind::Keyword(Keyword::Of | Keyword::In)
            )
        {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            frame.ternary = 0;
            return;
        }
        if kind == TokenKind::Arrow && role == ValueParenRole::Group {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            return;
        }
        step_type_token(kind, child);
        return;
    }
    if role == ValueParenRole::Control {
        if frame.state == State::VarBinding {
            match kind {
                TokenKind::Colon => {
                    frame.mode = Mode::Type;
                    frame.state = State::Normal;
                    frame.ternary = 0;
                    return;
                }
                TokenKind::Assign
                | TokenKind::Semicolon
                | TokenKind::Comma
                | TokenKind::Keyword(Keyword::Of | Keyword::In) => {
                    frame.state = State::Normal;
                    frame.ternary = 0;
                }
                TokenKind::LeftBracket => {
                    *child = Some(Frame::new(FrameKind::BindingBracket));
                    return;
                }
                TokenKind::Question => {
                    frame.ternary += 1;
                    return;
                }
                _ => {}
            }
        } else if matches!(
            kind,
            TokenKind::Keyword(Keyword::Let | Keyword::Const | Keyword::Using)
        ) && (matches!(
            prev.map(|previous| previous.kind),
            Some(TokenKind::LeftParen)
        ) || (kind == TokenKind::Keyword(Keyword::Using)
            && prev.is_some_and(|previous| previous.is_keyword(Keyword::Await))))
        {
            // `for (let x: T ...)`, `for (const [a, b]: T ...)`,
            // `for (await using x: T ...)`.
            frame.state = State::VarBinding;
            frame.ternary = 0;
            return;
        }
    }
    match kind {
        TokenKind::Colon => {
            if frame.ternary > 0 {
                let optional = prev_is_question(prev);
                frame.ternary -= 1;
                if optional && role == ValueParenRole::Group {
                    frame.mode = Mode::Type;
                    frame.state = State::Normal;
                }
            } else if role == ValueParenRole::Group {
                frame.mode = Mode::Type;
                frame.state = State::Normal;
            }
        }
        TokenKind::Question => frame.ternary += 1,
        TokenKind::Comma | TokenKind::Semicolon => frame.ternary = 0,
        _ => {
            let _ = handle_value_token(frame, kind, text, prev, child);
        }
    }
}

fn step_value_bracket(
    frame: &mut Frame,
    kind: TokenKind,
    text: &str,
    prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) {
    if frame.mode == Mode::Type {
        if matches!(kind, TokenKind::Comma | TokenKind::Semicolon) {
            frame.mode = Mode::Value;
            frame.state = State::Normal;
            frame.ternary = 0;
        } else {
            step_type_token(kind, child);
        }
        return;
    }
    if kind == TokenKind::Colon {
        if frame.ternary > 0 {
            frame.ternary -= 1;
        }
        return;
    }
    if kind == TokenKind::Question {
        frame.ternary += 1;
        return;
    }
    let _ = handle_value_token(frame, kind, text, prev, child);
}

fn step_angle(
    frame: &mut Frame,
    params: bool,
    kind: TokenKind,
    _text: &str,
    _prev: Option<Prev<'_>>,
    child: &mut Option<Frame>,
) {
    if params {
        if frame.mode == Mode::Value {
            if matches!(
                kind,
                TokenKind::Keyword(Keyword::Extends) | TokenKind::Assign
            ) {
                frame.mode = Mode::Type;
                frame.state = State::Normal;
                return;
            }
            if kind == TokenKind::Comma {
                frame.state = State::TypeParamName;
                frame.ternary = 0;
                return;
            }
            if let Some(nested) = type_container_child(kind) {
                *child = Some(nested);
            }
            return;
        }
        if kind == TokenKind::Comma {
            frame.mode = Mode::Value;
            frame.state = State::TypeParamName;
            frame.ternary = 0;
            return;
        }
        if kind == TokenKind::Assign {
            return;
        }
        step_type_token(kind, child);
        return;
    }
    step_type_token(kind, child);
}
