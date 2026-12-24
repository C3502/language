//! Parser implementation: shared parser state, token scanning and lexical prefix helpers.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TypePosition {
    Ordinary,
    Interface,
    MatchPattern,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ParameterContext {
    Ordinary,
    ClassConstructor,
    AnnotationConstructor,
}

pub(super) enum ReturnContext {
    Callable(Option<TypeNode>),
    InferredMacro(QuoteCategory),
}

pub(super) struct Parser {
    pub(super) tokens: Vec<Token>,
    pub(super) lexical_error: Option<Diagnostic>,
    pub(super) observed_truncated_eof: Cell<bool>,
    pub(super) source: String,
    pub(super) index: usize,
    pub(super) source_length: usize,
    pub(super) suppress_trailing_closure: bool,
    pub(super) stop_postfix_at_line_break: bool,
    pub(super) type_position: TypePosition,
    pub(super) macro_type_parameters: HashMap<String, Vec<bool>>,
    pub(super) quote_types: QuoteTypeEnvironment,
    pub(super) defer_quote_validation: bool,
    pub(super) quote_member_placeholders: HashSet<Span>,
    pub(super) quote_spread_positions: HashMap<Span, bool>,
    pub(super) quote_interpolation_depth: usize,
    pub(super) recover_quotes: bool,
    pub(super) return_context: ReturnContext,
    pub(super) in_ambient_declaration: bool,
    pub(super) kind: SourceFileKind,
    pub(super) ambient_spans: Vec<Span>,
}

pub(super) fn scan_local_macro_signatures(tokens: &[Token]) -> HashMap<String, Vec<bool>> {
    let mut macro_type_parameters = HashMap::new();
    let mut index = 0usize;

    while index + 1 < tokens.len() {
        if let TokenKind::Keyword(Keyword::Macro) = tokens[index].kind {
            let name_token = &tokens[index + 1];
            if is_word_token(name_token) {
                if let Some(flags) = scan_macro_parameter_type_flags(tokens, index + 2) {
                    macro_type_parameters.insert(name_token.text.clone(), flags);
                }
            }
        }
        index += 1;
    }

    macro_type_parameters
}

pub(super) fn is_word_token(token: &Token) -> bool {
    matches!(token.kind, TokenKind::Identifier | TokenKind::Keyword(_))
}

pub(super) fn scan_macro_parameter_type_flags(
    tokens: &[Token],
    mut index: usize,
) -> Option<Vec<bool>> {
    if token_is_punctuation(tokens.get(index), Punctuation::Less) {
        let mut depth = 0usize;
        loop {
            let token = tokens.get(index)?;
            match token.kind {
                TokenKind::Punctuation(Punctuation::Less) => depth += 1,
                TokenKind::Punctuation(Punctuation::Greater) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        index += 1;
                        break;
                    }
                }
                TokenKind::Eof => return None,
                _ => {}
            }
            index += 1;
        }
    }

    if !token_is_punctuation(tokens.get(index), Punctuation::LeftParen) {
        return None;
    }
    index += 1;

    let mut flags = Vec::new();
    let mut segment_start = index;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut angle_depth = 0usize;

    loop {
        let token = tokens.get(index)?;
        match token.kind {
            TokenKind::Punctuation(Punctuation::LeftParen) => paren_depth += 1,
            TokenKind::Punctuation(Punctuation::RightParen) => {
                if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 && angle_depth == 0 {
                    if index > segment_start || !flags.is_empty() {
                        flags.push(parameter_uses_type_node(&tokens[segment_start..index]));
                    }
                    return Some(flags);
                }
                paren_depth = paren_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::LeftBracket) => bracket_depth += 1,
            TokenKind::Punctuation(Punctuation::RightBracket) => {
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::LeftBrace) => brace_depth += 1,
            TokenKind::Punctuation(Punctuation::RightBrace) => {
                brace_depth = brace_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::Less) => angle_depth += 1,
            TokenKind::Punctuation(Punctuation::Greater) => {
                angle_depth = angle_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::Comma)
                if paren_depth == 0
                    && bracket_depth == 0
                    && brace_depth == 0
                    && angle_depth == 0 =>
            {
                flags.push(parameter_uses_type_node(&tokens[segment_start..index]));
                segment_start = index + 1;
            }
            TokenKind::Eof => return None,
            _ => {}
        }
        index += 1;
    }
}

pub(super) fn parameter_uses_type_node(tokens: &[Token]) -> bool {
    let Some(colon) = tokens
        .iter()
        .position(|token| token.kind == TokenKind::Punctuation(Punctuation::Colon))
    else {
        return false;
    };

    let Some(first) = tokens.get(colon + 1) else {
        return false;
    };
    if first.text == "TypeNode" {
        return true;
    }
    tokens
        .get(colon + 2)
        .is_some_and(|token| token.kind == TokenKind::Punctuation(Punctuation::Dot))
        && tokens
            .get(colon + 3)
            .is_some_and(|token| token.text == "TypeNode")
}

pub(super) fn token_is_punctuation(token: Option<&Token>, punctuation: Punctuation) -> bool {
    token.is_some_and(|token| token.kind == TokenKind::Punctuation(punctuation))
}

pub(super) fn quote_spread_is_in_list_position(tokens: &[Token], index: usize) -> bool {
    let previous = index
        .checked_sub(1)
        .and_then(|previous| tokens.get(previous));
    let next = tokens.get(index + 1);

    let next_is_list_delimiter = next.is_some_and(|token| {
        matches!(
            token.kind,
            TokenKind::Punctuation(
                Punctuation::RightBrace
                    | Punctuation::RightParen
                    | Punctuation::RightBracket
                    | Punctuation::Comma
                    | Punctuation::Semicolon
                    | Punctuation::Greater
            )
        )
    });
    let previous_is_list_delimiter = previous.is_some_and(|token| {
        matches!(
            token.kind,
            TokenKind::Punctuation(
                Punctuation::LeftBrace
                    | Punctuation::LeftParen
                    | Punctuation::LeftBracket
                    | Punctuation::Comma
                    | Punctuation::Semicolon
            )
        ) || (token.kind == TokenKind::Punctuation(Punctuation::Less) && next_is_list_delimiter)
    });

    let token = tokens.get(index);
    let next_line_break = next.is_some_and(|token| token.line_break_before);
    let has_line_boundary = token.is_some_and(|token| token.line_break_before) || next_line_break;
    let starts_line = token.is_some_and(|token| token.line_break_before);
    let previous_expects_expression =
        previous.is_some_and(quote_spread_previous_expects_expression);

    (previous_is_list_delimiter && (next_is_list_delimiter || has_line_boundary))
        || (starts_line
            && (next_is_list_delimiter || next_line_break)
            && !previous_expects_expression)
}

pub(super) fn quote_spread_previous_expects_expression(token: &Token) -> bool {
    match token.kind {
        TokenKind::Punctuation(punctuation) => matches!(
            punctuation,
            Punctuation::Dot
                | Punctuation::QuestionDot
                | Punctuation::Colon
                | Punctuation::Question
                | Punctuation::At
                | Punctuation::Arrow
                | Punctuation::Ellipsis
                | Punctuation::Assign
                | Punctuation::Plus
                | Punctuation::Minus
                | Punctuation::Star
                | Punctuation::Slash
                | Punctuation::Percent
                | Punctuation::StarStar
                | Punctuation::PlusAssign
                | Punctuation::MinusAssign
                | Punctuation::StarAssign
                | Punctuation::SlashAssign
                | Punctuation::PercentAssign
                | Punctuation::StarStarAssign
                | Punctuation::AmpersandAmpersandAssign
                | Punctuation::PipePipeAssign
                | Punctuation::QuestionQuestionAssign
                | Punctuation::AmpersandAssign
                | Punctuation::PipeAssign
                | Punctuation::CaretAssign
                | Punctuation::Equal
                | Punctuation::StrictEqual
                | Punctuation::NotEqual
                | Punctuation::StrictNotEqual
                | Punctuation::Less
                | Punctuation::LessEqual
                | Punctuation::LessLessAssign
                | Punctuation::Greater
                | Punctuation::GreaterEqual
                | Punctuation::GreaterGreaterAssign
                | Punctuation::GreaterGreaterGreaterAssign
                | Punctuation::AmpersandAmpersand
                | Punctuation::PipePipe
                | Punctuation::QuestionQuestion
                | Punctuation::Ampersand
                | Punctuation::Pipe
                | Punctuation::Caret
                | Punctuation::Tilde
                | Punctuation::Bang
                | Punctuation::PlusPlus
                | Punctuation::MinusMinus
        ),
        TokenKind::Keyword(keyword) => matches!(
            keyword,
            Keyword::Return
                | Keyword::Yield
                | Keyword::Await
                | Keyword::Throw
                | Keyword::Typeof
                | Keyword::Void
                | Keyword::Delete
                | Keyword::New
                | Keyword::As
                | Keyword::In
                | Keyword::InstanceOf
                | Keyword::Of
                | Keyword::Extends
                | Keyword::Else
                | Keyword::Case
        ),
        _ => false,
    }
}

pub(super) fn quote_placeholder(_index: usize, length: usize) -> String {
    "_".repeat(length)
}

pub(super) fn quote_recovery_score(node: &QuoteNode) -> usize {
    match node {
        QuoteNode::SourceFile(file) => file.statements.len().max(1),
        _ => 1,
    }
}

pub(super) fn quote_recovery_line_ranges(source: &str, offset: usize) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0usize;
    for (index, character) in source.char_indices() {
        if character == '\n' {
            ranges.push((start, index));
            start = index + 1;
        }
    }
    ranges.push((start, source.len()));
    let offset = offset.min(source.len());
    let containing = ranges
        .iter()
        .position(|(line_start, line_end)| *line_start <= offset && offset <= *line_end)
        .unwrap_or(ranges.len().saturating_sub(1));
    let mut candidates = Vec::new();
    let mut order = vec![containing];
    order.extend((0..containing).rev());
    order.extend((containing + 1)..ranges.len());
    for index in order {
        let (line_start, line_end) = ranges[index];
        if line_end > line_start
            && !source[line_start..line_end]
                .chars()
                .all(char::is_whitespace)
        {
            candidates.push((line_start, line_end));
            if candidates.len() >= 6 {
                break;
            }
        }
    }
    candidates
}

pub(super) fn mask_quote_range(source: &mut String, line_start: usize, line_end: usize) {
    let replacement = source[line_start..line_end]
        .chars()
        .map(|character| " ".repeat(character.len_utf8()))
        .collect::<String>();
    source.replace_range(line_start..line_end, &replacement);
}

pub(super) fn quote_spread_placeholder(index: usize, length: usize) -> String {
    let mut placeholder = format!("__qs{index}");
    placeholder.truncate(length);
    placeholder.push_str(&"_".repeat(length.saturating_sub(placeholder.len())));
    placeholder
}

pub(crate) fn quote_category_for_name(name: &str) -> QuoteCategory {
    match name {
        "SourceFile" => QuoteCategory::SourceFile,
        "SourceFileNode" => QuoteCategory::SourceFileNode,
        "TypeNode"
        | "TypeReference"
        | "NamedType"
        | "ArrayType"
        | "ArrayTypeNode"
        | "TupleType"
        | "TupleTypeNode"
        | "LiteralType"
        | "TypeQuery"
        | "TypeofType"
        | "ConditionalType"
        | "MappedType"
        | "TemplateLiteralType"
        | "TypeMatchExpression"
        | "FunctionType"
        | "ArrowFunctionType"
        | "ObjectType"
        | "IndexedAccessType" => QuoteCategory::TypeNode,
        "ClassDeclaration" => QuoteCategory::ClassDeclaration,
        "FunctionDeclaration" => QuoteCategory::FunctionDeclaration,
        "InterfaceDeclaration" => QuoteCategory::InterfaceDeclaration,
        "EnumDeclaration" => QuoteCategory::EnumDeclaration,
        "TypeAliasDeclaration" | "TypeDeclaration" => QuoteCategory::TypeAliasDeclaration,
        "NamespaceDeclaration" => QuoteCategory::NamespaceDeclaration,
        "AnnotationDeclaration" => QuoteCategory::AnnotationDeclaration,
        "MacroDeclaration" => QuoteCategory::MacroDeclaration,
        "ImportDeclaration" => QuoteCategory::ImportDeclaration,
        "ExportDeclaration" => QuoteCategory::ExportDeclaration,
        "Statement" | "StatementNode" => QuoteCategory::Statement,
        "Declaration" | "DeclarationNode" => QuoteCategory::Declaration,
        "ClassMember"
        | "MethodDeclaration"
        | "ClassMethodDeclaration"
        | "ClassFieldDeclaration"
        | "ClassGetterDeclaration"
        | "ClassSetterDeclaration"
        | "ClassConstructorDeclaration"
        | "IndexSignatureDeclaration"
        | "StaticBlockDeclaration" => QuoteCategory::ClassMember,
        "InterfaceMember"
        | "InterfaceFieldDeclaration"
        | "InterfaceMethodDeclaration"
        | "InterfaceGetterDeclaration"
        | "InterfaceSetterDeclaration"
        | "InterfaceCallSignature"
        | "InterfaceConstructSignature" => QuoteCategory::InterfaceMember,
        "Parameter" => QuoteCategory::Parameter,
        "Pattern" | "PatternNode" => QuoteCategory::Pattern,
        "Identifier" => QuoteCategory::Identifier,
        "Annotation" => QuoteCategory::Annotation,
        "Literal" => QuoteCategory::Expression,
        "IntLiteral" | "FloatLiteral" | "StringLiteral" | "BooleanLiteral" | "NullLiteral"
        | "UndefinedLiteral" | "TemplateLiteral" => QuoteCategory::Expression,
        value if value.ends_with("Expression") => QuoteCategory::Expression,
        value if value.ends_with("Statement") => QuoteCategory::Statement,
        value if value.ends_with("Declaration") => QuoteCategory::Declaration,
        value if value.ends_with("Pattern") => QuoteCategory::Pattern,
        _ => QuoteCategory::Generic,
    }
}

pub(super) fn type_node_matches_name(type_node: &TypeNode, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };

    if expected == "SourceFile" || expected == "SourceFileNode" {
        return false;
    }

    match expected {
        "TypeNode" | "Type" => true,
        "TypeReference" | "NamedType" => matches!(
            type_node.kind,
            TypeNodeKind::Named { .. } | TypeNodeKind::Qualified { .. }
        ),
        "ArrayType" | "ArrayTypeNode" => matches!(type_node.kind, TypeNodeKind::Array(_)),
        "IndexedAccessType" => matches!(type_node.kind, TypeNodeKind::IndexedAccess { .. }),
        "TupleType" | "TupleTypeNode" => matches!(type_node.kind, TypeNodeKind::Tuple(_)),
        "UnionType" | "UnionTypeNode" => matches!(type_node.kind, TypeNodeKind::Union(_)),
        "IntersectionType" | "IntersectionTypeNode" => {
            matches!(type_node.kind, TypeNodeKind::Intersection(_))
        }
        "LiteralType" => matches!(type_node.kind, TypeNodeKind::Literal(_)),
        "TypeQuery" | "TypeofType" => matches!(type_node.kind, TypeNodeKind::TypeQuery(_)),
        "ConditionalType" => matches!(type_node.kind, TypeNodeKind::Conditional { .. }),
        "MappedType" => matches!(type_node.kind, TypeNodeKind::Mapped(_)),
        "TemplateLiteralType" => {
            matches!(type_node.kind, TypeNodeKind::TemplateLiteral(_))
        }
        "TypeMatchExpression" => matches!(type_node.kind, TypeNodeKind::Match(_)),
        "FunctionType" | "ArrowFunctionType" => {
            matches!(type_node.kind, TypeNodeKind::Function(_))
        }
        "ObjectType" => matches!(type_node.kind, TypeNodeKind::Object(_)),
        _ => true,
    }
}

pub(super) fn expression_matches_name(kind: &ExpressionKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };

    if expected == "SourceFile" || expected == "SourceFileNode" {
        return false;
    }

    match expected {
        "Expression" | "ExpressionNode" => true,
        "Identifier" | "IdentifierExpression" => matches!(kind, ExpressionKind::Identifier(_)),
        "IntLiteral" => matches!(kind, ExpressionKind::IntLiteral(_)),
        "FloatLiteral" => matches!(kind, ExpressionKind::FloatLiteral(_)),
        "StringLiteral" => matches!(kind, ExpressionKind::StringLiteral(_)),
        "BooleanLiteral" => matches!(kind, ExpressionKind::BooleanLiteral(_)),
        "NullLiteral" => matches!(kind, ExpressionKind::NullLiteral),
        "UndefinedLiteral" => matches!(kind, ExpressionKind::UndefinedLiteral),
        "ThisExpression" => matches!(kind, ExpressionKind::This),
        "SuperExpression" => matches!(kind, ExpressionKind::Super),
        "ArrayLiteral" | "ArrayLiteralExpression" | "ArrayExpression" => {
            matches!(kind, ExpressionKind::ArrayLiteral(_))
        }
        "ParenthesizedExpression" => matches!(kind, ExpressionKind::Parenthesized(_)),
        "UnaryExpression" => matches!(kind, ExpressionKind::Unary { .. }),
        "UpdateExpression" => matches!(kind, ExpressionKind::Update { .. }),
        "BinaryExpression" | "ComparisonExpression" => {
            matches!(
                kind,
                ExpressionKind::Binary { .. } | ExpressionKind::InstanceOf { .. }
            )
        }
        "InstanceOfExpression" => matches!(kind, ExpressionKind::InstanceOf { .. }),
        "ConditionalExpression" | "TernaryExpression" => {
            matches!(kind, ExpressionKind::Conditional { .. })
        }
        "AssignmentExpression" => matches!(kind, ExpressionKind::Assignment { .. }),
        "CallExpression" => matches!(kind, ExpressionKind::Call { .. }),
        "MemberExpression" | "PropertyAccessExpression" => {
            matches!(kind, ExpressionKind::Member { .. })
        }
        "IndexExpression" | "ElementAccessExpression" => {
            matches!(kind, ExpressionKind::Index { .. })
        }
        "NewExpression" => matches!(kind, ExpressionKind::New { .. }),
        "AwaitExpression" => matches!(kind, ExpressionKind::Await(_)),
        "YieldExpression" => matches!(kind, ExpressionKind::Yield(_)),
        "ArrowFunctionExpression" | "ArrowExpression" => {
            matches!(kind, ExpressionKind::Arrow(_))
        }
        "FunctionExpression" | "GeneratorFunctionExpression" => {
            matches!(kind, ExpressionKind::Function(_))
        }
        "ClassExpression" => matches!(kind, ExpressionKind::Class(_)),
        "ImportExpression" | "DynamicImportExpression" => {
            matches!(kind, ExpressionKind::Import(_))
        }
        "AsExpression" | "CastExpression" => matches!(kind, ExpressionKind::As { .. }),
        "MatchExpression" => matches!(kind, ExpressionKind::Match(_)),
        "TemplateLiteral" | "TemplateExpression" => {
            matches!(kind, ExpressionKind::Template(_))
        }
        "QuoteExpression" => matches!(kind, ExpressionKind::Quote(_)),
        "AnnotationExpression" => matches!(kind, ExpressionKind::Annotation(_)),
        name if name.ends_with("Expression") => false,
        _ => true,
    }
}

pub(super) fn statement_matches_name(kind: &StatementKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };

    if expected == "SourceFile" || expected == "SourceFileNode" {
        return false;
    }

    match expected {
        "Statement" | "StatementNode" | "Declaration" | "DeclarationNode" => true,
        "ImportDeclaration" => matches!(kind, StatementKind::Import(_)),
        "ExportDeclaration" => matches!(kind, StatementKind::Export(_)),
        "FunctionDeclaration" => matches!(kind, StatementKind::Function(_)),
        "ClassDeclaration" => matches!(kind, StatementKind::Class(_)),
        "EnumDeclaration" => matches!(kind, StatementKind::Enum(_)),
        "TypeAliasDeclaration" => matches!(kind, StatementKind::TypeAlias(_)),
        "InterfaceDeclaration" => matches!(kind, StatementKind::Interface(_)),
        "NamespaceDeclaration" => matches!(kind, StatementKind::Namespace(_)),
        "AnnotationDeclaration" => matches!(kind, StatementKind::Annotation(_)),
        "MacroDeclaration" => matches!(kind, StatementKind::Macro(_)),
        "VariableStatement" | "VariableDeclaration" => {
            matches!(kind, StatementKind::Variable(_))
        }
        "ReturnStatement" => matches!(kind, StatementKind::Return(_)),
        "IfStatement" => matches!(kind, StatementKind::If(_)),
        "WhileStatement" => matches!(kind, StatementKind::While(_)),
        "DoWhileStatement" => matches!(kind, StatementKind::DoWhile(_)),
        "ForStatement" => matches!(kind, StatementKind::For(_)),
        "ForInStatement" => matches!(kind, StatementKind::ForIn(_)),
        "ForOfStatement" => matches!(kind, StatementKind::ForOf(_)),
        "BreakStatement" => matches!(kind, StatementKind::Break(_)),
        "ContinueStatement" => matches!(kind, StatementKind::Continue(_)),
        "TryStatement" => matches!(kind, StatementKind::Try(_)),
        "UsingStatement" => matches!(kind, StatementKind::Using(_)),
        "BlockStatement" => matches!(kind, StatementKind::Block(_)),
        "ExpressionStatement" => matches!(kind, StatementKind::Expression(_)),
        "EmptyStatement" => matches!(kind, StatementKind::Empty),
        "DeclareGlobalDeclaration" => matches!(kind, StatementKind::DeclareGlobal(_)),
        _ => false,
    }
}

pub(super) fn pattern_matches_name(kind: &PatternKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };

    if expected == "SourceFile" || expected == "SourceFileNode" {
        return false;
    }

    match expected {
        "Pattern" | "PatternNode" => true,
        "BindingPattern" => matches!(kind, PatternKind::Binding(_)),
        "TypePattern" => matches!(kind, PatternKind::Type { .. }),
        "OrPattern" | "UnionPattern" => matches!(kind, PatternKind::Or(_)),
        "ArrayPattern" => matches!(kind, PatternKind::Array(_)),
        "EnumPattern" | "EnumMemberPattern" => matches!(kind, PatternKind::Enum { .. }),
        "WildcardPattern" => matches!(kind, PatternKind::Wildcard),
        "HolePattern" => matches!(kind, PatternKind::Hole),
        "RestPattern" => matches!(kind, PatternKind::Rest(_)),
        "LiteralPattern" => matches!(kind, PatternKind::Literal(_)),
        "FloatConstantPattern" => matches!(kind, PatternKind::FloatConstant(_)),
        name if name.ends_with("Pattern") => false,
        _ => true,
    }
}

pub(super) fn class_member_matches_name(kind: &ClassMemberKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    expected == "ClassMember" || crate::macros::class_member_kind_name(kind) == expected
}

pub(super) fn interface_member_matches_name(
    kind: &InterfaceMemberKind,
    expected: Option<&str>,
) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    expected == "InterfaceMember" || crate::macros::interface_member_kind_name(kind) == expected
}

pub(super) fn is_declaration_statement(kind: &StatementKind) -> bool {
    !matches!(
        kind,
        StatementKind::Variable(_)
            | StatementKind::Return(_)
            | StatementKind::If(_)
            | StatementKind::While(_)
            | StatementKind::DoWhile(_)
            | StatementKind::For(_)
            | StatementKind::ForIn(_)
            | StatementKind::ForOf(_)
            | StatementKind::Break(_)
            | StatementKind::Continue(_)
            | StatementKind::Try(_)
            | StatementKind::Using(_)
            | StatementKind::Block(_)
            | StatementKind::Expression(_)
            | StatementKind::Empty
    )
}

pub(super) fn arrow_body_end(body: &ArrowFunctionBody) -> usize {
    match body {
        ArrowFunctionBody::Block(block) => block.span.end,
        ArrowFunctionBody::Expression(expression) => expression.span.end,
    }
}

pub(super) fn is_catch_pattern(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Binding(_) => true,
        PatternKind::Type {
            binding: Some(_), ..
        } => true,
        PatternKind::Or(alternatives) => {
            !alternatives.is_empty() && alternatives.iter().all(is_catch_pattern)
        }
        _ => false,
    }
}

pub(super) fn is_contextual_identifier_keyword(keyword: Keyword) -> bool {
    matches!(
        keyword,
        Keyword::Type
            | Keyword::From
            | Keyword::As
            | Keyword::Constructor
            | Keyword::Get
            | Keyword::Set
            | Keyword::Readonly
            | Keyword::Static
            | Keyword::Of
            | Keyword::Namespace
            | Keyword::Abstract
            | Keyword::Unknown
            | Keyword::Never
            | Keyword::Infer
    )
}

pub(super) fn is_forbidden_binding_keyword(keyword: Keyword) -> bool {
    keyword.is_reserved_word()
}

pub(super) fn is_forbidden_binding_name(name: &str) -> bool {
    lexer::is_reserved_word(name)
}

pub(super) fn variable_kind(kind: &TokenKind) -> VariableKind {
    match kind {
        TokenKind::Keyword(Keyword::Let) => VariableKind::Let,
        TokenKind::Keyword(Keyword::Const) => VariableKind::Const,
        _ => unreachable!("caller checked the variable keyword"),
    }
}

pub(super) fn binary_operator(kind: &TokenKind) -> Option<(BinaryOperator, u8, bool)> {
    let result = match kind {
        TokenKind::Punctuation(Punctuation::PipePipe) => (BinaryOperator::LogicalOr, 1, false),
        TokenKind::Punctuation(Punctuation::QuestionQuestion) => {
            (BinaryOperator::NullishCoalescing, 1, false)
        }
        TokenKind::Punctuation(Punctuation::AmpersandAmpersand) => {
            (BinaryOperator::LogicalAnd, 2, false)
        }
        TokenKind::Punctuation(Punctuation::Pipe) => (BinaryOperator::BitwiseOr, 3, false),
        TokenKind::Punctuation(Punctuation::Caret) => (BinaryOperator::BitwiseXor, 4, false),
        TokenKind::Punctuation(Punctuation::Ampersand) => (BinaryOperator::BitwiseAnd, 5, false),
        TokenKind::Punctuation(Punctuation::Equal) => (BinaryOperator::Equal, 6, false),
        TokenKind::Punctuation(Punctuation::StrictEqual) => (BinaryOperator::StrictEqual, 6, false),
        TokenKind::Punctuation(Punctuation::NotEqual) => (BinaryOperator::NotEqual, 6, false),
        TokenKind::Punctuation(Punctuation::StrictNotEqual) => {
            (BinaryOperator::StrictNotEqual, 6, false)
        }
        TokenKind::Punctuation(Punctuation::Less) => (BinaryOperator::Less, 7, false),
        TokenKind::Punctuation(Punctuation::LessEqual) => (BinaryOperator::LessEqual, 7, false),
        TokenKind::Punctuation(Punctuation::Greater) => (BinaryOperator::Greater, 7, false),
        TokenKind::Punctuation(Punctuation::GreaterEqual) => {
            (BinaryOperator::GreaterEqual, 7, false)
        }
        TokenKind::Punctuation(Punctuation::Plus) => (BinaryOperator::Add, 9, false),
        TokenKind::Punctuation(Punctuation::Minus) => (BinaryOperator::Subtract, 9, false),
        TokenKind::Punctuation(Punctuation::Star) => (BinaryOperator::Multiply, 10, false),
        TokenKind::Punctuation(Punctuation::Slash) => (BinaryOperator::Divide, 10, false),
        TokenKind::Punctuation(Punctuation::Percent) => (BinaryOperator::Remainder, 10, false),
        TokenKind::Punctuation(Punctuation::StarStar) => (BinaryOperator::Exponent, 11, true),
        _ => return None,
    };

    Some(result)
}

pub(super) fn logical_nullish_conflict(
    left: &Expression,
    operator: BinaryOperator,
    right: &Expression,
) -> bool {
    let is_nullish = |expression: &Expression| {
        matches!(
            expression.kind,
            ExpressionKind::Binary {
                operator: BinaryOperator::NullishCoalescing,
                ..
            }
        )
    };
    let is_logical = |expression: &Expression| {
        matches!(
            expression.kind,
            ExpressionKind::Binary {
                operator: BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr,
                ..
            }
        )
    };

    match operator {
        BinaryOperator::NullishCoalescing => is_logical(left) || is_logical(right),
        BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr => {
            is_nullish(left) || is_nullish(right)
        }
        _ => false,
    }
}

pub(super) fn is_escaped(source: &str, index: usize) -> bool {
    let bytes = source.as_bytes();
    let mut cursor = index;
    let mut count = 0usize;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        count += 1;
        cursor -= 1;
    }
    count % 2 == 1
}

pub(super) fn find_template_expression_end(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = start;
    let mut depth = 0usize;

    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'\'' | b'"' => {
                index = skip_template_quoted(source, index, bytes[index])?;
            }
            b'`' => {
                index = skip_template_quoted(source, index, b'`')?;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index += 2;
                while index < bytes.len() {
                    if bytes[index] == b'\n'
                        || bytes[index] == b'\r'
                        || bytes[index..].starts_with(&[0xE2, 0x80, 0xA8])
                        || bytes[index..].starts_with(&[0xE2, 0x80, 0xA9])
                    {
                        break;
                    }
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                loop {
                    if index + 1 >= bytes.len() {
                        return None;
                    }
                    if bytes[index] == b'*' && bytes[index + 1] == b'/' {
                        index += 2;
                        break;
                    }
                    index += 1;
                }
            }
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' if depth == 0 => return Some(index),
            b'}' => {
                depth -= 1;
                index += 1;
            }
            _ => index += 1,
        }
    }

    None
}

pub(super) fn skip_template_quoted(source: &str, start: usize, quote: u8) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == quote => return Some(index + 1),
            _ => index += 1,
        }
    }
    None
}
