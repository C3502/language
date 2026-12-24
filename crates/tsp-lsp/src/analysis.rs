pub use crate::i18n::Locale;
use crate::text::LineIndex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tsp::ast::*;
use tsp::lexer::{self, Punctuation, TokenKind};
use tsp::operator::OperatorProtocol;
use tsp::resolve::{EditorTypeSite, EditorTypes};
use tsp::stdlib as tsp_stdlib;
use tsp::Span;

pub fn parse_recovering(source: &str, offset: usize) -> Option<(String, SourceFile)> {
    parse_recovering_for_path(source, offset, Path::new(""))
}

pub fn parse_recovering_for_path(
    source: &str,
    offset: usize,
    path: &Path,
) -> Option<(String, SourceFile)> {
    if let Ok(source_file) = tsp::parse_syntax_for_path(source, path) {
        return Some((source.to_owned(), source_file));
    }

    if let Ok(source_file) = tsp::parse_syntax_recovering_for_path(source, path) {
        return Some((source.to_owned(), source_file));
    }

    if let Some(recovered) = recover_unclosed_delimiters(source, offset, path) {
        return Some(recovered);
    }

    if let Some(recovered) = recover_unclosed_delimiters_before_offset(source, offset, path) {
        return Some(recovered);
    }

    recover_by_masking_error_lines(source, offset, path)
}

fn recover_unclosed_delimiters(
    source: &str,
    offset: usize,
    path: &Path,
) -> Option<(String, SourceFile)> {
    let tokens = lexer::tokenize(source).ok()?;
    let mut open_delimiters = Vec::new();
    for token in tokens {
        let closer = match token.kind {
            TokenKind::Punctuation(Punctuation::LeftParen) => ')',
            TokenKind::Punctuation(Punctuation::LeftBracket) => ']',
            TokenKind::Punctuation(Punctuation::LeftBrace) => '}',
            TokenKind::Punctuation(Punctuation::RightParen) => {
                close_delimiter(&mut open_delimiters, ')');
                continue;
            }
            TokenKind::Punctuation(Punctuation::RightBracket) => {
                close_delimiter(&mut open_delimiters, ']');
                continue;
            }
            TokenKind::Punctuation(Punctuation::RightBrace) => {
                close_delimiter(&mut open_delimiters, '}');
                continue;
            }
            _ => continue,
        };
        open_delimiters.push((token.span.start, closer));
    }

    let offset = floor_char_boundary(source, offset.min(source.len()));
    let closers = open_delimiters
        .iter()
        .rev()
        .filter_map(|(start, closer)| (*start < offset).then_some(*closer))
        .collect::<String>();
    if closers.is_empty() {
        return None;
    }

    let mut recovered = String::with_capacity(source.len() + closers.len() + 1);
    recovered.push_str(&source[..offset]);
    recovered.push('\n');
    recovered.push_str(&closers);
    recovered.push_str(&source[offset..]);
    tsp::parse_syntax_recovering_for_path(&recovered, path)
        .ok()
        .map(|source_file| (recovered, source_file))
}

/// Closes delimiters that are still open at `offset` by parsing the prefix up
/// to the cursor. Later closing tokens already in the document may belong to
/// an enclosing construct (for example an unfinished chained call inside a
/// macro body), which makes the whole-file delimiter stack look balanced.
fn recover_unclosed_delimiters_before_offset(
    source: &str,
    offset: usize,
    path: &Path,
) -> Option<(String, SourceFile)> {
    let offset = floor_char_boundary(source, offset.min(source.len()));
    let tokens = lexer::tokenize(&source[..offset]).ok()?;
    let mut open_delimiters = Vec::new();
    for token in tokens {
        match token.kind {
            TokenKind::Punctuation(Punctuation::LeftParen) => {
                open_delimiters.push((token.span.start, ')'));
            }
            TokenKind::Punctuation(Punctuation::LeftBracket) => {
                open_delimiters.push((token.span.start, ']'));
            }
            TokenKind::Punctuation(Punctuation::LeftBrace) => {
                open_delimiters.push((token.span.start, '}'));
            }
            TokenKind::Punctuation(Punctuation::RightParen) => {
                close_delimiter(&mut open_delimiters, ')');
            }
            TokenKind::Punctuation(Punctuation::RightBracket) => {
                close_delimiter(&mut open_delimiters, ']');
            }
            TokenKind::Punctuation(Punctuation::RightBrace) => {
                close_delimiter(&mut open_delimiters, '}');
            }
            _ => {}
        }
    }
    let closers = open_delimiters
        .iter()
        .rev()
        .map(|(_, closer)| *closer)
        .collect::<String>();
    if closers.is_empty() {
        return None;
    }
    let mut recovered = String::with_capacity(offset + closers.len() + 1);
    recovered.push_str(&source[..offset]);
    recovered.push('\n');
    recovered.push_str(&closers);
    tsp::parse_syntax_recovering_for_path(&recovered, path)
        .ok()
        .map(|source_file| (recovered, source_file))
}

fn recover_by_masking_error_lines(
    source: &str,
    offset: usize,
    path: &Path,
) -> Option<(String, SourceFile)> {
    let mut recovered = source.to_owned();
    let mut masked_lines = HashSet::new();
    let attempts = LineIndex::new(source)
        .line_content_ranges(source)
        .len()
        .saturating_add(2);

    for _ in 0..attempts {
        match tsp::parse_syntax_recovering_for_path(&recovered, path) {
            Ok(source_file) => return Some((recovered, source_file)),
            Err(diagnostics) => {
                let diagnostic = diagnostics.first()?;
                let candidates =
                    recoverable_line_ranges(&recovered, diagnostic.span.start, &masked_lines);
                if candidates.is_empty() {
                    return None;
                }

                // A parser error can be reported on a valid statement after an
                // earlier line opened an invalid construct. Try nearby lines
                // before discarding the statement at the reported location.
                let mut best_recovery = None;
                for (line_start, line_end) in &candidates {
                    let mut candidate = recovered.clone();
                    mask_line(&mut candidate, *line_start, *line_end);
                    let mut candidate_masked = masked_lines.clone();
                    candidate_masked.insert(*line_start);
                    match tsp::parse_syntax_recovering_for_path(&candidate, path) {
                        Ok(source_file) => {
                            consider_recovery(&mut best_recovery, candidate, source_file, 1, true);
                        }
                        Err(next_diagnostics) => {
                            if let Some((candidate, source_file)) =
                                recover_unclosed_delimiters(&candidate, offset, path)
                            {
                                consider_recovery(
                                    &mut best_recovery,
                                    candidate,
                                    source_file,
                                    1,
                                    false,
                                );
                            }
                            let Some(next_diagnostic) = next_diagnostics.first() else {
                                continue;
                            };
                            for (next_start, next_end) in recoverable_line_ranges(
                                &candidate,
                                next_diagnostic.span.start,
                                &candidate_masked,
                            ) {
                                let mut nested = candidate.clone();
                                mask_line(&mut nested, next_start, next_end);
                                if let Ok(source_file) =
                                    tsp::parse_syntax_recovering_for_path(&nested, path)
                                {
                                    consider_recovery(
                                        &mut best_recovery,
                                        nested,
                                        source_file,
                                        2,
                                        true,
                                    );
                                } else if let Some((nested, source_file)) =
                                    recover_unclosed_delimiters(&nested, offset, path)
                                {
                                    consider_recovery(
                                        &mut best_recovery,
                                        nested,
                                        source_file,
                                        2,
                                        false,
                                    );
                                }
                            }
                        }
                    }
                }
                if let Some((source, source_file, _, _)) = best_recovery {
                    return Some((source, source_file));
                }

                let (line_start, line_end) = candidates[0];
                mask_line(&mut recovered, line_start, line_end);
                masked_lines.insert(line_start);
            }
        }
    }

    None
}

fn recoverable_line_ranges(
    source: &str,
    offset: usize,
    masked_lines: &HashSet<usize>,
) -> Vec<(usize, usize)> {
    let offset = floor_char_boundary(source, offset.min(source.len()));

    let line_ranges = LineIndex::new(source).line_content_ranges(source);
    let line_index = line_ranges
        .partition_point(|(line_start, _)| *line_start <= offset)
        .saturating_sub(1);
    let mut candidates = Vec::new();
    for (line_start, line_end) in line_ranges.into_iter().take(line_index + 1).rev() {
        if line_end > line_start && !masked_lines.contains(&line_start) {
            candidates.push((line_start, line_end));
            if candidates.len() == 16 {
                break;
            }
        }
    }
    candidates
}

fn floor_char_boundary(source: &str, mut offset: usize) -> usize {
    while offset > 0 && !source.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn mask_line(source: &mut String, line_start: usize, line_end: usize) {
    let replacement = source[line_start..line_end]
        .chars()
        .map(|character| " ".repeat(character.len_utf8()))
        .collect::<String>();
    source.replace_range(line_start..line_end, &replacement);
}

fn consider_recovery(
    best: &mut Option<(String, SourceFile, usize, bool)>,
    source: String,
    source_file: SourceFile,
    masked_line_count: usize,
    is_plain: bool,
) {
    let score = source_file.statements.len();
    let replace =
        best.as_ref()
            .is_none_or(|(_, best_file, best_masked_line_count, best_is_plain)| {
                score > best_file.statements.len()
                    || (score == best_file.statements.len()
                        && (is_plain && !best_is_plain
                            || is_plain == *best_is_plain
                                && masked_line_count < *best_masked_line_count))
            });
    if replace {
        *best = Some((source, source_file, masked_line_count, is_plain));
    }
}

fn close_delimiter(open_delimiters: &mut Vec<(usize, char)>, closer: char) {
    if let Some(index) = open_delimiters
        .iter()
        .rposition(|(_, expected)| *expected == closer)
    {
        open_delimiters.truncate(index);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Module,
    Namespace,
    Class,
    Method,
    Property,
    Field,
    Constructor,
    Enum,
    Interface,
    TypeAlias,
    Function,
    Variable,
    Constant,
    EnumMember,
    TypeParameter,
    Parameter,
    Operator,
    Annotation,
    Macro,
}

impl SymbolKind {
    pub fn lsp_kind(self) -> u8 {
        match self {
            Self::Module => 2,
            Self::Namespace => 3,
            Self::Class => 5,
            Self::Method => 6,
            Self::Property => 7,
            Self::Field => 8,
            Self::Constructor => 9,
            Self::Enum => 10,
            Self::Interface => 11,
            Self::TypeAlias => 11,
            Self::Function => 12,
            Self::Variable | Self::Parameter => 13,
            Self::Constant => 14,
            Self::EnumMember => 22,
            Self::TypeParameter => 26,
            Self::Operator => 25,
            Self::Annotation => 27,
            Self::Macro => 28,
        }
    }

    pub fn completion_kind(self) -> u8 {
        match self {
            Self::Module => 9,
            Self::Namespace => 9,
            Self::Class => 7,
            Self::Method => 2,
            Self::Property | Self::Field => 5,
            Self::Constructor => 4,
            Self::Enum => 13,
            Self::Interface => 8,
            Self::TypeAlias => 8,
            Self::Function => 3,
            Self::Variable | Self::Parameter => 6,
            Self::Constant => 21,
            Self::EnumMember => 20,
            Self::TypeParameter => 25,
            Self::Operator => 24,
            Self::Annotation => 26,
            Self::Macro => 27,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Namespace => "namespace",
            Self::Class => "class",
            Self::Method => "method",
            Self::Property => "property",
            Self::Field => "field",
            Self::Constructor => "constructor",
            Self::Enum => "enum",
            Self::Interface => "interface",
            Self::TypeAlias => "type alias",
            Self::Function => "function",
            Self::Variable => "variable",
            Self::Constant => "constant",
            Self::EnumMember => "enum member",
            Self::TypeParameter => "type parameter",
            Self::Parameter => "parameter",
            Self::Operator => "operator",
            Self::Annotation => "annotation",
            Self::Macro => "macro",
        }
    }
}

pub fn is_type_declaration_kind(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum | SymbolKind::TypeAlias
    )
}

fn has_declared_type(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Variable
            | SymbolKind::Constant
            | SymbolKind::Field
            | SymbolKind::Property
            | SymbolKind::Parameter
    )
}

pub const SEMANTIC_TOKEN_TYPES: [&str; 16] = [
    "namespace",
    "class",
    "interface",
    "enum",
    "type",
    "typeParameter",
    "function",
    "method",
    "variable",
    "parameter",
    "property",
    "enumMember",
    "decorator",
    "keyword",
    "annotation",
    "macro",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticTokenType {
    Namespace,
    Class,
    Interface,
    Enum,
    Type,
    TypeParameter,
    Function,
    Method,
    Variable,
    Parameter,
    Property,
    EnumMember,
    Decorator,
    Keyword,
    Annotation,
    Macro,
}

impl SemanticTokenType {
    pub const fn index(self) -> u8 {
        match self {
            Self::Namespace => 0,
            Self::Class => 1,
            Self::Interface => 2,
            Self::Enum => 3,
            Self::Type => 4,
            Self::TypeParameter => 5,
            Self::Function => 6,
            Self::Method => 7,
            Self::Variable => 8,
            Self::Parameter => 9,
            Self::Property => 10,
            Self::EnumMember => 11,
            Self::Decorator => 12,
            Self::Keyword => 13,
            Self::Annotation => 14,
            Self::Macro => 15,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Declaration {
    pub name: String,
    pub span: Span,
    pub full_span: Span,
    pub kind: SymbolKind,
    pub detail: String,
    pub scope: Span,
    pub lexical: bool,
    pub member: bool,
    pub container: Option<String>,
    pub container_span: Option<Span>,
    pub type_name: Option<String>,
    pub import_source: Option<String>,
    pub imported_name: Option<String>,
    pub import_kind: Option<ImportKind>,
    pub access: Option<AccessModifier>,
    pub is_static: bool,
    pub base_type: Option<String>,
    pub alias_target: Option<String>,
    pub quote_scope: Option<Span>,
}

impl Declaration {
    pub fn visibility(&self) -> AccessModifier {
        self.access.unwrap_or(AccessModifier::Public)
    }

    fn lexical_order(&self, offset: usize) -> (bool, usize, bool, std::cmp::Reverse<usize>) {
        (
            !self.span.contains(offset),
            self.scope.len(),
            self.span.start > offset,
            std::cmp::Reverse(self.span.start),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKind {
    Default,
    Named,
    Namespace,
}

impl ImportKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Named => "named",
            Self::Namespace => "namespace",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportBinding {
    pub name: String,
    pub span: Span,
    pub declaration_index: Option<usize>,
    pub module_source: Option<String>,
    pub imported_name: Option<String>,
    pub is_type_only: bool,
}

#[derive(Debug, Clone)]
pub struct NamespaceMember {
    pub namespace: String,
    pub name: String,
    pub declaration_index: usize,
    pub exported: bool,
}

#[derive(Debug, Clone)]
pub struct OutlineSymbol {
    pub name: String,
    pub detail: String,
    pub kind: SymbolKind,
    pub span: Span,
    pub selection_span: Span,
    pub children: Vec<OutlineSymbol>,
}

#[derive(Debug, Clone)]
pub struct Word {
    pub text: String,
    pub span: Span,
    pub member: bool,
    pub receiver: Option<String>,
    pub quote_scope: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticToken {
    pub span: Span,
    pub token_type: SemanticTokenType,
}

#[derive(Debug, Clone)]
pub struct Completion {
    pub label: String,
    pub kind: u8,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeReference {
    pub name: String,
    pub arguments: Vec<TypeReference>,
}

impl TypeReference {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }

        let Some(open) = top_level_angle_open(text) else {
            return Some(Self {
                name: text.to_owned(),
                arguments: Vec::new(),
            });
        };
        if !text.ends_with('>') {
            return None;
        }
        let name = text.get(..open)?.trim();
        if name.is_empty() {
            return None;
        }
        let arguments = split_top_level_types(text.get(open + 1..text.len() - 1)?, ',')
            .into_iter()
            .map(|argument| Self::parse(&argument))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            name: name.to_owned(),
            arguments,
        })
    }

    pub fn render(&self) -> String {
        if self.arguments.is_empty() {
            return self.name.clone();
        }
        format!(
            "{}<{}>",
            self.name,
            self.arguments
                .iter()
                .map(Self::render)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

pub fn split_top_level_types(text: &str, separator: char) -> Vec<String> {
    let mut values = Vec::new();
    let mut start = 0usize;
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            _ => {}
        }
        if character == separator && angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
            values.push(text[start..index].trim().to_owned());
            start = index + character.len_utf8();
        }
    }
    values.push(text[start..].trim().to_owned());
    values
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect()
}

pub fn substitute_type_parameters(text: &str, substitutions: &HashMap<String, String>) -> String {
    if substitutions.is_empty() {
        return text.to_owned();
    }
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while cursor < text.len() {
        let rest = &text[cursor..];
        let Some(character) = rest.chars().next() else {
            break;
        };
        if is_type_identifier_start(character) {
            let start = cursor;
            cursor += character.len_utf8();
            while cursor < text.len() {
                let next = text[cursor..].chars().next().expect("character");
                if !is_type_identifier_continue(next) {
                    break;
                }
                cursor += next.len_utf8();
            }
            let identifier = &text[start..cursor];
            if let Some(substitution) = substitutions.get(identifier) {
                output.push_str(substitution);
            } else {
                output.push_str(identifier);
            }
        } else {
            output.push(character);
            cursor += character.len_utf8();
        }
    }
    output
}

/// Strip checker-provided standard-library qualification such as
/// `<std:std/collections>::` from a rendered type name.
pub(crate) fn normalize_std_type_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with("<std:") {
            if let Some(close) = rest.find(">::") {
                cursor += close + 3;
                continue;
            }
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        output.push(character);
        cursor += character.len_utf8();
    }
    output
}

fn top_level_angle_open(text: &str) -> Option<usize> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            '<' if paren == 0 && bracket == 0 && brace == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

fn is_type_identifier_start(character: char) -> bool {
    character.is_alphabetic() || matches!(character, '_' | '$')
}

fn is_type_identifier_continue(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '$')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldingRange {
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleReference {
    pub span: Span,
    pub source: String,
    pub is_type_only: bool,
    pub is_dynamic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdNamespaceMemberInfo {
    pub module: String,
    pub namespace: String,
    pub name: String,
    pub kind: crate::stdlib_files::DeclarationKind,
    pub span: Span,
    pub full_span: Span,
    pub return_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StdWordInfo {
    pub module: String,
    pub export: Option<tsp_stdlib::StdExport>,
    pub enum_name: Option<String>,
    pub enum_member: Option<tsp_stdlib::StdEnumMember>,
    pub qualified_enum_member: Option<QualifiedEnumMemberInfo>,
    pub contract: Option<tsp_stdlib::StdTypeContract>,
    pub member: Option<tsp_stdlib::StdMember>,
    pub prelude_member: Option<PreludeMemberInfo>,
    pub ast_member: Option<AstMemberInfo>,
    pub namespace_member: Option<StdNamespaceMemberInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualifiedEnumMemberInfo {
    pub enum_name: String,
    pub member_name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StdDefinitionKind {
    Export,
    EnumMember,
    ContractMember,
    NamespaceMember,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdDefinition {
    pub key: String,
    pub uri: String,
    pub module: String,
    pub kind: StdDefinitionKind,
    pub container: String,
    pub name: String,
    pub detail: String,
    pub span: Span,
    pub token_type: Option<SemanticTokenType>,
}

impl StdDefinition {
    fn new(
        module: &str,
        kind: StdDefinitionKind,
        container: impl Into<String>,
        name: impl Into<String>,
        detail: String,
        span: Span,
    ) -> Self {
        let container = container.into();
        let name = name.into();
        Self {
            key: format!(
                "std-definition:{module}:{container}:{name}:{}",
                detail.as_str()
            ),
            uri: crate::stdlib_files::std_definition_uri(module, &[]),
            module: module.to_owned(),
            kind,
            container,
            name,
            detail,
            span,
            token_type: None,
        }
    }

    fn with_token_type(mut self, token_type: Option<SemanticTokenType>) -> Self {
        self.token_type = token_type;
        self
    }
}

pub fn std_definition_uri(module: &str, path: &[&str]) -> String {
    crate::stdlib_files::std_definition_uri(module, path)
}

pub fn std_export_definition(module: &str, export: &tsp_stdlib::StdExport) -> StdDefinition {
    let span = crate::stdlib_files::file(module)
        .and_then(|file| file.declaration_span(export.name))
        .unwrap_or_else(|| Span::empty(0));
    StdDefinition::new(
        module,
        StdDefinitionKind::Export,
        module,
        export.name,
        std_export_detail(module, export),
        span,
    )
    .with_token_type(Some(std_export_semantic_token_type(module, export)))
}

pub fn std_enum_member_definition(
    module: &str,
    enum_name: &str,
    member: &tsp_stdlib::StdEnumMember,
) -> StdDefinition {
    let span = crate::stdlib_files::file(module)
        .and_then(|file| file.enum_member_span(enum_name, member.name))
        .unwrap_or_else(|| Span::empty(0));
    StdDefinition::new(
        module,
        StdDefinitionKind::EnumMember,
        enum_name,
        member.name,
        format!("enum member {enum_name}.{}", member.name),
        span,
    )
    .with_token_type(Some(SemanticTokenType::EnumMember))
}

pub fn std_qualified_enum_member_definition(
    module: &str,
    member: &QualifiedEnumMemberInfo,
) -> StdDefinition {
    let span = crate::stdlib_files::file(module)
        .and_then(|file| file.enum_member_span(&member.enum_name, &member.member_name))
        .unwrap_or(member.span);
    StdDefinition::new(
        module,
        StdDefinitionKind::EnumMember,
        member.enum_name.clone(),
        member.member_name.clone(),
        format!("enum member {}.{}", member.enum_name, member.member_name),
        span,
    )
    .with_token_type(Some(SemanticTokenType::EnumMember))
}

pub fn std_contract_member_definition(
    contract: tsp_stdlib::StdTypeContract,
    member: &tsp_stdlib::StdMember,
) -> StdDefinition {
    let span = crate::stdlib_files::file(contract.specifier)
        .and_then(|file| file.member_span(contract.name, member.name))
        .unwrap_or_else(|| Span::empty(0));
    StdDefinition::new(
        contract.specifier,
        StdDefinitionKind::ContractMember,
        contract.name,
        member.name,
        std_contract_member_detail(contract, *member, member.is_static),
        span,
    )
}

pub fn std_prelude_member_definition(member: &PreludeMemberInfo) -> StdDefinition {
    StdDefinition::new(
        &member.module,
        StdDefinitionKind::ContractMember,
        member.owner.clone(),
        member.name.clone(),
        format!("standard library member {}.{}", member.owner, member.name),
        member.span,
    )
}

pub fn std_namespace_member_definition(
    module: &str,
    member: &StdNamespaceMemberInfo,
) -> StdDefinition {
    let classification = match member.kind {
        crate::stdlib_files::DeclarationKind::Function => "function",
        crate::stdlib_files::DeclarationKind::Class => "class",
        crate::stdlib_files::DeclarationKind::Interface => "interface",
        crate::stdlib_files::DeclarationKind::Enum => "enum",
        crate::stdlib_files::DeclarationKind::TypeAlias => "type alias",
        crate::stdlib_files::DeclarationKind::Const => "constant",
        crate::stdlib_files::DeclarationKind::Let => "variable",
        crate::stdlib_files::DeclarationKind::Macro => "macro",
        crate::stdlib_files::DeclarationKind::Annotation => "annotation",
        crate::stdlib_files::DeclarationKind::Namespace => "namespace",
        crate::stdlib_files::DeclarationKind::Export => "export",
    };
    StdDefinition::new(
        module,
        StdDefinitionKind::NamespaceMember,
        member.namespace.clone(),
        member.name.clone(),
        format!(
            "standard library {classification} {}.{}",
            member.namespace, member.name
        ),
        member.span,
    )
    .with_token_type(declaration_kind_semantic_token_type(member.kind))
}

pub fn declaration_kind_semantic_token_type(
    kind: crate::stdlib_files::DeclarationKind,
) -> Option<SemanticTokenType> {
    use crate::stdlib_files::DeclarationKind;
    Some(match kind {
        DeclarationKind::Namespace => SemanticTokenType::Namespace,
        DeclarationKind::Class => SemanticTokenType::Class,
        DeclarationKind::Interface => SemanticTokenType::Interface,
        DeclarationKind::Enum => SemanticTokenType::Enum,
        DeclarationKind::TypeAlias => SemanticTokenType::Type,
        DeclarationKind::Function => SemanticTokenType::Function,
        DeclarationKind::Const | DeclarationKind::Let => SemanticTokenType::Variable,
        DeclarationKind::Annotation => SemanticTokenType::Annotation,
        DeclarationKind::Macro => SemanticTokenType::Macro,
        DeclarationKind::Export => return None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AstMemberInfo {
    pub contract_name: String,
    pub name: String,
    pub signature: String,
    pub return_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreludeMemberInfo {
    pub module: String,
    pub owner: String,
    pub name: String,
    pub kind: crate::stdlib_files::StdTypeMemberKind,
    pub is_static: bool,
    pub readonly: bool,
    pub signature: String,
    pub return_type: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleSpecifierAt {
    pub value: String,
    pub prefix: String,
    pub span: Span,
    pub full_span: Span,
    pub quote: char,
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureParameter {
    pub label: String,
    pub type_name: Option<String>,
    pub optional: bool,
    pub is_rest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberContext {
    pub class_name: String,
    pub is_static: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub declaration_index: usize,
    pub name: String,
    pub container: Option<String>,
    pub member: bool,
    pub is_constructor: bool,
    pub label: String,
    pub return_type: Option<String>,
    pub parameters: Vec<SignatureParameter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureHelp {
    pub signatures: Vec<Signature>,
    pub active_signature: usize,
    pub active_parameter: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallArgumentSite {
    pub span: Span,
    pub index: usize,
    pub is_spread: bool,
    pub is_trailing_closure: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSite {
    pub span: Span,
    pub callee_span: Span,
    pub member: bool,
    pub is_new: bool,
    pub arguments: Vec<CallArgumentSite>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteScopeInfo {
    pub span: Span,
    pub interpolations: Vec<Span>,
}

#[derive(Debug, Clone, Default)]
pub struct Analysis {
    pub arrow_returns: Vec<(usize, String)>,
    pub macro_returns: Vec<(usize, String)>,
    pub member_receivers: Vec<MemberReceiver>,
    pub operators: Vec<(Span, OperatorProtocol)>,
    pub declarations: Vec<Declaration>,
    pub(crate) implemented_interfaces: HashMap<usize, Vec<String>>,
    pub signatures: Vec<Signature>,
    pub exports: Vec<ExportBinding>,
    pub namespace_members: Vec<NamespaceMember>,
    pub outline: Vec<OutlineSymbol>,
    pub folding_ranges: Vec<FoldingRange>,
    pub module_references: Vec<ModuleReference>,
    pub call_sites: Vec<CallSite>,
    pub match_expressions: Vec<MatchExpression>,
    quote_scopes: Vec<QuoteScopeInfo>,
    quote_syntax_spans: Vec<Span>,
    declarations_by_name: HashMap<String, Vec<usize>>,
    member_declarations_by_name: HashMap<String, Vec<usize>>,
    declaration_span_order: Vec<usize>,
    declaration_span_prefix_max_end: Vec<usize>,
    namespace_members_by_key: HashMap<(String, String), Vec<usize>>,
    namespace_declarations: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct MemberReceiver {
    pub property: Span,
    pub expression: Span,
    pub type_name: Option<String>,
    pub is_path: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ResolvedPath {
    Namespace(String),
    Declaration(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuoteScopeFilter {
    Module,
    Quote(Span),
}

impl Analysis {
    pub fn new(source: &str, source_file: &SourceFile) -> Self {
        Self::with_types(source, source_file, &EditorTypes::new())
    }

    pub fn with_types(source: &str, source_file: &SourceFile, types: &EditorTypes) -> Self {
        let mut builder = IndexBuilder {
            arrow_returns: Vec::new(),
            macro_returns: Vec::new(),
            source,
            types,
            operators: Vec::new(),
            member_receivers: Vec::new(),
            declarations: Vec::new(),
            implemented_interfaces: HashMap::new(),
            signatures: Vec::new(),
            quote_scopes: Vec::new(),
            quote_syntax_spans: Vec::new(),
            module_references: Vec::new(),
            call_sites: Vec::new(),
            match_expressions: Vec::new(),
        };
        let module_scope = Span::new(
            source_file.span.start,
            source_file.span.end.saturating_add(1),
        );
        builder.visit_statements(&source_file.statements, module_scope, None);
        let exports = build_exports(&source_file.statements, &builder.declarations);
        let namespace_members =
            build_namespace_members(&source_file.statements, &builder.declarations);
        let mut module_references = builder.module_references;
        collect_module_references(&source_file.statements, &mut module_references);
        module_references.sort_by_key(|reference| (reference.span.start, reference.span.end));
        module_references.dedup_by(|left, right| left.span == right.span);
        let mut analysis = Self {
            declarations: builder.declarations,
            arrow_returns: builder.arrow_returns,
            macro_returns: builder.macro_returns,
            operators: builder.operators,
            member_receivers: builder.member_receivers,
            implemented_interfaces: builder.implemented_interfaces,
            signatures: builder.signatures,
            exports,
            namespace_members,
            outline: build_outline(source, &source_file.statements),
            folding_ranges: build_folding_ranges(source),
            module_references,
            call_sites: builder.call_sites,
            match_expressions: builder.match_expressions,
            quote_scopes: builder.quote_scopes,
            quote_syntax_spans: builder.quote_syntax_spans,
            declarations_by_name: HashMap::new(),
            member_declarations_by_name: HashMap::new(),
            declaration_span_order: Vec::new(),
            declaration_span_prefix_max_end: Vec::new(),
            namespace_members_by_key: HashMap::new(),
            namespace_declarations: Vec::new(),
        };
        analysis.build_indexes();
        analysis
    }

    fn build_indexes(&mut self) {
        for (index, declaration) in self.declarations.iter().enumerate() {
            self.declarations_by_name
                .entry(declaration.name.clone())
                .or_default()
                .push(index);
            if declaration.member {
                self.member_declarations_by_name
                    .entry(declaration.name.clone())
                    .or_default()
                    .push(index);
            }
            if declaration.kind == SymbolKind::Namespace {
                self.namespace_declarations.push(index);
            }
        }
        let mut order = (0..self.declarations.len()).collect::<Vec<_>>();
        order.sort_by_key(|&index| {
            let span = self.declarations[index].span;
            (span.start, span.end)
        });
        let mut max_end = 0usize;
        for &index in &order {
            max_end = max_end.max(self.declarations[index].span.end);
            self.declaration_span_prefix_max_end.push(max_end);
        }
        self.declaration_span_order = order;
        for (index, member) in self.namespace_members.iter().enumerate() {
            self.namespace_members_by_key
                .entry((member.namespace.clone(), member.name.clone()))
                .or_default()
                .push(index);
        }
    }

    pub fn is_quote_syntax(&self, offset: usize) -> bool {
        self.quote_syntax_spans
            .iter()
            .any(|span| span.start <= offset && offset < span.end)
    }

    pub fn navigation_words(&self, source: &str) -> Vec<Word> {
        let mut words = words(source)
            .into_iter()
            .map(|mut word| {
                word.quote_scope = self.quote_scope_at(word.span.start);
                word
            })
            .filter(|word| word.quote_scope.is_some() || !self.is_quote_syntax(word.span.start))
            .collect::<Vec<_>>();
        words.sort_by_key(|word| word.span.start);
        words
    }

    pub fn navigation_word_at(&self, source: &str, offset: usize) -> Option<Word> {
        self.navigation_words(source)
            .into_iter()
            .rev()
            .find(|word| {
                (word.span.start <= offset && offset < word.span.end)
                    || (word.span.end == offset && word.span.start < offset)
            })
    }

    pub fn quote_scopes(&self) -> &[QuoteScopeInfo] {
        &self.quote_scopes
    }

    pub fn quote_scope_at(&self, offset: usize) -> Option<Span> {
        self.quote_scopes
            .iter()
            .filter(|scope| scope.span.contains(offset))
            .filter(|scope| {
                !scope
                    .interpolations
                    .iter()
                    .any(|interpolation| interpolation.contains(offset))
            })
            .min_by_key(|scope| scope.span.len())
            .map(|scope| scope.span)
    }

    fn declaration_scope_filter(&self, index: usize) -> QuoteScopeFilter {
        self.declarations
            .get(index)
            .map_or(QuoteScopeFilter::Module, |declaration| {
                declaration
                    .quote_scope
                    .map_or(QuoteScopeFilter::Module, QuoteScopeFilter::Quote)
            })
    }

    fn preferred_scope_filter(&self, offset: usize) -> QuoteScopeFilter {
        self.quote_scope_at(offset)
            .map_or(QuoteScopeFilter::Module, QuoteScopeFilter::Quote)
    }

    pub fn declaration_index_for_span(&self, span: Span, name: &str) -> Option<usize> {
        let start = self
            .declaration_span_order
            .partition_point(|&index| self.declarations[index].span.start < span.start);
        for &index in &self.declaration_span_order[start..] {
            let declaration = &self.declarations[index];
            if declaration.span.start != span.start {
                break;
            }
            if declaration.span == span && declaration.name == name {
                return Some(index);
            }
        }
        None
    }

    pub fn declaration_index_at(&self, offset: usize) -> Option<usize> {
        let count = self
            .declaration_span_order
            .partition_point(|&index| self.declarations[index].span.start <= offset);
        let mut best: Option<(usize, usize)> = None;
        let mut position = count;
        while position > 0 {
            position -= 1;
            if self.declaration_span_prefix_max_end[position] <= offset {
                break;
            }
            let index = self.declaration_span_order[position];
            let declaration = &self.declarations[index];
            if declaration.span.end > offset && declaration.span.start <= offset {
                let len = declaration.span.len();
                if best.is_none_or(|(best_len, _)| len < best_len) {
                    best = Some((len, index));
                }
            }
        }
        best.map(|(_, index)| index)
    }

    pub fn declared_type_index(&self, declaration_index: usize) -> Option<usize> {
        let declaration = self.declarations.get(declaration_index)?;
        if is_type_declaration_kind(declaration.kind) {
            return Some(declaration_index);
        }
        if !has_declared_type(declaration.kind) {
            return None;
        }
        let type_name = declaration.type_name.as_deref()?;
        self.resolve_type_declaration(type_name, declaration.span.start)
    }

    pub fn type_definition(&self, word: &Word) -> Option<usize> {
        let declaration_index = self.resolve_word(word)?;
        let type_index = self.declared_type_index(declaration_index)?;
        self.declarations
            .get(type_index)
            .is_some_and(|declaration| is_type_declaration_kind(declaration.kind))
            .then_some(type_index)
    }

    /// Whether the word names an import binding rather than a use of it.
    pub fn is_import_site(&self, word: &Word) -> bool {
        let Some(index) = self.declaration_index_at(word.span.start) else {
            return false;
        };
        let Some(declaration) = self.declarations.get(index) else {
            return false;
        };
        declaration.import_source.is_some() && declaration.name == word.text
    }

    pub fn resolve_word(&self, word: &Word) -> Option<usize> {
        if let Some(index) = self.declaration_index_at(word.span.start) {
            if self.declarations[index].name == word.text {
                return Some(index);
            }
        }

        if word.member {
            let Some(receiver) = word.receiver.as_deref() else {
                return self.resolve_name(&word.text, word.span.start, true, None);
            };
            if let Some(resolved) = self.resolve_path(receiver, word.span.start) {
                return match resolved {
                    ResolvedPath::Namespace(namespace) => {
                        self.resolve_namespace_member(&namespace, &word.text, word.span.start)
                    }
                    ResolvedPath::Declaration(index) => {
                        let declaration = &self.declarations[index];
                        let container = declaration
                            .type_name
                            .clone()
                            .unwrap_or_else(|| declaration.name.clone());
                        self.resolve_member(
                            &word.text,
                            word.span.start,
                            Some(container.as_str()),
                            self.declaration_scope_filter(index),
                        )
                    }
                };
            }
            if self.receiver_starts_with_namespace(receiver, word.span.start) {
                return None;
            }
            let receiver = receiver.rsplit('.').next().unwrap_or(receiver);
            let receiver_declaration = self.resolve_lexical(receiver, word.span.start);
            let container = receiver_declaration
                .map(|index| {
                    let declaration = &self.declarations[index];
                    declaration
                        .type_name
                        .clone()
                        .unwrap_or_else(|| declaration.name.clone())
                })
                .or_else(|| Some(receiver.to_owned()));
            let filter = receiver_declaration.map_or(QuoteScopeFilter::Module, |index| {
                self.declaration_scope_filter(index)
            });
            self.resolve_member(&word.text, word.span.start, container.as_deref(), filter)
        } else {
            self.resolve_name(&word.text, word.span.start, false, None)
        }
    }

    pub fn resolve_name(
        &self,
        name: &str,
        offset: usize,
        member: bool,
        container: Option<&str>,
    ) -> Option<usize> {
        if member {
            let scope = self.quote_scope_at(offset);
            if let Some(scope) = scope {
                if let Some(index) =
                    self.resolve_member(name, offset, container, QuoteScopeFilter::Quote(scope))
                {
                    return Some(index);
                }
            }
            self.resolve_member(name, offset, container, QuoteScopeFilter::Module)
        } else {
            self.resolve_lexical(name, offset)
        }
    }

    pub fn semantic_tokens(&self, source: &str) -> Vec<SemanticToken> {
        self.semantic_tokens_with(source, |_| None)
    }

    pub(crate) fn semantic_tokens_with(
        &self,
        source: &str,
        cross_file_type: impl Fn(&Word) -> Option<SemanticTokenType>,
    ) -> Vec<SemanticToken> {
        let decorators = decorator_spans(source);
        let mut tokens = words(source)
            .into_iter()
            .filter(|word| !self.is_quote_syntax(word.span.start))
            .filter_map(|word| {
                // Syntactic keywords are highlighted by the TextMate grammar.
                // Sending them as semantic tokens would let a theme override
                // declaration-specific grammar scopes such as
                // `storage.type.function` and `storage.type.variable`.
                let token_type = if let Some(token_type) = cross_file_type(&word) {
                    token_type
                } else if decorators.contains(&word.span) {
                    self.annotation_use_token_type(&word)
                } else if let Some(declaration_index) = self
                    .declaration_index_at(word.span.start)
                    .filter(|index| {
                        self.declarations
                            .get(*index)
                            .is_some_and(|declaration| declaration.name == word.text)
                    })
                    .or_else(|| self.resolve_word(&word))
                {
                    semantic_token_type(&self.declarations[declaration_index])?
                } else if self.is_std_enum_member_for_word(&word) {
                    SemanticTokenType::EnumMember
                } else {
                    return None;
                };
                Some(SemanticToken {
                    span: word.span,
                    token_type,
                })
            })
            .collect::<Vec<_>>();

        for word in &self.navigation_words(source) {
            if word.quote_scope.is_none() {
                continue;
            }
            let index = self
                .declaration_index_at(word.span.start)
                .filter(|index| {
                    self.declarations
                        .get(*index)
                        .is_some_and(|declaration| declaration.name == word.text)
                })
                .or_else(|| self.resolve_word(word));
            let token_type = if let Some(token_type) = cross_file_type(word) {
                token_type
            } else if let Some(index) = index {
                let Some(token_type) = semantic_token_type(&self.declarations[index]) else {
                    continue;
                };
                token_type
            } else if self.is_std_enum_member_for_word(word) {
                SemanticTokenType::EnumMember
            } else {
                continue;
            };
            tokens.push(SemanticToken {
                span: word.span,
                token_type,
            });
        }

        tokens.sort_by_key(|token| (token.span.start, token.span.end));
        tokens.dedup_by(|token, previous| token.span == previous.span);

        let mut non_overlapping = Vec::with_capacity(tokens.len());
        for token in tokens {
            if non_overlapping
                .last()
                .is_none_or(|previous: &SemanticToken| previous.span.end <= token.span.start)
            {
                non_overlapping.push(token);
            }
        }
        non_overlapping
    }

    pub fn references(&self, source: &str, target: usize, include_declaration: bool) -> Vec<Span> {
        let Some(declaration) = self.declarations.get(target) else {
            return Vec::new();
        };
        let mut spans = Vec::new();
        for word in self.navigation_words(source) {
            if word.text != declaration.name {
                continue;
            }
            if !include_declaration && word.span == declaration.span {
                continue;
            }
            if self.resolve_word(&word) == Some(target) {
                spans.push(word.span);
            }
        }
        spans.sort_by_key(|span| span.start);
        spans.dedup();
        spans
    }

    fn annotation_use_token_type(&self, word: &Word) -> SemanticTokenType {
        if let Some(index) = self.resolve_word(word) {
            let declaration = &self.declarations[index];
            if declaration.kind == SymbolKind::Annotation {
                return SemanticTokenType::Annotation;
            }
            if declaration.kind == SymbolKind::Macro {
                return SemanticTokenType::Macro;
            }
            if declaration.import_source.as_deref() == Some("std") {
                if let Some(name) = declaration.imported_name.as_deref() {
                    if is_builtin_macro(name) {
                        return SemanticTokenType::Macro;
                    }
                }
            }
            return SemanticTokenType::Decorator;
        }
        if is_builtin_macro(&word.text) {
            SemanticTokenType::Macro
        } else if is_builtin_meta_annotation(&word.text) {
            SemanticTokenType::Annotation
        } else {
            SemanticTokenType::Decorator
        }
    }

    pub fn completions(&self, source: &str, offset: usize) -> Vec<Completion> {
        self.completions_with(source, offset, push_prelude_class_completions)
    }

    pub(crate) fn completions_with(
        &self,
        source: &str,
        offset: usize,
        complete_prelude: impl FnOnce(&str, &mut Vec<Completion>),
    ) -> Vec<Completion> {
        if let Some(completions) = self.annotation_completions(source, offset) {
            return completions;
        }
        if let Some(completions) = std_context_completions(source, offset) {
            return completions;
        }

        let prefix_start = word_prefix_start(source, offset);
        let prefix = &source[prefix_start..offset];
        let (member, receiver) = completion_receiver(source, prefix_start);

        let mut completions = Vec::new();
        let mut seen = HashSet::new();

        if member {
            if let Some(site) = self
                .member_receivers
                .iter()
                .find(|site| !site.is_path && site.property.start == prefix_start)
            {
                if let Some(ty) = &site.type_name {
                    for container in type_member_containers(ty) {
                        if let Some(contract) = std_contract_for_type_name(&container, offset, self)
                        {
                            push_std_contract_member_completions(
                                contract,
                                false,
                                prefix,
                                &mut seen,
                                &mut completions,
                            );
                        }
                        self.push_std_prelude_type_member_completions(
                            &container,
                            false,
                            prefix,
                            offset,
                            &mut seen,
                            &mut completions,
                        );
                        if let Some(reference) = TypeReference::parse(&container) {
                            self.push_member_completions(
                                prefix,
                                offset,
                                Some(&reference.name),
                                self.preferred_scope_filter(offset),
                                &mut seen,
                                &mut completions,
                            );
                            self.push_std_type_member_completions(
                                &reference.name,
                                prefix,
                                offset,
                                &mut seen,
                                &mut completions,
                            );
                        }
                    }
                }
                completions.sort_by(|left, right| left.label.cmp(&right.label));
                return completions;
            }
            if let Some(receiver) = receiver.as_deref() {
                self.push_ast_contract_member_completions(
                    receiver,
                    prefix,
                    offset,
                    &mut seen,
                    &mut completions,
                );
            }
            match receiver.as_deref() {
                Some("this" | "super") => {
                    let container = self.enclosing_container(offset);
                    let (name, filter) = container
                        .map(|(name, filter)| (Some(name), filter))
                        .unwrap_or((None, self.preferred_scope_filter(offset)));
                    self.push_member_completions(
                        prefix,
                        offset,
                        name.as_deref(),
                        filter,
                        &mut seen,
                        &mut completions,
                    );
                }
                Some(receiver) => {
                    if let Some((module, enum_name)) = self.std_enum_at_receiver(receiver, offset) {
                        push_std_enum_member_completions(
                            &module,
                            &enum_name,
                            prefix,
                            &mut seen,
                            &mut completions,
                        );
                        if crate::stdlib_files::file(&module).is_some_and(|file| {
                            file.has_declaration_of_kind(
                                &enum_name,
                                crate::stdlib_files::DeclarationKind::Namespace,
                            )
                        }) {
                            let type_position =
                                is_type_position(source, receiver_start(source, prefix_start));
                            self.push_std_namespace_member_completions(
                                &module,
                                &enum_name,
                                type_position,
                                prefix,
                                &mut seen,
                                &mut completions,
                            );
                        }
                    } else if self.is_prelude_class_receiver(receiver, offset) {
                        self.push_std_prelude_type_member_completions(
                            receiver,
                            true,
                            prefix,
                            offset,
                            &mut seen,
                            &mut completions,
                        );
                        self.push_std_prelude_namespace_member_completions(
                            receiver,
                            prefix,
                            &mut seen,
                            &mut completions,
                        );
                    } else if let Some(contract) =
                        self.std_static_contract_at_receiver(receiver, offset)
                    {
                        push_std_contract_member_completions(
                            contract,
                            true,
                            prefix,
                            &mut seen,
                            &mut completions,
                        );
                        if contract.specifier == "std"
                            && tsp_stdlib::PRELUDE_VALUES.contains(&contract.name)
                        {
                            self.push_std_prelude_namespace_member_completions(
                                contract.name,
                                prefix,
                                &mut seen,
                                &mut completions,
                            );
                        }
                    } else if let Some((module, namespace)) =
                        self.std_namespace_for_receiver(receiver, offset)
                    {
                        let type_position =
                            is_type_position(source, receiver_start(source, prefix_start));
                        self.push_std_namespace_member_completions(
                            &module,
                            &namespace,
                            type_position,
                            prefix,
                            &mut seen,
                            &mut completions,
                        );
                    } else if let Some(resolved) = self.resolve_path(receiver, offset) {
                        match resolved {
                            ResolvedPath::Namespace(namespace) => self.push_namespace_completions(
                                &namespace,
                                prefix,
                                offset,
                                &mut seen,
                                &mut completions,
                            ),
                            ResolvedPath::Declaration(index) => {
                                let declaration = &self.declarations[index];
                                if let Some(module) = std_namespace_import(declaration) {
                                    push_std_export_completions(
                                        module,
                                        prefix,
                                        false,
                                        &mut seen,
                                        &mut completions,
                                    );
                                } else {
                                    let container = declaration
                                        .type_name
                                        .clone()
                                        .unwrap_or_else(|| declaration.name.clone());
                                    self.push_std_prelude_type_member_completions(
                                        &container,
                                        false,
                                        prefix,
                                        offset,
                                        &mut seen,
                                        &mut completions,
                                    );
                                    if let Some(contract) = self
                                        .std_instance_contract_for_declaration(declaration, offset)
                                    {
                                        push_std_contract_member_completions(
                                            contract,
                                            false,
                                            prefix,
                                            &mut seen,
                                            &mut completions,
                                        );
                                    }
                                    self.push_member_completions(
                                        prefix,
                                        offset,
                                        Some(container.as_str()),
                                        self.declaration_scope_filter(index),
                                        &mut seen,
                                        &mut completions,
                                    );
                                    self.push_std_type_member_completions(
                                        &container,
                                        prefix,
                                        offset,
                                        &mut seen,
                                        &mut completions,
                                    );
                                }
                            }
                        }
                    } else if !self.receiver_starts_with_namespace(receiver, offset) {
                        let receiver = receiver.rsplit('.').next().unwrap_or(receiver);
                        let receiver_index = self.resolve_lexical(receiver, offset);
                        let declaration = receiver_index.map(|index| &self.declarations[index]);
                        if let Some(contract) = declaration.and_then(|declaration| {
                            self.std_instance_contract_for_declaration(declaration, offset)
                        }) {
                            push_std_contract_member_completions(
                                contract,
                                false,
                                prefix,
                                &mut seen,
                                &mut completions,
                            );
                        }
                        let container = declaration
                            .map(|declaration| {
                                declaration
                                    .type_name
                                    .clone()
                                    .unwrap_or_else(|| declaration.name.clone())
                            })
                            .or_else(|| Some(receiver.to_owned()));
                        if let Some(container) = container.as_deref() {
                            self.push_std_prelude_type_member_completions(
                                container,
                                false,
                                prefix,
                                offset,
                                &mut seen,
                                &mut completions,
                            );
                        }
                        self.push_member_completions(
                            prefix,
                            offset,
                            container.as_deref(),
                            receiver_index.map_or_else(
                                || self.preferred_scope_filter(offset),
                                |index| self.declaration_scope_filter(index),
                            ),
                            &mut seen,
                            &mut completions,
                        );
                        if let Some(container) = container.as_deref() {
                            self.push_std_type_member_completions(
                                container,
                                prefix,
                                offset,
                                &mut seen,
                                &mut completions,
                            );
                        }
                    }
                }
                None => self.push_member_completions(
                    prefix,
                    offset,
                    None,
                    self.preferred_scope_filter(offset),
                    &mut seen,
                    &mut completions,
                ),
            }
        } else {
            let quote_scope = self.quote_scope_at(offset);
            let mut declarations = self
                .declarations
                .iter()
                .filter(|declaration| {
                    declaration.lexical
                        && declaration.scope.contains(offset)
                        && declaration.name.starts_with(prefix)
                        && self.quote_scope_visible(declaration.quote_scope, quote_scope)
                })
                .collect::<Vec<_>>();
            declarations.sort_by_key(|declaration| declaration.lexical_order(offset));
            for declaration in declarations {
                if seen.insert(declaration.name.clone()) {
                    completions.push(Completion {
                        label: declaration.name.clone(),
                        kind: declaration.kind.completion_kind(),
                        detail: declaration.detail.clone(),
                    });
                }
            }
            complete_prelude(prefix, &mut completions);
        }

        completions.sort_by(|left, right| left.label.cmp(&right.label));
        completions
    }

    pub fn annotation_completions(&self, source: &str, offset: usize) -> Option<Vec<Completion>> {
        let prefix = annotation_completion_prefix(source, offset)?;
        let mut seen = HashSet::new();
        let mut completions = Vec::new();
        for declaration in &self.declarations {
            if !declaration.lexical
                || !declaration.scope.contains(offset)
                || !declaration.name.starts_with(&prefix)
            {
                continue;
            }
            let (kind, detail) =
                if matches!(declaration.kind, SymbolKind::Annotation | SymbolKind::Macro)
                    && declaration.import_source.is_none()
                {
                    (
                        declaration.kind.completion_kind(),
                        declaration.detail.clone(),
                    )
                } else if declaration.import_source.as_deref() == Some("std")
                    && declaration
                        .imported_name
                        .as_deref()
                        .is_some_and(is_builtin_meta_annotation)
                {
                    (
                        SymbolKind::Annotation.completion_kind(),
                        "imported meta annotation from `std`".to_owned(),
                    )
                } else if declaration.import_source.as_deref() == Some("std")
                    && declaration
                        .imported_name
                        .as_deref()
                        .is_some_and(is_builtin_macro)
                {
                    (
                        SymbolKind::Macro.completion_kind(),
                        "imported compiler macro from `std`".to_owned(),
                    )
                } else {
                    continue;
                };
            if seen.insert(declaration.name.clone()) {
                completions.push(Completion {
                    label: declaration.name.clone(),
                    kind,
                    detail,
                });
            }
        }
        completions.sort_by(|left, right| left.label.cmp(&right.label));
        Some(completions)
    }

    pub fn std_word_info(&self, word: &Word) -> Option<StdWordInfo> {
        if word.member {
            if let Some(receiver) = word.receiver.as_deref() {
                if let Some((module, enum_name)) =
                    self.std_enum_at_receiver(receiver, word.span.start)
                {
                    if let Some(enum_member) =
                        tsp_stdlib::enum_member(&module, &enum_name, &word.text)
                    {
                        return Some(StdWordInfo {
                            module,
                            export: None,
                            enum_name: Some(enum_name),
                            enum_member: Some(enum_member),
                            qualified_enum_member: None,
                            contract: None,
                            member: None,
                            prelude_member: None,
                            ast_member: None,
                            namespace_member: None,
                        });
                    }
                    if let Some(span) = crate::stdlib_files::file(&module)
                        .and_then(|file| file.enum_member_span(&enum_name, &word.text))
                    {
                        return Some(StdWordInfo {
                            module,
                            export: None,
                            enum_name: Some(enum_name.clone()),
                            enum_member: None,
                            qualified_enum_member: Some(QualifiedEnumMemberInfo {
                                enum_name,
                                member_name: word.text.clone(),
                                span,
                            }),
                            contract: None,
                            member: None,
                            prelude_member: None,
                            ast_member: None,
                            namespace_member: None,
                        });
                    }
                }
                if let Some(ast_member) =
                    self.ast_member_at_receiver(receiver, &word.text, word.span.start)
                {
                    return Some(StdWordInfo {
                        module: "std/ast".to_owned(),
                        export: None,
                        enum_name: None,
                        enum_member: None,
                        qualified_enum_member: None,
                        contract: None,
                        member: None,
                        prelude_member: None,
                        ast_member: Some(ast_member),
                        namespace_member: None,
                    });
                }
                if let Some(namespace_member) =
                    self.std_namespace_member_at_receiver(receiver, &word.text, word.span.start)
                {
                    return Some(StdWordInfo {
                        module: namespace_member.module.clone(),
                        export: None,
                        enum_name: None,
                        enum_member: None,
                        qualified_enum_member: None,
                        contract: None,
                        member: None,
                        prelude_member: None,
                        ast_member: None,
                        namespace_member: Some(namespace_member),
                    });
                }
                if let Some(prelude_member) =
                    self.std_prelude_member_at_receiver(receiver, &word.text, word.span.start)
                {
                    return Some(StdWordInfo {
                        module: prelude_member.module.clone(),
                        export: None,
                        enum_name: None,
                        enum_member: None,
                        qualified_enum_member: None,
                        contract: None,
                        member: None,
                        prelude_member: Some(prelude_member),
                        ast_member: None,
                        namespace_member: None,
                    });
                }
                if let Some((contract, member, _)) =
                    self.std_contract_member_at_receiver(receiver, &word.text, word.span.start)
                {
                    return Some(StdWordInfo {
                        module: contract.specifier.to_owned(),
                        export: None,
                        enum_name: None,
                        enum_member: None,
                        qualified_enum_member: None,
                        contract: Some(contract),
                        member: Some(member),
                        prelude_member: None,
                        ast_member: None,
                        namespace_member: None,
                    });
                }
                if let Some(ResolvedPath::Declaration(index)) =
                    self.resolve_path(receiver, word.span.start)
                {
                    let declaration = &self.declarations[index];
                    if let Some(module) = std_namespace_import(declaration) {
                        return Some(StdWordInfo {
                            module: module.to_owned(),
                            export: tsp_stdlib::export(module, &word.text),
                            enum_name: None,
                            enum_member: None,
                            qualified_enum_member: None,
                            contract: None,
                            member: None,
                            prelude_member: None,
                            ast_member: None,
                            namespace_member: None,
                        });
                    }
                }
            }
        }

        if !word.member
            && tsp_stdlib::PRELUDE_VALUES.contains(&word.text.as_str())
            && self.resolve_word(word).is_none()
        {
            return Some(StdWordInfo {
                module: "std".to_owned(),
                export: tsp_stdlib::export("std", &word.text),
                enum_name: None,
                enum_member: None,
                qualified_enum_member: None,
                contract: None,
                member: None,
                prelude_member: None,
                ast_member: None,
                namespace_member: None,
            });
        }

        let index = self.resolve_word(word)?;
        let declaration = &self.declarations[index];
        let module = declaration.import_source.as_deref()?;
        if !tsp_stdlib::is_std_specifier(module) {
            return None;
        }
        let export = match declaration.import_kind {
            Some(ImportKind::Named) => declaration
                .imported_name
                .as_deref()
                .and_then(|name| tsp_stdlib::export(module, name)),
            Some(ImportKind::Namespace | ImportKind::Default) | None => None,
        };
        Some(StdWordInfo {
            module: module.to_owned(),
            export,
            enum_name: None,
            enum_member: None,
            qualified_enum_member: None,
            contract: None,
            member: None,
            prelude_member: None,
            ast_member: None,
            namespace_member: None,
        })
    }

    fn is_std_enum_member_for_word(&self, word: &Word) -> bool {
        let Some(receiver) = word.receiver.as_deref() else {
            return false;
        };
        let Some((module, enum_name)) = self.std_enum_at_receiver(receiver, word.span.start) else {
            return false;
        };
        tsp_stdlib::enum_member(&module, &enum_name, &word.text).is_some()
            || crate::stdlib_files::file(&module)
                .is_some_and(|file| file.enum_member_span(&enum_name, &word.text).is_some())
    }

    fn std_enum_at_receiver(&self, receiver: &str, offset: usize) -> Option<(String, String)> {
        let segments = receiver.split('.').collect::<Vec<_>>();
        let (module, enum_name) = if segments.len() == 1 {
            let index = self.resolve_lexical(receiver, offset)?;
            let declaration = self.declarations.get(index)?;
            if declaration.import_kind == Some(ImportKind::Namespace) {
                return None;
            }
            let module = declaration
                .import_source
                .as_deref()
                .filter(|source| tsp_stdlib::is_std_specifier(source))?;
            let enum_name = declaration.imported_name.as_deref()?;
            (module.to_owned(), enum_name.to_owned())
        } else {
            let namespace = segments.first()?;
            let index = self.resolve_lexical(namespace, offset)?;
            let declaration = self.declarations.get(index)?;
            let suffix = segments[1..].join(".");
            if declaration.import_kind == Some(ImportKind::Namespace) {
                let module = std_namespace_import(declaration)?;
                (module.to_owned(), suffix)
            } else {
                let module = declaration
                    .import_source
                    .as_deref()
                    .filter(|source| tsp_stdlib::is_std_specifier(source))?;
                let imported_name = declaration.imported_name.as_deref()?;
                (module.to_owned(), format!("{imported_name}.{suffix}"))
            }
        };
        if tsp_stdlib::enum_members(&module, &enum_name).is_some_and(|members| !members.is_empty())
        {
            return Some((module, enum_name));
        }
        let file = crate::stdlib_files::file(&module)?;
        (!file.enum_members(&enum_name).is_empty()).then_some((module, enum_name))
    }

    fn std_value_at_receiver(&self, receiver: &str, offset: usize) -> Option<(String, String)> {
        let segments = receiver.split('.').collect::<Vec<_>>();
        let (module, export_name) = if segments.len() == 1 {
            if let Some(index) = self.resolve_lexical(receiver, offset) {
                let declaration = self.declarations.get(index)?;
                if declaration.import_kind == Some(ImportKind::Namespace) {
                    return None;
                }
                let module = declaration
                    .import_source
                    .as_deref()
                    .filter(|source| tsp_stdlib::is_std_specifier(source))?;
                (module, declaration.imported_name.as_deref()?)
            } else if tsp_stdlib::PRELUDE_VALUES.contains(&receiver) {
                ("std", receiver)
            } else {
                return None;
            }
        } else {
            let namespace = segments.first()?;
            let export_name = segments.last()?;
            let index = self.resolve_lexical(namespace, offset)?;
            let declaration = self.declarations.get(index)?;
            let module = std_namespace_import(declaration)?;
            (module, *export_name)
        };
        let export = tsp_stdlib::export(module, export_name)?;
        export
            .has_value()
            .then(|| (module.to_owned(), export_name.to_owned()))
    }

    fn is_prelude_class_receiver(&self, receiver: &str, offset: usize) -> bool {
        let name = receiver;
        if name.contains('.') || !tsp_stdlib::PRELUDE_VALUES.contains(&name) {
            return false;
        }
        match self.resolve_lexical(name, offset) {
            None => true,
            Some(index) => self.declarations.get(index).is_some_and(|declaration| {
                declaration.import_source.as_deref() == Some("std")
                    && declaration.imported_name.as_deref() == Some(name)
            }),
        }
    }

    fn std_type_owner(
        &self,
        type_name: &str,
        offset: usize,
    ) -> Option<(&'static crate::stdlib_files::StdFile, String)> {
        std_type_owner_from_declarations(&self.declarations, type_name, offset)
    }

    fn std_member_for_type_name(
        &self,
        type_name: &str,
        member_name: &str,
        is_static: bool,
        offset: usize,
    ) -> Option<PreludeMemberInfo> {
        let (file, owner) = self.std_type_owner(type_name, offset)?;
        std_member_in_hierarchy(file.specifier, &owner, member_name, is_static)
    }

    fn std_prelude_member_at_receiver(
        &self,
        receiver: &str,
        member_name: &str,
        offset: usize,
    ) -> Option<PreludeMemberInfo> {
        if self.is_prelude_class_receiver(receiver, offset) {
            return self.std_member_for_type_name(receiver, member_name, true, offset);
        }
        if let Some((module, export_name)) = self.std_value_at_receiver(receiver, offset) {
            if let Some(file) = crate::stdlib_files::file(&module) {
                if file.has_declared_type(&export_name) {
                    if let Some(member) =
                        std_member_in_hierarchy(&module, &export_name, member_name, true)
                    {
                        return Some(member);
                    }
                }
            }
        }
        let ResolvedPath::Declaration(index) = self.resolve_path(receiver, offset)? else {
            return None;
        };
        let declaration = self.declarations.get(index)?;
        let type_name = declaration.type_name.as_deref()?;
        let expanded = self.expand_type_alias_name(type_name, offset);
        self.std_member_for_type_name(&expanded, member_name, false, offset)
    }

    fn std_static_contract_at_receiver(
        &self,
        receiver: &str,
        offset: usize,
    ) -> Option<tsp_stdlib::StdTypeContract> {
        let (module, export_name) = self.std_value_at_receiver(receiver, offset)?;
        tsp_stdlib::type_contract_for_export(&module, &export_name).filter(|contract| {
            !crate::stdlib_files::is_prelude_class(contract.specifier, contract.name)
        })
    }

    fn std_instance_contract_for_declaration(
        &self,
        declaration: &Declaration,
        offset: usize,
    ) -> Option<tsp_stdlib::StdTypeContract> {
        let type_name = declaration.type_name.as_deref()?;
        let type_name = self.expand_type_alias_name(type_name, offset);
        std_contract_for_type_name(&type_name, offset, self).filter(|contract| {
            !crate::stdlib_files::is_prelude_class(contract.specifier, contract.name)
        })
    }

    fn std_contract_member_at_receiver(
        &self,
        receiver: &str,
        member_name: &str,
        offset: usize,
    ) -> Option<(tsp_stdlib::StdTypeContract, tsp_stdlib::StdMember, bool)> {
        if let Some(contract) = self.std_static_contract_at_receiver(receiver, offset) {
            if let Some((owner, member)) = tsp_stdlib::contract_member(contract, member_name, true)
            {
                return Some((owner, member, true));
            }
        }
        let ResolvedPath::Declaration(index) = self.resolve_path(receiver, offset)? else {
            return None;
        };
        let declaration = self.declarations.get(index)?;
        let contract = self.std_instance_contract_for_declaration(declaration, offset)?;
        tsp_stdlib::contract_member(contract, member_name, false)
            .map(|(owner, member)| (owner, member, false))
    }

    fn receiver_contract_type(&self, receiver: &str, offset: usize) -> Option<String> {
        let index = match self.resolve_path(receiver, offset)? {
            ResolvedPath::Declaration(index) => index,
            ResolvedPath::Namespace(_) => return None,
        };
        let declaration = self.declarations.get(index)?;
        let type_name = declaration.type_name.as_deref()?;
        let expanded = self.expand_type_alias_name(type_name, offset);
        TypeReference::parse(&expanded).map(|reference| reference.name)
    }

    fn ast_member_at_receiver(
        &self,
        receiver: &str,
        member_name: &str,
        offset: usize,
    ) -> Option<AstMemberInfo> {
        let contract_name = self.receiver_contract_type(receiver, offset)?;
        ast_contract_member(&contract_name, member_name)
    }

    fn std_namespace_member_at_receiver(
        &self,
        receiver: &str,
        member_name: &str,
        offset: usize,
    ) -> Option<StdNamespaceMemberInfo> {
        let (module, export_name) = self.std_value_at_receiver(receiver, offset)?;
        let member =
            crate::stdlib_files::file(&module)?.namespace_member(&export_name, member_name)?;
        Some(StdNamespaceMemberInfo {
            module,
            namespace: export_name,
            name: member.name.clone(),
            kind: member.kind,
            span: member.span,
            full_span: member.full_span,
            return_type: member.return_type.clone(),
        })
    }

    fn push_ast_contract_member_completions(
        &self,
        receiver: &str,
        prefix: &str,
        offset: usize,
        seen: &mut HashSet<String>,
        completions: &mut Vec<Completion>,
    ) {
        let Some(contract_name) = self.receiver_contract_type(receiver, offset) else {
            return;
        };
        let Some(members) = ast_contract_members(&contract_name) else {
            return;
        };
        for (name, signature, _) in members {
            if name.starts_with(prefix) && seen.insert((*name).to_owned()) {
                completions.push(Completion {
                    label: (*name).to_owned(),
                    kind: SymbolKind::Method.completion_kind(),
                    detail: format!("method {contract_name}.{signature}"),
                });
            }
        }
    }

    /// Standard-library namespace that `receiver` names in a value position.
    fn std_namespace_for_receiver(
        &self,
        receiver: &str,
        offset: usize,
    ) -> Option<(String, String)> {
        let (module, export_name) = self.std_value_at_receiver(receiver, offset)?;
        let file = crate::stdlib_files::file(&module)?;
        file.has_declaration_of_kind(
            &export_name,
            crate::stdlib_files::DeclarationKind::Namespace,
        )
        .then_some((module, export_name))
    }

    fn push_std_namespace_member_completions(
        &self,
        module: &str,
        namespace: &str,
        type_position: bool,
        prefix: &str,
        seen: &mut HashSet<String>,
        completions: &mut Vec<Completion>,
    ) {
        let Some(file) = crate::stdlib_files::file(module) else {
            return;
        };
        for member in file.namespace_members(namespace) {
            let member_kind = match member.kind {
                crate::stdlib_files::DeclarationKind::Interface
                | crate::stdlib_files::DeclarationKind::Class
                | crate::stdlib_files::DeclarationKind::Enum
                | crate::stdlib_files::DeclarationKind::TypeAlias => Some(true),
                crate::stdlib_files::DeclarationKind::Function
                | crate::stdlib_files::DeclarationKind::Const
                | crate::stdlib_files::DeclarationKind::Let
                | crate::stdlib_files::DeclarationKind::Macro
                | crate::stdlib_files::DeclarationKind::Annotation => Some(false),
                _ => None,
            };
            let Some(member_is_type) = member_kind else {
                continue;
            };
            if member_is_type != type_position
                || !member.name.starts_with(prefix)
                || !seen.insert(member.name.clone())
            {
                continue;
            }
            completions.push(Completion {
                label: member.name.clone(),
                kind: std_namespace_member_completion_kind(member.kind),
                detail: format!(
                    "{} {}.{}",
                    std_namespace_member_kind_label(member.kind),
                    namespace,
                    member.name
                ),
            });
        }
        if !type_position && file.has_declared_type(namespace) {
            for member in file.type_members(namespace) {
                if !member.is_static
                    || !member.name.starts_with(prefix)
                    || !seen.insert(member.name.clone())
                {
                    continue;
                }
                let (kind, detail) =
                    if member.kind == crate::stdlib_files::StdTypeMemberKind::Method {
                        (
                            2,
                            format!(
                                "static method {}.{}",
                                namespace,
                                member.signature.trim_start_matches("static ").trim()
                            ),
                        )
                    } else {
                        (
                            5,
                            format!(
                                "property {}.{}",
                                namespace,
                                member.signature.trim_start_matches("static ").trim()
                            ),
                        )
                    };
                completions.push(Completion {
                    label: member.name.clone(),
                    kind,
                    detail,
                });
            }
        }
    }

    /// Instance members of a standard-library interface or class, including the
    /// members inherited through `extends` chains.
    fn push_std_type_member_completions(
        &self,
        type_name: &str,
        prefix: &str,
        offset: usize,
        seen: &mut HashSet<String>,
        completions: &mut Vec<Completion>,
    ) {
        let Some((file, owner)) = self.std_type_owner(type_name, offset) else {
            return;
        };
        for (owner_file, owner) in std_type_owner_chain(file.specifier, &owner) {
            for member in owner_file.type_members(&owner) {
                if member.is_static
                    || !member.name.starts_with(prefix)
                    || !seen.insert(member.name.clone())
                {
                    continue;
                }
                let label = if member.kind == crate::stdlib_files::StdTypeMemberKind::Method {
                    "method"
                } else {
                    "property"
                };
                completions.push(Completion {
                    label: member.name.clone(),
                    kind: if member.kind == crate::stdlib_files::StdTypeMemberKind::Method {
                        2
                    } else {
                        5
                    },
                    detail: format!("{label} {}.{}", owner, member.name),
                });
            }
        }
    }

    fn push_std_prelude_type_member_completions(
        &self,
        type_name: &str,
        is_static: bool,
        prefix: &str,
        offset: usize,
        seen: &mut HashSet<String>,
        completions: &mut Vec<Completion>,
    ) {
        let Some((file, owner)) = self.std_type_owner(type_name, offset) else {
            return;
        };
        let chain = std_type_owner_chain(file.specifier, &owner);
        for (owner_file, owner) in &chain {
            for member in owner_file
                .type_members(owner)
                .iter()
                .filter(|member| member.is_static == is_static)
            {
                if !member.name.starts_with(prefix) || !seen.insert(member.name.clone()) {
                    continue;
                }
                let kind = if member.kind == crate::stdlib_files::StdTypeMemberKind::Method {
                    2
                } else {
                    5
                };
                let detail = if member.kind == crate::stdlib_files::StdTypeMemberKind::Method {
                    format!(
                        "{}method {}.{}",
                        if member.is_static { "static " } else { "" },
                        owner,
                        member.signature.trim_start_matches("static ").trim()
                    )
                } else {
                    format!(
                        "{}property {}.{}",
                        if member.readonly { "readonly " } else { "" },
                        owner,
                        member.signature.trim_start_matches("static ").trim()
                    )
                };
                completions.push(Completion {
                    label: member.name.clone(),
                    kind,
                    detail,
                });
            }
        }
        if is_static {
            for member in file.namespace_members(&owner) {
                if !member.name.starts_with(prefix)
                    || !matches!(
                        member.kind,
                        crate::stdlib_files::DeclarationKind::Class
                            | crate::stdlib_files::DeclarationKind::Interface
                            | crate::stdlib_files::DeclarationKind::TypeAlias
                            | crate::stdlib_files::DeclarationKind::Enum
                    )
                    || !seen.insert(member.name.clone())
                {
                    continue;
                }
                completions.push(Completion {
                    label: member.name.clone(),
                    kind: std_namespace_member_completion_kind(member.kind),
                    detail: format!(
                        "{} {}.{}",
                        std_namespace_member_kind_label(member.kind),
                        owner,
                        member.name
                    ),
                });
            }
        }
    }

    fn push_std_prelude_namespace_member_completions(
        &self,
        namespace: &str,
        prefix: &str,
        seen: &mut HashSet<String>,
        completions: &mut Vec<Completion>,
    ) {
        let Some(file) = crate::stdlib_files::file("std") else {
            return;
        };
        for member in file.namespace_members(namespace) {
            if !member.name.starts_with(prefix) || !seen.insert(member.name.clone()) {
                continue;
            }
            completions.push(Completion {
                label: member.name.clone(),
                kind: std_namespace_member_completion_kind(member.kind),
                detail: format!(
                    "{} {}.{}",
                    std_namespace_member_kind_label(member.kind),
                    namespace,
                    member.name
                ),
            });
        }
    }

    fn push_member_completions(
        &self,
        prefix: &str,
        offset: usize,
        container: Option<&str>,
        scope_filter: QuoteScopeFilter,
        seen: &mut HashSet<String>,
        completions: &mut Vec<Completion>,
    ) {
        let mut filters = vec![scope_filter];
        if matches!(scope_filter, QuoteScopeFilter::Quote(_)) {
            filters.push(QuoteScopeFilter::Module);
        }
        for filter in filters {
            let before = completions.len();
            for declaration in &self.declarations {
                if !declaration.member
                    || !declaration.name.starts_with(prefix)
                    || !member_matches(declaration, offset, container)
                    || !match filter {
                        QuoteScopeFilter::Module => declaration.quote_scope.is_none(),
                        QuoteScopeFilter::Quote(scope) => declaration.quote_scope == Some(scope),
                    }
                {
                    continue;
                }
                if seen.insert(declaration.name.clone()) {
                    completions.push(Completion {
                        label: declaration.name.clone(),
                        kind: declaration.kind.completion_kind(),
                        detail: declaration.detail.clone(),
                    });
                }
            }
            if completions.len() > before {
                break;
            }
        }
    }

    fn push_namespace_completions(
        &self,
        namespace: &str,
        prefix: &str,
        offset: usize,
        seen: &mut HashSet<String>,
        completions: &mut Vec<Completion>,
    ) {
        let inside_namespace = self.offset_inside_namespace(namespace, offset);
        for member in &self.namespace_members {
            if member.namespace != namespace
                || !member.name.starts_with(prefix)
                || (!member.exported && !inside_namespace)
            {
                continue;
            }
            let Some(declaration) = self.declarations.get(member.declaration_index) else {
                continue;
            };
            if seen.insert(member.name.clone()) {
                completions.push(Completion {
                    label: member.name.clone(),
                    kind: declaration.kind.completion_kind(),
                    detail: declaration.detail.clone(),
                });
            }
        }
    }

    pub fn signature_help(&self, source: &str, offset: usize) -> Option<SignatureHelp> {
        let tokens = lexer::tokenize(source).ok()?;
        let call = call_context(&tokens, offset)?;
        if call.member {
            if let Some(receiver) = call.receiver.as_deref() {
                let mut signatures = Vec::new();
                if let Some((module, enum_name)) = self.std_enum_at_receiver(receiver, offset) {
                    signatures.extend(std_enum_signature(&module, &enum_name, &call.name));
                }
                if signatures.is_empty() {
                    if let Some(member) =
                        self.std_prelude_member_at_receiver(receiver, &call.name, offset)
                    {
                        if member.kind == crate::stdlib_files::StdTypeMemberKind::Method {
                            signatures = std_type_member_signatures(
                                &member.module,
                                &member.owner,
                                &member.name,
                                member.is_static,
                            );
                            if signatures.is_empty() {
                                signatures.extend(prelude_member_signature(&member));
                            }
                        }
                    }
                }
                if signatures.is_empty() {
                    if let Some(member) =
                        self.std_namespace_member_at_receiver(receiver, &call.name, offset)
                    {
                        if let Some(signature) = std_namespace_member_signature(&member) {
                            signatures.push(signature);
                        }
                    }
                }
                if signatures.is_empty() {
                    if let Some((contract, member, is_static)) =
                        self.std_contract_member_at_receiver(receiver, &call.name, offset)
                    {
                        signatures = std_type_member_signatures(
                            contract.specifier,
                            contract.name,
                            member.name,
                            is_static,
                        );
                        if signatures.is_empty() {
                            signatures.push(std_contract_signature(contract, member));
                        }
                    }
                }
                if !signatures.is_empty() {
                    return signature_help_for_signatures(&call, signatures);
                }
                if let Some(member) = self.ast_member_at_receiver(receiver, &call.name, offset) {
                    return Some(SignatureHelp {
                        signatures: vec![signature_from_label(
                            &member.name,
                            Some(&member.contract_name),
                            &member.signature,
                            &member.return_type,
                            true,
                            false,
                        )],
                        active_signature: 0,
                        active_parameter: call.active_parameter,
                    });
                }
            }
        } else if let Some((label, return_type)) = ast_function(&call.name) {
            return Some(SignatureHelp {
                signatures: vec![signature_from_label(
                    &call.name,
                    None,
                    label,
                    return_type,
                    false,
                    false,
                )],
                active_signature: 0,
                active_parameter: call.active_parameter,
            });
        }
        if call.member {
            let receiver_type = call
                .receiver
                .as_deref()
                .and_then(|receiver| self.signature_receiver_container(receiver, offset))
                .or_else(|| {
                    self.member_receivers
                        .iter()
                        .find(|site| site.property == call.name_span && !site.is_path)
                        .and_then(|site| site.type_name.clone())
                });
            let is_static = call
                .receiver
                .as_deref()
                .is_some_and(|receiver| self.receiver_is_static(receiver, offset));
            if let Some(container) = receiver_type {
                let signatures = self.member_signatures_for_container(
                    &container,
                    &call.name,
                    is_static,
                    offset,
                    &mut HashSet::new(),
                );
                if !signatures.is_empty() {
                    return Some(SignatureHelp {
                        signatures,
                        active_signature: 0,
                        active_parameter: call.active_parameter,
                    });
                }
            }
        }
        let declaration_index = if call.member {
            let container = call
                .receiver
                .as_deref()
                .and_then(|receiver| self.signature_receiver_container(receiver, offset));
            self.resolve_name(&call.name, offset, true, container.as_deref())?
        } else {
            self.resolve_name(&call.name, offset, false, None)?
        };

        let declaration = self.declarations.get(declaration_index)?;
        if declaration.span == call.name_span
            && matches!(
                declaration.kind,
                SymbolKind::Function
                    | SymbolKind::Method
                    | SymbolKind::Constructor
                    | SymbolKind::Class
            )
        {
            return None;
        }
        let mut signatures = if matches!(declaration.kind, SymbolKind::Annotation) {
            self.signatures
                .iter()
                .filter(|signature| signature.declaration_index == declaration_index)
                .cloned()
                .collect::<Vec<_>>()
        } else if matches!(declaration.kind, SymbolKind::Class) {
            self.signatures
                .iter()
                .filter(|signature| {
                    signature.declaration_index == declaration_index && signature.is_constructor
                })
                .cloned()
                .collect::<Vec<_>>()
        } else if matches!(declaration.kind, SymbolKind::Interface) {
            let signature_name = if call.is_new { "new" } else { "call" };
            self.signatures
                .iter()
                .filter(|signature| {
                    signature.container.as_deref() == Some(declaration.name.as_str())
                        && signature.name == signature_name
                        && self.signature_in_scope(signature, declaration)
                })
                .cloned()
                .collect::<Vec<_>>()
        } else {
            self.signatures
                .iter()
                .filter(|signature| {
                    signature.name == declaration.name
                        && signature.container == declaration.container
                        && signature.member == declaration.member
                        && self.signature_in_scope(signature, declaration)
                })
                .cloned()
                .collect::<Vec<_>>()
        };

        if signatures.is_empty() {
            signatures = self
                .signatures
                .iter()
                .filter(|signature| {
                    signature.declaration_index == declaration_index
                        || (signature.name == call.name
                            && signature.member == call.member
                            && signature.container == declaration.container
                            && self.signature_in_scope(signature, declaration))
                })
                .cloned()
                .collect();
        }
        if signatures.is_empty() {
            return None;
        }
        signature_help_for_signatures(&call, signatures)
    }

    fn receiver_is_static(&self, receiver: &str, offset: usize) -> bool {
        if matches!(receiver, "this" | "super") {
            return self
                .member_context_at(offset)
                .is_some_and(|context| context.is_static);
        }
        let Some(ResolvedPath::Declaration(index)) = self.resolve_path(receiver, offset) else {
            return false;
        };
        self.declarations.get(index).is_some_and(|declaration| {
            matches!(
                declaration.kind,
                SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum
            )
        })
    }

    fn member_signatures_for_container(
        &self,
        container: &str,
        member_name: &str,
        is_static: bool,
        offset: usize,
        seen: &mut HashSet<String>,
    ) -> Vec<Signature> {
        let owner = container
            .split('<')
            .next()
            .unwrap_or(container)
            .rsplit('.')
            .next()
            .unwrap_or(container);
        if !seen.insert(owner.to_owned()) {
            return Vec::new();
        }

        let signatures = self
            .signatures
            .iter()
            .filter(|signature| {
                signature.member
                    && signature.name == member_name
                    && signature.container.as_deref() == Some(owner)
                    && self
                        .declarations
                        .get(signature.declaration_index)
                        .is_some_and(|declaration| declaration.is_static == is_static)
            })
            .cloned()
            .collect::<Vec<_>>();
        if !signatures.is_empty() {
            return signatures;
        }

        let Some(class_index) = self.class_declaration_named(owner, offset) else {
            return Vec::new();
        };
        let Some(base_type) = self
            .declarations
            .get(class_index)
            .and_then(|declaration| declaration.base_type.as_deref())
        else {
            return Vec::new();
        };
        split_top_level_types(base_type, '&')
            .into_iter()
            .flat_map(|base| {
                self.member_signatures_for_container(&base, member_name, is_static, offset, seen)
            })
            .collect()
    }

    pub fn overload_signatures(&self, declaration_index: usize) -> Vec<Signature> {
        let Some(declaration) = self.declarations.get(declaration_index) else {
            return Vec::new();
        };
        let declaration_indexes = self
            .declarations
            .iter()
            .enumerate()
            .filter(|(_, candidate)| {
                candidate.kind == declaration.kind
                    && candidate.name == declaration.name
                    && candidate.container == declaration.container
                    && candidate.member == declaration.member
                    && candidate.is_static == declaration.is_static
                    && candidate.visibility() == declaration.visibility()
            })
            .map(|(index, _)| index)
            .collect::<HashSet<_>>();
        let mut seen = HashSet::new();
        self.signatures
            .iter()
            .filter(|signature| declaration_indexes.contains(&signature.declaration_index))
            .filter(|signature| seen.insert(signature.label.clone()))
            .cloned()
            .collect()
    }

    fn signature_in_scope(&self, signature: &Signature, declaration: &Declaration) -> bool {
        self.declarations
            .get(signature.declaration_index)
            .is_none_or(|candidate| candidate.quote_scope == declaration.quote_scope)
    }

    fn lexical_candidates(&self, name: &str, offset: usize) -> Vec<usize> {
        let quote_scope = self.quote_scope_at(offset);
        let Some(indices) = self.declarations_by_name.get(name) else {
            return Vec::new();
        };
        let mut candidates = indices
            .iter()
            .copied()
            .filter(|&index| {
                let declaration = &self.declarations[index];
                declaration.lexical
                    && declaration.scope.contains(offset)
                    && self.quote_scope_visible(declaration.quote_scope, quote_scope)
            })
            .collect::<Vec<_>>();

        candidates.sort_by_key(|&index| self.declarations[index].lexical_order(offset));
        candidates
    }

    fn quote_scope_visible(&self, declaration_scope: Option<Span>, current: Option<Span>) -> bool {
        match (declaration_scope, current) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(declaration), Some(current)) => {
                declaration == current
                    || (declaration.start <= current.start && current.end <= declaration.end)
            }
        }
    }

    fn resolve_lexical(&self, name: &str, offset: usize) -> Option<usize> {
        self.lexical_candidates(name, offset).into_iter().next()
    }

    fn resolve_namespace_member(
        &self,
        namespace: &str,
        name: &str,
        offset: usize,
    ) -> Option<usize> {
        let indices = self
            .namespace_members_by_key
            .get(&(namespace.to_owned(), name.to_owned()))?;
        let inside_namespace = self.offset_inside_namespace(namespace, offset);
        indices
            .iter()
            .filter_map(|&member_index| {
                let member = self.namespace_members.get(member_index)?;
                if !(member.exported || inside_namespace) {
                    return None;
                }
                let index = member.declaration_index;
                self.declarations
                    .get(index)
                    .map(|declaration| (declaration.span.start, index))
            })
            .min_by_key(|(start, _)| *start)
            .map(|(_, index)| index)
    }

    fn namespace_path_for_declaration(&self, index: usize) -> Option<String> {
        let declaration = self.declarations.get(index)?;
        if declaration.kind != SymbolKind::Namespace {
            return None;
        }
        Some(match declaration.container.as_deref() {
            Some(parent) => format!("{parent}.{}", declaration.name),
            None => declaration.name.clone(),
        })
    }

    fn offset_inside_namespace(&self, namespace: &str, offset: usize) -> bool {
        self.namespace_declarations.iter().any(|&index| {
            let declaration = &self.declarations[index];
            declaration.full_span.contains(offset)
                && self.namespace_path_for_declaration(index).as_deref() == Some(namespace)
        })
    }

    fn enclosing_namespace_paths(&self, offset: usize) -> Vec<String> {
        let mut paths = self
            .namespace_declarations
            .iter()
            .filter_map(|&index| {
                let declaration = &self.declarations[index];
                declaration.full_span.contains(offset).then(|| {
                    self.namespace_path_for_declaration(index)
                        .map(|path| (declaration.full_span.len(), path))
                })?
            })
            .collect::<Vec<_>>();
        paths.sort_by_key(|right| std::cmp::Reverse(right.0));
        paths.dedup_by(|left, right| left.1 == right.1);
        paths.into_iter().map(|(_, path)| path).collect()
    }

    fn path_candidates(&self, name: &str, offset: usize) -> Vec<usize> {
        let mut candidates = self.lexical_candidates(name, offset);
        for namespace in self.enclosing_namespace_paths(offset) {
            if let Some(index) = self.resolve_namespace_member(&namespace, name, offset) {
                if !candidates.contains(&index) {
                    candidates.push(index);
                }
            }
        }
        candidates
    }

    fn resolve_path(&self, path: &str, offset: usize) -> Option<ResolvedPath> {
        let segments = path
            .split('.')
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>();
        let first = *segments.first()?;
        let mut fallback = None;
        for index in self.path_candidates(first, offset) {
            let Some(declaration) = self.declarations.get(index) else {
                continue;
            };
            if declaration.kind == SymbolKind::Namespace {
                let Some(namespace) = self.namespace_path_for_declaration(index) else {
                    continue;
                };
                if let Some(resolved) =
                    self.resolve_namespace_segments(&namespace, &segments[1..], offset)
                {
                    if matches!(resolved, ResolvedPath::Namespace(_)) {
                        return Some(resolved);
                    }
                    fallback.get_or_insert(resolved);
                }
            } else if segments.len() == 1 {
                fallback.get_or_insert(ResolvedPath::Declaration(index));
            } else if let Some(resolved) =
                self.resolve_declaration_segments(index, &segments[1..], offset)
            {
                fallback.get_or_insert(resolved);
            }
        }
        fallback
    }

    fn resolve_namespace_segments(
        &self,
        namespace: &str,
        segments: &[&str],
        offset: usize,
    ) -> Option<ResolvedPath> {
        let mut namespace = namespace.to_owned();
        for (position, segment) in segments.iter().enumerate() {
            let index = self.resolve_namespace_member(&namespace, segment, offset)?;
            let declaration = self.declarations.get(index)?;
            if declaration.kind == SymbolKind::Namespace {
                namespace = self.namespace_path_for_declaration(index)?;
            } else {
                return self.resolve_declaration_segments(index, &segments[position + 1..], offset);
            }
        }
        Some(ResolvedPath::Namespace(namespace))
    }

    fn resolve_declaration_segments(
        &self,
        start: usize,
        segments: &[&str],
        offset: usize,
    ) -> Option<ResolvedPath> {
        let mut current = start;
        for segment in segments {
            let declaration = self.declarations.get(current)?;
            let container = declaration
                .type_name
                .clone()
                .unwrap_or_else(|| declaration.name.clone());
            current = self.resolve_member(
                segment,
                offset,
                Some(container.as_str()),
                self.declaration_scope_filter(current),
            )?;
        }
        Some(ResolvedPath::Declaration(current))
    }

    fn receiver_starts_with_namespace(&self, receiver: &str, offset: usize) -> bool {
        let Some(first) = receiver.split('.').next() else {
            return false;
        };
        self.path_candidates(first, offset)
            .into_iter()
            .any(|index| self.declarations[index].kind == SymbolKind::Namespace)
    }

    fn resolve_member(
        &self,
        name: &str,
        offset: usize,
        container: Option<&str>,
        scope_filter: QuoteScopeFilter,
    ) -> Option<usize> {
        let indices = self.member_declarations_by_name.get(name)?;
        let matches_scope = |declaration: &Declaration| match scope_filter {
            QuoteScopeFilter::Module => declaration.quote_scope.is_none(),
            QuoteScopeFilter::Quote(scope) => declaration.quote_scope == Some(scope),
        };
        let matches_container = |candidate: &str| {
            container.is_some_and(|expected| {
                candidate == expected
                    || candidate
                        .strip_suffix(expected)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            })
        };
        let mut best: Option<(usize, usize)> = None;
        fn consider(best: &mut Option<(usize, usize)>, len: usize, index: usize) {
            if best.is_none_or(|(best_len, _)| len < best_len) {
                *best = Some((len, index));
            }
        }
        if container.is_some() {
            for &index in indices {
                let declaration = &self.declarations[index];
                if matches_scope(declaration)
                    && declaration
                        .container
                        .as_deref()
                        .is_some_and(matches_container)
                {
                    consider(&mut best, self.declarations[index].scope.len(), index);
                }
            }
            if best.is_none() {
                for &index in indices {
                    let declaration = &self.declarations[index];
                    if matches_scope(declaration)
                        && declaration
                            .container_span
                            .is_some_and(|span| span.contains(offset))
                    {
                        consider(&mut best, self.declarations[index].scope.len(), index);
                    }
                }
            }
        } else {
            for &index in indices {
                let declaration = &self.declarations[index];
                if matches_scope(declaration)
                    && declaration
                        .container_span
                        .is_some_and(|span| span.contains(offset))
                {
                    consider(&mut best, self.declarations[index].scope.len(), index);
                }
            }
        }
        best.map(|(_, index)| index)
    }

    fn enclosing_container(&self, offset: usize) -> Option<(String, QuoteScopeFilter)> {
        self.declarations
            .iter()
            .enumerate()
            .filter(|(_, declaration)| {
                matches!(declaration.kind, SymbolKind::Class | SymbolKind::Interface)
                    && declaration.full_span.contains(offset)
            })
            .min_by_key(|(_, declaration)| declaration.full_span.len())
            .map(|(index, declaration)| {
                (
                    declaration.name.clone(),
                    self.declaration_scope_filter(index),
                )
            })
    }

    fn signature_receiver_container(&self, receiver: &str, offset: usize) -> Option<String> {
        if matches!(receiver, "this" | "super") {
            let context = self.member_context_at(offset)?;
            if receiver == "this" {
                return Some(context.class_name);
            }
            let class_index = self
                .class_declaration_named(&context.class_name, offset)
                .or_else(|| self.enclosing_class_declaration(offset))?;
            let base_type = self.declarations.get(class_index)?.base_type.as_deref()?;
            return Some(self.expand_type_alias_name(base_type, offset));
        }
        let ResolvedPath::Declaration(index) = self.resolve_path(receiver, offset)? else {
            return None;
        };
        let declaration = self.declarations.get(index)?;
        let name = if matches!(
            declaration.kind,
            SymbolKind::Class | SymbolKind::Enum | SymbolKind::Interface
        ) {
            declaration.name.as_str()
        } else {
            declaration.type_name.as_deref()?
        };
        Some(self.expand_type_alias_name(name, offset))
    }

    fn expand_type_alias_name(&self, name: &str, offset: usize) -> String {
        let mut current = name.to_owned();
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(current.clone()) {
                break;
            }
            let Some(ResolvedPath::Declaration(index)) = self.resolve_path(&current, offset) else {
                break;
            };
            let Some(declaration) = self.declarations.get(index) else {
                break;
            };
            if declaration.kind != SymbolKind::TypeAlias {
                break;
            }
            let Some(target) = declaration.alias_target.as_deref() else {
                break;
            };
            current = target.to_owned();
        }
        current
    }

    pub fn member_context_at(&self, offset: usize) -> Option<MemberContext> {
        self.declarations
            .iter()
            .filter(|declaration| {
                declaration.member
                    && declaration.full_span.contains(offset)
                    && matches!(
                        declaration.kind,
                        SymbolKind::Method
                            | SymbolKind::Field
                            | SymbolKind::Property
                            | SymbolKind::Constructor
                    )
            })
            .min_by_key(|declaration| declaration.full_span.len())
            .and_then(|declaration| {
                declaration
                    .container
                    .as_ref()
                    .map(|class_name| MemberContext {
                        class_name: class_name.clone(),
                        is_static: declaration.is_static,
                    })
            })
    }

    pub fn enclosing_class_declaration(&self, offset: usize) -> Option<usize> {
        self.declarations
            .iter()
            .enumerate()
            .filter(|(_, declaration)| {
                declaration.kind == SymbolKind::Class && declaration.full_span.contains(offset)
            })
            .min_by_key(|(_, declaration)| declaration.full_span.len())
            .map(|(index, _)| index)
    }

    pub fn enclosing_this_declaration(&self, offset: usize) -> Option<usize> {
        self.declarations
            .iter()
            .enumerate()
            .filter(|(_, declaration)| {
                matches!(declaration.kind, SymbolKind::Class | SymbolKind::Interface)
                    && declaration.full_span.contains(offset)
            })
            .min_by_key(|(_, declaration)| declaration.full_span.len())
            .map(|(index, _)| index)
    }

    pub fn class_declaration_named(&self, name: &str, offset: usize) -> Option<usize> {
        self.lexical_candidates(name, offset)
            .into_iter()
            .find(|index| {
                self.declarations
                    .get(*index)
                    .is_some_and(|declaration| declaration.kind == SymbolKind::Class)
            })
    }

    pub fn resolve_type_declaration(&self, name: &str, offset: usize) -> Option<usize> {
        if let Some(ResolvedPath::Declaration(index)) = self.resolve_path(name, offset) {
            return Some(index);
        }
        // A namespace and a type may share a name (for example
        // `interface Iterator` and `namespace Iterator`). In a type position,
        // prefer the type declaration instead of the namespace.
        let mut segments = name.split('.').filter(|segment| !segment.is_empty());
        let first = segments.next()?;
        if segments.next().is_some() {
            return None;
        }
        self.path_candidates(first, offset)
            .into_iter()
            .find(|&index| {
                self.declarations.get(index).is_some_and(|declaration| {
                    matches!(
                        declaration.kind,
                        SymbolKind::Class
                            | SymbolKind::Interface
                            | SymbolKind::Enum
                            | SymbolKind::TypeAlias
                    )
                })
            })
    }

    pub fn type_parameter_names(&self, declaration_index: usize) -> Vec<String> {
        let Some(declaration) = self.declarations.get(declaration_index) else {
            return Vec::new();
        };
        let mut parameters = self
            .declarations
            .iter()
            .filter(|candidate| {
                candidate.kind == SymbolKind::TypeParameter
                    && candidate.scope == declaration.full_span
            })
            .collect::<Vec<_>>();
        parameters.sort_by_key(|parameter| parameter.span.start);
        parameters
            .into_iter()
            .map(|parameter| parameter.name.clone())
            .collect()
    }
}

fn push_prelude_class_completions(prefix: &str, completions: &mut Vec<Completion>) {
    let Some(std) = crate::stdlib_files::file("std") else {
        return;
    };
    let seen = completions
        .iter()
        .map(|completion| completion.label.clone())
        .collect::<HashSet<_>>();
    completions.extend(tsp_stdlib::PRELUDE_VALUES.iter().filter_map(|&name| {
        if !name.starts_with(prefix)
            || seen.contains(name)
            || std.declaration_kind(name) != Some(crate::stdlib_files::DeclarationKind::Class)
        {
            return None;
        }
        Some(Completion {
            label: name.to_owned(),
            kind: SymbolKind::Class.completion_kind(),
            detail: format!("class {name}"),
        })
    }));
}

fn build_folding_ranges(source: &str) -> Vec<FoldingRange> {
    let Ok(tokens) = lexer::tokenize(source) else {
        return Vec::new();
    };
    let mut stack = Vec::new();
    let mut ranges = Vec::new();
    for token in tokens {
        match token.kind {
            TokenKind::Punctuation(Punctuation::LeftBrace) => stack.push(token.span.start),
            TokenKind::Punctuation(Punctuation::RightBrace) => {
                let Some(start) = stack.pop() else {
                    continue;
                };
                let span = Span::new(start, token.span.end);
                if source
                    .get(span.start..span.end)
                    .is_some_and(|text| text.contains('\n') || text.contains('\r'))
                {
                    ranges.push(FoldingRange { span });
                }
            }
            _ => {}
        }
    }
    ranges.sort_by_key(|range| (range.span.start, range.span.end));
    ranges
}

fn collect_module_references(statements: &[Statement], references: &mut Vec<ModuleReference>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) => references.push(ModuleReference {
                span: import.source.span,
                source: import.source.value.clone(),
                is_type_only: import.is_type_only,
                is_dynamic: false,
            }),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_module_references(std::slice::from_ref(inner.as_ref()), references);
                }
                ExportKind::Named {
                    is_type_only,
                    source: Some(source),
                    ..
                } => references.push(ModuleReference {
                    span: source.span,
                    source: source.value.clone(),
                    is_type_only: *is_type_only,
                    is_dynamic: false,
                }),
                ExportKind::All {
                    is_type_only,
                    source,
                    ..
                } => references.push(ModuleReference {
                    span: source.span,
                    source: source.value.clone(),
                    is_type_only: *is_type_only,
                    is_dynamic: false,
                }),
                ExportKind::DefaultExpression(_) | ExportKind::Named { source: None, .. } => {}
            },
            StatementKind::Namespace(namespace) => {
                collect_module_references(&namespace.body, references);
            }
            StatementKind::DeclareGlobal(declare_global) => {
                collect_module_references(&declare_global.body, references);
            }
            _ => {}
        }
    }
}

const BUILTIN_ANNOTATIONS: &[&str] = &["Target", "Retention", "Repeatable", "Inherited"];

const BUILTIN_MACROS: &[&str] = &["Evaluation", "Platform", "Architecture"];

fn is_builtin_meta_annotation(name: &str) -> bool {
    BUILTIN_ANNOTATIONS.contains(&name)
}

fn is_builtin_macro(name: &str) -> bool {
    BUILTIN_MACROS.contains(&name)
}

const AST_MACRO_CONTEXT_MEMBERS: &[(&str, &str, &str)] = &[
    (
        "getTypeChecker",
        "getTypeChecker(): TypeChecker",
        "TypeChecker",
    ),
    ("getSourceFile", "getSourceFile(): SourceFile", "SourceFile"),
    ("report", "report(diagnostic: Diagnostic): void", "void"),
];

const AST_TYPE_CHECKER_MEMBERS: &[(&str, &str, &str)] = &[
    ("getTypeOf", "getTypeOf(value: unknown): Type", "Type"),
    ("getTypeOfName", "getTypeOfName(name: String): Type", "Type"),
];

const AST_FUNCTIONS: &[(&str, &str, &str)] = &[
    (
        "useMacroContext",
        "useMacroContext(): MacroContext",
        "MacroContext",
    ),
    (
        "createIdentifier",
        "Identifier.create(name: String): Identifier",
        "Identifier",
    ),
    (
        "createClassDeclaration",
        "ClassDeclaration.create(...args): ClassDeclaration",
        "ClassDeclaration",
    ),
    (
        "createFunctionDeclaration",
        "FunctionDeclaration.create(...args): FunctionDeclaration",
        "FunctionDeclaration",
    ),
];

pub(crate) fn ast_function(name: &str) -> Option<(&'static str, &'static str)> {
    AST_FUNCTIONS
        .iter()
        .find(|(candidate, _, _)| *candidate == name)
        .map(|(_, signature, return_type)| (*signature, *return_type))
}

fn ast_contract_members(
    contract_name: &str,
) -> Option<&'static [(&'static str, &'static str, &'static str)]> {
    match contract_name {
        "MacroContext" => Some(AST_MACRO_CONTEXT_MEMBERS),
        "TypeChecker" => Some(AST_TYPE_CHECKER_MEMBERS),
        _ => None,
    }
}

pub(crate) fn has_ast_contract_members(contract_name: &str) -> bool {
    ast_contract_members(contract_name).is_some()
}

fn ast_contract_member(contract_name: &str, member_name: &str) -> Option<AstMemberInfo> {
    ast_contract_members(contract_name)?
        .iter()
        .find(|(name, _, _)| *name == member_name)
        .map(|(name, signature, return_type)| AstMemberInfo {
            contract_name: contract_name.to_owned(),
            name: (*name).to_owned(),
            signature: (*signature).to_owned(),
            return_type: (*return_type).to_owned(),
        })
}

pub fn ast_contract_description(type_name: &str) -> Option<&'static str> {
    match type_name {
        "MacroContext" => Some("macro context with type checking, source access, and diagnostics"),
        "TypeChecker" => Some("compile-time type checker supplied by the macro context"),
        "SyntaxKind" => Some("opaque syntax-category identity for the compiler AST"),
        "Type" => Some("opaque resolved semantic type returned by type queries"),
        "SourceFile" => Some("read-only source file supplied by the macro context"),
        "Diagnostic" => Some("compiler diagnostic value accepted by MacroContext.report"),
        _ => None,
    }
}

fn std_namespace_member_completion_kind(kind: crate::stdlib_files::DeclarationKind) -> u8 {
    match kind {
        crate::stdlib_files::DeclarationKind::Class => 7,
        crate::stdlib_files::DeclarationKind::Interface => 8,
        crate::stdlib_files::DeclarationKind::Enum => 13,
        crate::stdlib_files::DeclarationKind::TypeAlias => 8,
        crate::stdlib_files::DeclarationKind::Function => 3,
        crate::stdlib_files::DeclarationKind::Const => 21,
        crate::stdlib_files::DeclarationKind::Let => 6,
        crate::stdlib_files::DeclarationKind::Macro => 15,
        crate::stdlib_files::DeclarationKind::Annotation => 15,
        _ => 6,
    }
}

fn std_namespace_member_kind_label(kind: crate::stdlib_files::DeclarationKind) -> &'static str {
    match kind {
        crate::stdlib_files::DeclarationKind::Class => "class",
        crate::stdlib_files::DeclarationKind::Interface => "interface",
        crate::stdlib_files::DeclarationKind::Enum => "enum",
        crate::stdlib_files::DeclarationKind::TypeAlias => "type",
        crate::stdlib_files::DeclarationKind::Function => "function",
        crate::stdlib_files::DeclarationKind::Const => "const",
        crate::stdlib_files::DeclarationKind::Let => "let",
        crate::stdlib_files::DeclarationKind::Macro => "macro",
        crate::stdlib_files::DeclarationKind::Annotation => "annotation",
        crate::stdlib_files::DeclarationKind::Namespace => "namespace",
        crate::stdlib_files::DeclarationKind::Export => "export",
    }
}

pub fn std_export_completion_kind(export: &tsp_stdlib::StdExport) -> u8 {
    match export.kind {
        tsp_stdlib::StdExportKind::Type => 8,
        tsp_stdlib::StdExportKind::Value => 6,
        tsp_stdlib::StdExportKind::TypeAndValue => 7,
        tsp_stdlib::StdExportKind::BuiltinMacro => 15,
        tsp_stdlib::StdExportKind::MetaAnnotation => 15,
    }
}

pub fn std_export_kind_label(export: &tsp_stdlib::StdExport) -> &'static str {
    match export.kind {
        tsp_stdlib::StdExportKind::Type => "type",
        tsp_stdlib::StdExportKind::Value => "value",
        tsp_stdlib::StdExportKind::TypeAndValue => "type and value",
        tsp_stdlib::StdExportKind::BuiltinMacro => "built-in macro",
        tsp_stdlib::StdExportKind::MetaAnnotation => "built-in meta-annotation",
    }
}

pub fn std_export_detail(specifier: &str, export: &tsp_stdlib::StdExport) -> String {
    format!(
        "standard library {} export from `{specifier}`",
        std_export_kind_label(export)
    )
}

fn std_namespace_import(declaration: &Declaration) -> Option<&str> {
    if declaration.import_kind != Some(ImportKind::Namespace) {
        return None;
    }
    let source = declaration.import_source.as_deref()?;
    tsp_stdlib::is_std_specifier(source).then_some(source)
}

fn push_std_export_completions(
    specifier: &str,
    prefix: &str,
    is_type_only: bool,
    seen: &mut HashSet<String>,
    completions: &mut Vec<Completion>,
) {
    let Some(exports) = tsp_stdlib::module_exports(specifier) else {
        return;
    };
    for export in exports {
        if !export.name.starts_with(prefix)
            || (is_type_only && !export.has_type())
            || !seen.insert(export.name.to_owned())
        {
            continue;
        }
        completions.push(Completion {
            label: export.name.to_owned(),
            kind: std_export_completion_kind(export),
            detail: std_export_detail(specifier, export),
        });
    }
}

fn push_std_enum_member_completions(
    specifier: &str,
    enum_name: &str,
    prefix: &str,
    seen: &mut HashSet<String>,
    completions: &mut Vec<Completion>,
) {
    if let Some(members) = tsp_stdlib::enum_members(specifier, enum_name) {
        for member in members {
            if !member.name.starts_with(prefix) || !seen.insert(member.name.to_owned()) {
                continue;
            }
            completions.push(Completion {
                label: member.name.to_owned(),
                kind: 20,
                detail: format!("enum member {enum_name}.{}", member.name),
            });
        }
        return;
    }
    let Some(file) = crate::stdlib_files::file(specifier) else {
        return;
    };
    for (name, _) in file.enum_members(enum_name) {
        if !name.starts_with(prefix) || !seen.insert(name.clone()) {
            continue;
        }
        completions.push(Completion {
            label: name.clone(),
            kind: 20,
            detail: format!("enum member {enum_name}.{name}"),
        });
    }
}

fn lexical_declaration_at<'a>(
    declarations: &'a [Declaration],
    name: &str,
    offset: usize,
) -> Option<&'a Declaration> {
    let mut candidates = declarations
        .iter()
        .filter(|declaration| {
            declaration.lexical && declaration.name == name && declaration.scope.contains(offset)
        })
        .collect::<Vec<_>>();
    candidates.sort_by_key(|declaration| declaration.lexical_order(offset));
    candidates.into_iter().next()
}

/// Standard-library files that may declare a type implicitly referenced from
/// `offset`: the prelude module plus standard-library modules imported into
/// the enclosing scopes. Types from modules that are not imported must not
/// leak into member completion or inference.
fn std_lookup_files(
    declarations: &[Declaration],
    offset: usize,
) -> Vec<&'static crate::stdlib_files::StdFile> {
    fn push_std_file(
        files: &mut Vec<&'static crate::stdlib_files::StdFile>,
        seen: &mut HashSet<&'static str>,
        specifier: &str,
    ) {
        let Some(file) = crate::stdlib_files::file(specifier) else {
            return;
        };
        if seen.insert(file.specifier) {
            files.push(file);
        }
    }

    let mut files = Vec::new();
    let mut seen = HashSet::new();
    push_std_file(&mut files, &mut seen, "std");
    for declaration in declarations.iter().rev() {
        if !declaration.lexical || !declaration.scope.contains(offset) {
            continue;
        }
        let Some(source) = declaration.import_source.as_deref() else {
            continue;
        };
        if tsp_stdlib::is_std_specifier(source) {
            push_std_file(&mut files, &mut seen, source);
        }
    }
    files
}

fn std_type_owner_from_declarations(
    declarations: &[Declaration],
    type_name: &str,
    offset: usize,
) -> Option<(&'static crate::stdlib_files::StdFile, String)> {
    let normalized = normalize_std_type_text(type_name);
    let reference = TypeReference::parse(&normalized)?;
    let name = reference.name.as_str();
    if let Some((qualifier, local)) = name.rsplit_once('.') {
        if let Some(declaration) = lexical_declaration_at(declarations, qualifier, offset) {
            let module = declaration
                .import_source
                .as_deref()
                .filter(|source| tsp_stdlib::is_std_specifier(source))?;
            let file = crate::stdlib_files::file(module)?;
            if declaration.import_kind == Some(ImportKind::Namespace) {
                return file
                    .has_declared_type(local)
                    .then(|| (file, local.to_owned()));
            }
            if declaration.imported_name.as_deref() != Some(qualifier)
                || !file.has_declaration_of_kind(
                    qualifier,
                    crate::stdlib_files::DeclarationKind::Namespace,
                )
            {
                return None;
            }
            let candidate = format!("{qualifier}.{local}");
            return file
                .has_declared_type(&candidate)
                .then_some((file, candidate));
        }
        let candidate = format!("{qualifier}.{local}");
        let files = std_lookup_files(declarations, offset);
        for file in &files {
            if file.has_declared_type(&candidate) {
                return Some((*file, candidate));
            }
        }
        for file in &files {
            if file
                .has_declaration_of_kind(qualifier, crate::stdlib_files::DeclarationKind::Namespace)
                && file.has_declared_type(local)
            {
                return Some((*file, local.to_owned()));
            }
        }
        return None;
    }
    if let Some(declaration) = lexical_declaration_at(declarations, name, offset) {
        let module = declaration.import_source.as_deref()?;
        if !tsp_stdlib::is_std_specifier(module) {
            return None;
        }
        let file = crate::stdlib_files::file(module)?;
        let owner = declaration.imported_name.as_deref().unwrap_or(name);
        return file
            .has_declared_type(owner)
            .then(|| (file, owner.to_owned()));
    }
    // `MacroContext` and `TypeChecker` are compiler-supplied contracts with a
    // narrowed member surface. When they are not explicitly imported, resolve
    // them through `ast_contract_members` instead of the broader declaration
    // file surface.
    if ast_contract_members(name).is_some() {
        return None;
    }
    for file in std_lookup_files(declarations, offset) {
        if file.has_declared_type(name) {
            return Some((file, name.to_owned()));
        }
    }
    None
}

/// Standard-library modules that may declare a standard type owner, in
/// lookup order for the given module.
fn std_member_owner_files(module: &str) -> Vec<&'static crate::stdlib_files::StdFile> {
    let mut files = Vec::new();
    for candidate in [module, "std/collections", "std/types", "std"] {
        let Some(file) = crate::stdlib_files::file(candidate) else {
            continue;
        };
        if files
            .iter()
            .any(|existing: &&crate::stdlib_files::StdFile| existing.specifier == file.specifier)
        {
            continue;
        }
        files.push(file);
    }
    files
}

/// Breadth-first list of `(file, owner)` pairs along `type_bases` links.
fn std_type_owner_chain(
    module: &str,
    owner: &str,
) -> Vec<(&'static crate::stdlib_files::StdFile, String)> {
    let mut chain = Vec::new();
    let mut queue = std::collections::VecDeque::from([(module.to_owned(), owner.to_owned())]);
    let mut visited: HashSet<(String, String)> = HashSet::new();
    while let Some((current_module, current_owner)) = queue.pop_front() {
        if !visited.insert((current_module.clone(), current_owner.clone())) {
            continue;
        }
        let Some(file) = std_member_owner_files(&current_module)
            .into_iter()
            .find(|file| {
                !file.type_members(&current_owner).is_empty()
                    || !file.type_bases(&current_owner).is_empty()
            })
        else {
            continue;
        };
        for base in file.type_bases(&current_owner) {
            queue.push_back((file.specifier.to_owned(), base.clone()));
        }
        chain.push((file, current_owner));
    }
    chain
}

fn std_member_in_hierarchy(
    module: &str,
    owner: &str,
    member_name: &str,
    is_static: bool,
) -> Option<PreludeMemberInfo> {
    for (file, owner) in std_type_owner_chain(module, owner) {
        let Some(member) = file.type_member(&owner, member_name, is_static) else {
            continue;
        };
        return Some(PreludeMemberInfo {
            module: file.specifier.to_owned(),
            owner,
            name: member.name.clone(),
            kind: member.kind,
            is_static: member.is_static,
            readonly: member.readonly,
            signature: strip_std_member_modifiers(&member.signature).to_owned(),
            return_type: member.return_type.clone(),
            span: member.span,
        });
    }
    None
}

fn strip_std_member_modifiers(signature: &str) -> &str {
    let mut signature = signature.trim();
    while let Some(rest) = signature.strip_prefix("default ") {
        signature = rest.trim_start();
    }
    signature
}

/// Qualify bare sibling type names that live in the std namespace that owns
/// `owner` (for example `Object<T>` inside `namespace Iterator`).
fn qualify_std_namespace_type(
    file: &crate::stdlib_files::StdFile,
    owner: &str,
    text: &str,
) -> String {
    let namespace = match owner.rsplit_once('.') {
        Some((namespace, _)) => namespace,
        None if file
            .has_declaration_of_kind(owner, crate::stdlib_files::DeclarationKind::Namespace) =>
        {
            owner
        }
        None => return text.to_owned(),
    };
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while cursor < text.len() {
        let Some(character) = text[cursor..].chars().next() else {
            break;
        };
        if !is_type_identifier_start(character) {
            output.push(character);
            cursor += character.len_utf8();
            continue;
        }
        let start = cursor;
        cursor += character.len_utf8();
        while cursor < text.len() {
            let next = text[cursor..].chars().next().expect("character");
            if !is_type_identifier_continue(next) {
                break;
            }
            cursor += next.len_utf8();
        }
        let identifier = &text[start..cursor];
        let qualified = format!("{namespace}.{identifier}");
        if !output.ends_with('.') && file.has_declared_type(&qualified) {
            output.push_str(&qualified);
        } else {
            output.push_str(identifier);
        }
    }
    output
}

fn std_substituted_return_type(
    member: &PreludeMemberInfo,
    receiver: &TypeReference,
) -> Option<String> {
    let file = crate::stdlib_files::file(&member.module)?;
    let raw = member.return_type.as_deref()?;
    let parameters = file.type_parameters(&member.owner);
    let mut substitutions = parameters
        .iter()
        .cloned()
        .zip(receiver.arguments.iter().map(TypeReference::render))
        .collect::<HashMap<_, _>>();
    // A fluent method returning `this` keeps the concrete receiver type,
    // including any generic arguments (`Array<Int>`, `Map<String, Int>`).
    substitutions.insert("this".to_owned(), receiver.render());
    let substituted = substitute_type_parameters(raw, &substitutions);
    Some(qualify_std_namespace_type(
        file,
        &member.owner,
        &substituted,
    ))
}

fn std_type_member_return_type(
    declarations: &[Declaration],
    receiver_type: &str,
    member_name: &str,
    is_static: bool,
    offset: usize,
) -> Option<String> {
    let normalized = normalize_std_type_text(receiver_type);
    let reference = TypeReference::parse(&normalized)?;
    let (file, owner) = std_type_owner_from_declarations(declarations, &reference.name, offset)?;
    let member = std_member_in_hierarchy(file.specifier, &owner, member_name, is_static)?;
    std_substituted_return_type(&member, &reference)
}

fn std_contract_for_type_name(
    type_name: &str,
    offset: usize,
    analysis: &Analysis,
) -> Option<tsp_stdlib::StdTypeContract> {
    let normalized = normalize_std_type_text(type_name);
    let reference = TypeReference::parse(&normalized)?;
    let name = reference.name.rsplit('.').next()?;
    if let Some((namespace, exported_name)) = reference.name.rsplit_once('.') {
        if let Some(index) = analysis.resolve_lexical(namespace, offset) {
            let declaration = analysis.declarations.get(index)?;
            if declaration.import_kind == Some(ImportKind::Namespace) {
                let specifier = declaration.import_source.as_deref()?;
                let contract = tsp_stdlib::type_contract(exported_name)?;
                return (tsp_stdlib::is_std_specifier(specifier)
                    && contract.specifier == specifier)
                    .then_some(contract);
            }
            // A qualified member of an imported type (for example
            // `Iterator.Object`) is not a standalone standard-library export.
            return None;
        }
    }
    let index = analysis.resolve_type_declaration(name, offset)?;
    let declaration = analysis.declarations.get(index)?;
    let specifier = declaration.import_source.as_deref()?;
    if !tsp_stdlib::is_std_specifier(specifier) {
        return None;
    }
    let exported_name = declaration.imported_name.as_deref().unwrap_or(name);
    let contract = tsp_stdlib::type_contract(exported_name)?;
    (contract.specifier == specifier).then_some(contract)
}

fn std_namespace_member_return_type(
    declarations: &[Declaration],
    receiver: &str,
    member_name: &str,
    offset: usize,
) -> Option<String> {
    let segments = receiver.split('.').collect::<Vec<_>>();
    let (module, namespace) = match segments.as_slice() {
        [name] => {
            let declaration = declarations.iter().rev().find(|declaration| {
                declaration.lexical
                    && declaration.name == *name
                    && declaration.scope.contains(offset)
                    && declaration.import_kind != Some(ImportKind::Namespace)
            })?;
            let module = declaration
                .import_source
                .as_deref()
                .filter(|module| tsp_stdlib::is_std_specifier(module))?;
            (module, declaration.imported_name.as_deref().unwrap_or(name))
        }
        [namespace, member] => {
            let declaration = declarations.iter().rev().find(|declaration| {
                declaration.lexical
                    && declaration.name == *namespace
                    && declaration.scope.contains(offset)
                    && declaration.import_kind == Some(ImportKind::Namespace)
            })?;
            let module = declaration
                .import_source
                .as_deref()
                .filter(|module| tsp_stdlib::is_std_specifier(module))?;
            (module, *member)
        }
        _ => return None,
    };
    let file = crate::stdlib_files::file(module)?;
    if let Some(member) = file.namespace_member(namespace, member_name) {
        return member
            .return_type
            .as_deref()
            .map(|return_type| qualify_std_namespace_type(file, namespace, return_type));
    }
    let member = std_member_in_hierarchy(module, namespace, member_name, true)?;
    member
        .return_type
        .as_deref()
        .map(|return_type| qualify_std_namespace_type(file, &member.owner, return_type))
}

fn std_contract_member_completion_kind(member: tsp_stdlib::StdMember) -> u8 {
    match member.kind {
        tsp_stdlib::StdMemberKind::Method => 2,
        tsp_stdlib::StdMemberKind::Property => 5,
        tsp_stdlib::StdMemberKind::Constructor => 4,
    }
}

fn std_contract_member_detail(
    contract: tsp_stdlib::StdTypeContract,
    member: tsp_stdlib::StdMember,
    is_static: bool,
) -> String {
    match member.kind {
        tsp_stdlib::StdMemberKind::Method => format!(
            "{}method {}.{}",
            if is_static { "static " } else { "" },
            contract.name,
            member.signature
        ),
        tsp_stdlib::StdMemberKind::Property => format!(
            "{}property {}.{}",
            if member.readonly { "readonly " } else { "" },
            contract.name,
            member.signature
        ),
        tsp_stdlib::StdMemberKind::Constructor => {
            format!("constructor {}.{}", contract.name, member.signature)
        }
    }
}

fn push_std_contract_member_completions(
    contract: tsp_stdlib::StdTypeContract,
    is_static: bool,
    prefix: &str,
    seen: &mut HashSet<String>,
    completions: &mut Vec<Completion>,
) {
    for owner in tsp_stdlib::contract_ancestors(contract) {
        for member in owner.members.iter().copied().filter(|member| {
            member.is_static == is_static
                && member.visibility == tsp_stdlib::StdMemberVisibility::Public
        }) {
            if member.kind == tsp_stdlib::StdMemberKind::Constructor
                || !member.name.starts_with(prefix)
                || !seen.insert(member.name.to_owned())
            {
                continue;
            }
            completions.push(Completion {
                label: member.name.to_owned(),
                kind: std_contract_member_completion_kind(member),
                detail: std_contract_member_detail(owner, member, is_static),
            });
        }
    }
}

fn std_contract_signature(
    contract: tsp_stdlib::StdTypeContract,
    member: tsp_stdlib::StdMember,
) -> Signature {
    Signature {
        declaration_index: 0,
        name: member.name.to_owned(),
        container: Some(contract.name.to_owned()),
        member: true,
        is_constructor: member.kind == tsp_stdlib::StdMemberKind::Constructor,
        label: format!("{}.{}", contract.name, member.signature),
        return_type: member.return_type.map(str::to_owned),
        parameters: member
            .parameters
            .iter()
            .map(|parameter| SignatureParameter {
                label: (*parameter).to_owned(),
                type_name: parameter
                    .split_once(':')
                    .map(|(_, type_name)| type_name.trim().to_owned()),
                optional: parameter
                    .split_once(':')
                    .is_some_and(|(name, _)| name.trim_end().ends_with('?')),
                is_rest: parameter.starts_with("..."),
            })
            .collect(),
    }
}

fn std_type_member_signatures(
    module: &str,
    owner: &str,
    member_name: &str,
    is_static: bool,
) -> Vec<Signature> {
    let mut seen = HashSet::new();
    let mut signatures = Vec::new();
    for (file, owner) in std_type_owner_chain(module, owner) {
        for member in file.type_members(&owner).iter().filter(|member| {
            member.name == member_name
                && member.is_static == is_static
                && member.kind == crate::stdlib_files::StdTypeMemberKind::Method
        }) {
            if let Some(signature) = signature_from_std_type_member(&owner, member) {
                if seen.insert(signature.label.clone()) {
                    signatures.push(signature);
                }
            }
        }
    }
    signatures
}

fn std_namespace_member_signature(member: &StdNamespaceMemberInfo) -> Option<Signature> {
    if member.kind != crate::stdlib_files::DeclarationKind::Function {
        return None;
    }
    let file = crate::stdlib_files::file(&member.module)?;
    let start = member.full_span.start.min(file.source.len());
    let end = member.full_span.end.min(file.source.len());
    let text = file.source.get(start..end)?.trim();
    let text = text.strip_prefix("export ").unwrap_or(text);
    let text = text.strip_prefix("declare ").unwrap_or(text);
    let text = text.strip_prefix("function ").unwrap_or(text);
    let signature = normalize_std_signature(text);
    let parameters = signature_parameters_text(&signature)
        .map(|text| split_top_level_types(text, ','))
        .unwrap_or_default()
        .into_iter()
        .map(|label| SignatureParameter {
            type_name: label
                .split_once(':')
                .map(|(_, type_name)| type_name.trim().to_owned()),
            optional: label
                .split_once(':')
                .is_some_and(|(name, _)| name.trim_end().ends_with('?')),
            is_rest: label.starts_with("..."),
            label,
        })
        .collect();
    let return_type = member
        .return_type
        .as_deref()
        .map(normalize_std_signature)
        .or_else(|| {
            signature
                .rsplit_once("):")
                .map(|(_, return_type)| return_type.trim().to_owned())
        })
        .unwrap_or_default();
    Some(Signature {
        declaration_index: 0,
        name: member.name.clone(),
        container: Some(member.namespace.clone()),
        member: true,
        is_constructor: false,
        label: format!("{}.{signature}", member.namespace),
        return_type: Some(return_type),
        parameters,
    })
}

fn normalize_std_signature(signature: &str) -> String {
    let collapsed = signature.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .replace("< ", "<")
        .replace(" >", ">")
        .replace("( ", "(")
        .replace(" )", ")")
        .replace(" ,", ",")
        .replace(",)", ")")
}

fn signature_parameters_text(signature: &str) -> Option<&str> {
    let open = signature.find('(')?;
    let mut depth = 0usize;
    for (offset, character) in signature[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&signature[open + 1..open + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

fn signature_from_std_type_member(
    owner: &str,
    member: &crate::stdlib_files::StdTypeMember,
) -> Option<Signature> {
    if member.kind != crate::stdlib_files::StdTypeMemberKind::Method {
        return None;
    }
    let normalized = normalize_std_signature(&member.signature);
    let signature = normalized.strip_prefix("default ").unwrap_or(&normalized);
    let signature = signature.strip_prefix("static ").unwrap_or(signature);
    let parameters = signature_parameters_text(signature)
        .map(|text| split_top_level_types(text, ','))
        .unwrap_or_default()
        .into_iter()
        .map(|label| SignatureParameter {
            type_name: label
                .split_once(':')
                .map(|(_, type_name)| type_name.trim().to_owned()),
            optional: label
                .split_once(':')
                .is_some_and(|(name, _)| name.trim_end().ends_with('?')),
            is_rest: label.starts_with("..."),
            label,
        })
        .collect();
    let return_type = member
        .return_type
        .as_deref()
        .map(normalize_std_signature)
        .or_else(|| {
            signature
                .rsplit_once("):")
                .map(|(_, return_type)| return_type.trim().to_owned())
        })
        .unwrap_or_default();
    Some(Signature {
        declaration_index: 0,
        name: member.name.clone(),
        container: Some(owner.to_owned()),
        member: true,
        is_constructor: false,
        label: format!("{owner}.{signature}"),
        return_type: Some(return_type),
        parameters,
    })
}

fn prelude_member_signature(member: &PreludeMemberInfo) -> Option<Signature> {
    let signature = strip_std_member_modifiers(&member.signature);
    let signature = signature
        .strip_prefix("static ")
        .or_else(|| signature.strip_prefix("readonly "))
        .unwrap_or(signature);
    let return_type = member.return_type.as_deref()?;
    Some(signature_from_label(
        &member.name,
        Some(&member.owner),
        signature,
        return_type,
        true,
        false,
    ))
}

fn std_enum_signature(module: &str, enum_name: &str, member_name: &str) -> Option<Signature> {
    if let Some(member) = tsp_stdlib::enum_member(module, enum_name, member_name) {
        if member.kind != tsp_stdlib::StdEnumMemberKind::Tagged {
            return None;
        }
        let parameters = member
            .fields
            .iter()
            .map(|field| SignatureParameter {
                label: format!("{}: {}", field.name, field.type_name),
                type_name: Some(field.type_name.to_owned()),
                optional: false,
                is_rest: false,
            })
            .collect::<Vec<_>>();
        return Some(Signature {
            declaration_index: 0,
            name: member.name.to_owned(),
            container: Some(enum_name.to_owned()),
            member: true,
            is_constructor: false,
            label: format!(
                "{}.{}({})",
                enum_name,
                member.name,
                parameters
                    .iter()
                    .map(|parameter| parameter.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            return_type: Some(format!("{enum_name}<T, R>")),
            parameters,
        });
    }
    let file = crate::stdlib_files::file(module)?;
    let declaration = file.enum_member_declaration(enum_name, member_name)?;
    let open = declaration.find('(')?;
    let close = declaration.rfind(')')?;
    if open >= close {
        return None;
    }
    let parameters = split_top_level_types(&declaration[open + 1..close], ',')
        .into_iter()
        .map(|label| SignatureParameter {
            type_name: label
                .split_once(':')
                .map(|(_, type_name)| type_name.trim().to_owned()),
            optional: label
                .split_once(':')
                .is_some_and(|(name, _)| name.trim_end().ends_with('?')),
            is_rest: label.starts_with("..."),
            label,
        })
        .collect::<Vec<_>>();
    Some(Signature {
        declaration_index: 0,
        name: member_name.to_owned(),
        container: Some(enum_name.to_owned()),
        member: true,
        is_constructor: false,
        label: format!("{enum_name}.{declaration}"),
        return_type: None,
        parameters,
    })
}

fn signature_from_label(
    name: &str,
    container: Option<&str>,
    signature: &str,
    return_type: &str,
    member: bool,
    is_constructor: bool,
) -> Signature {
    let parameters = signature
        .find('(')
        .zip(signature.rfind(')'))
        .filter(|(open, close)| open < close)
        .map(|(open, close)| split_top_level_types(&signature[open + 1..close], ','))
        .unwrap_or_default()
        .into_iter()
        .map(|label| SignatureParameter {
            type_name: label
                .split_once(':')
                .map(|(_, type_name)| type_name.trim().to_owned()),
            optional: label
                .split_once(':')
                .is_some_and(|(name, _)| name.trim_end().ends_with('?')),
            is_rest: label.starts_with("..."),
            label,
        })
        .collect();
    Signature {
        declaration_index: 0,
        name: name.to_owned(),
        container: container.map(str::to_owned),
        member,
        is_constructor,
        label: match container {
            Some(container) => format!("{container}.{signature}"),
            None => signature.to_owned(),
        },
        return_type: Some(return_type.to_owned()),
        parameters,
    }
}

fn std_module_completions(prefix: &str) -> Vec<Completion> {
    let mut completions = tsp::stdlib_sources::sources()
        .filter(|(module, _)| module.starts_with(prefix))
        .map(|(module, _)| Completion {
            label: module.to_owned(),
            kind: 9,
            detail: format!("standard library module `{module}`"),
        })
        .collect::<Vec<_>>();
    completions.sort_by(|left, right| left.label.cmp(&right.label));
    completions
}

pub fn std_context_completions(source: &str, offset: usize) -> Option<Vec<Completion>> {
    if let Some(specifier) = module_specifier_at(source, offset) {
        if is_std_module_prefix(&specifier.prefix) || specifier.value.starts_with("std") {
            return Some(std_module_completions(&specifier.prefix));
        }
    }

    if let Some(import) = named_module_import_at(source, offset) {
        if tsp_stdlib::is_std_specifier(&import.specifier) {
            let prefix_start = word_prefix_start(source, offset);
            let prefix = &source[prefix_start..offset];
            let mut seen = HashSet::new();
            let mut completions = Vec::new();
            push_std_export_completions(
                &import.specifier,
                prefix,
                import.is_type_only,
                &mut seen,
                &mut completions,
            );
            completions.sort_by(|left, right| left.label.cmp(&right.label));
            return Some(completions);
        }
    }

    None
}

pub fn offset_inside_string_or_comment(source: &str, offset: usize) -> bool {
    let target = offset.min(source.len());
    if !source.is_char_boundary(target) {
        return false;
    }

    let mut quote = None;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut escaped = false;
    let mut index = 0;
    while index < target {
        let character = source[index..]
            .chars()
            .next()
            .expect("index is a character boundary");
        let next = source[index + character.len_utf8()..].chars().next();

        if line_comment {
            if matches!(character, '\r' | '\n') {
                line_comment = false;
            }
        } else if block_comment {
            if character == '*' && next == Some('/') {
                block_comment = false;
                index += 1;
            }
        } else if let Some(active_quote) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == active_quote {
                quote = None;
            }
        } else if character == '/' && next == Some('/') {
            line_comment = true;
            index += 1;
        } else if character == '/' && next == Some('*') {
            block_comment = true;
            index += 1;
        } else if matches!(character, '"' | '\'' | '`') {
            quote = Some(character);
        }
        index += character.len_utf8();
    }

    quote.is_some() || line_comment || block_comment
}

pub fn module_specifier_at(source: &str, offset: usize) -> Option<ModuleSpecifierAt> {
    let target = offset.min(source.len());
    if !source.is_char_boundary(target) {
        return None;
    }

    let mut quote = None;
    let mut quote_start = 0;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut escaped = false;
    let mut index = 0;
    while index < target {
        let character = source[index..]
            .chars()
            .next()
            .expect("index is a character boundary");
        let next = source[index + character.len_utf8()..].chars().next();

        if line_comment {
            if matches!(character, '\r' | '\n') {
                line_comment = false;
            }
        } else if block_comment {
            if character == '*' && next == Some('/') {
                block_comment = false;
                index += 1;
            }
        } else if let Some(active_quote) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == active_quote || matches!(character, '\r' | '\n') {
                quote = None;
            }
        } else if character == '/' && next == Some('/') {
            line_comment = true;
            index += 1;
        } else if character == '/' && next == Some('*') {
            block_comment = true;
            index += 1;
        } else if matches!(character, '"' | '\'') {
            quote = Some(character);
            quote_start = index;
            escaped = false;
        }
        index += character.len_utf8();
    }

    if quote.is_none() && !line_comment && !block_comment {
        if let Some(character) = source[target..].chars().next() {
            if matches!(character, '"' | '\'') {
                quote = Some(character);
                quote_start = target;
            }
        }
    }

    let quote = quote?;
    if !matches!(
        module_reference_keyword(&source[..quote_start]),
        Some("from" | "import")
    ) {
        return None;
    }

    let content_start = quote_start + quote.len_utf8();
    let mut close_start = None;
    let mut escaped = false;
    for (relative, character) in source[content_start..].char_indices() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == quote {
            close_start = Some(content_start + relative);
            break;
        } else if matches!(character, '\r' | '\n') {
            break;
        }
    }

    let Some(close_start) = close_start else {
        if target < content_start {
            return None;
        }
        let prefix = source.get(content_start..target)?.to_owned();
        return Some(ModuleSpecifierAt {
            value: prefix.clone(),
            prefix,
            span: Span::new(content_start, target),
            full_span: Span::new(quote_start, target),
            quote,
            closed: false,
        });
    };
    if target > close_start {
        return None;
    }

    let full_end = close_start + quote.len_utf8();
    let prefix_end = target.min(close_start).max(content_start);
    Some(ModuleSpecifierAt {
        value: source.get(content_start..close_start)?.to_owned(),
        prefix: source.get(content_start..prefix_end)?.to_owned(),
        span: Span::new(content_start, close_start),
        full_span: Span::new(quote_start, full_end),
        quote,
        closed: true,
    })
}

pub fn annotation_at_sign_at(source: &str, offset: usize) -> bool {
    let target = offset.min(source.len());
    if !source.is_char_boundary(target) {
        return false;
    }
    if source.as_bytes().get(target) != Some(&b'@') {
        return false;
    };

    !offset_inside_string_or_comment(source, target)
}

pub fn annotation_name_span_at(source: &str, offset: usize) -> Option<Span> {
    let target = offset.min(source.len());
    if !source.is_char_boundary(target) {
        return None;
    }
    let Ok(tokens) = lexer::tokenize(source) else {
        return None;
    };

    for (index, token) in tokens.iter().enumerate() {
        if !matches!(token.kind, TokenKind::Punctuation(Punctuation::At)) {
            continue;
        }
        let Some(name) = tokens.get(index + 1) else {
            continue;
        };
        if !matches!(name.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
            continue;
        }

        let mut end = name.span.end;
        let mut cursor = index + 2;
        while matches!(
            tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Punctuation(Punctuation::Dot))
        ) {
            let Some(segment) = tokens.get(cursor + 1) else {
                break;
            };
            if !matches!(segment.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
                break;
            }
            end = segment.span.end;
            cursor += 2;
        }

        if name.span.start <= target && target <= end {
            return Some(Span::new(name.span.start, end));
        }
    }

    None
}

fn module_reference_keyword(before_quote: &str) -> Option<&str> {
    let mut text = before_quote.trim_end();
    if let Some(without_open_paren) = text.strip_suffix('(') {
        text = without_open_paren.trim_end();
    }
    let mut start = text.len();
    for (index, character) in text.char_indices().rev() {
        if character.is_alphanumeric() || matches!(character, '_' | '$') {
            start = index;
        } else {
            break;
        }
    }
    text.get(start..)
}

fn is_std_module_prefix(prefix: &str) -> bool {
    tsp::stdlib_sources::sources().any(|(module, _)| module.starts_with(prefix))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NamedModuleImportAt {
    specifier: String,
    is_type_only: bool,
}

fn named_module_import_at(source: &str, offset: usize) -> Option<NamedModuleImportAt> {
    let tokens = lexer::tokenize(source).ok()?;
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(
            token.kind,
            TokenKind::Keyword(lexer::Keyword::Import | lexer::Keyword::Export)
        ) {
            continue;
        }
        let mut cursor = index + 1;
        let mut is_type_only = false;
        if matches!(
            tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Keyword(lexer::Keyword::Type))
        ) {
            is_type_only = true;
            cursor += 1;
        }
        if !matches!(
            tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Punctuation(Punctuation::LeftBrace))
        ) {
            continue;
        }
        let open = cursor;
        let mut depth = 0usize;
        let mut close = None;
        for (position, candidate) in tokens.iter().enumerate().skip(open) {
            match candidate.kind {
                TokenKind::Punctuation(Punctuation::LeftBrace) => depth += 1,
                TokenKind::Punctuation(Punctuation::RightBrace) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close = Some(position);
                        break;
                    }
                }
                TokenKind::Eof => break,
                _ => {}
            }
        }
        let Some(close) = close else {
            continue;
        };
        if offset < tokens[open].span.end || offset > tokens[close].span.start {
            continue;
        }
        let from_index = close + 1;
        if !matches!(
            tokens.get(from_index).map(|token| &token.kind),
            Some(TokenKind::Keyword(lexer::Keyword::From))
        ) {
            continue;
        }
        let Some(string) = tokens.get(from_index + 1) else {
            continue;
        };
        if string.kind != TokenKind::String {
            continue;
        }
        return Some(NamedModuleImportAt {
            specifier: string.text.clone(),
            is_type_only,
        });
    }
    None
}

pub fn is_reserved_word(value: &str) -> bool {
    lexer::is_reserved_word(value)
}

pub fn words(source: &str) -> Vec<Word> {
    let Ok(tokens) = lexer::tokenize(source) else {
        return fallback_words(source);
    };

    let mut words = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(token.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
            continue;
        }
        let member = index > 0
            && matches!(
                tokens[index - 1].kind,
                TokenKind::Punctuation(Punctuation::Dot | Punctuation::QuestionDot)
            );
        let receiver = if member {
            receiver_before_token(&tokens, index - 1)
        } else {
            None
        };
        words.push(Word {
            text: token.text.clone(),
            span: token.span,
            member,
            receiver,
            quote_scope: None,
        });
    }
    words
}

pub fn keyword_documentation_for(word: &str, locale: Locale) -> Option<&'static str> {
    let (english, chinese) = keyword_descriptions(word)?;
    Some(match locale {
        Locale::En => english,
        Locale::Zh => chinese,
    })
}

fn keyword_descriptions(word: &str) -> Option<(&'static str, &'static str)> {
    Some(match word {
        "abstract" => (
            "Declares an abstract class or abstract member that concrete subclasses must implement.",
            "声明抽象类或抽象成员，由具体子类提供实现。",
        ),
        "annotation" => (
            "Declares an annotation that can be applied to declarations with `@`.",
            "声明可用 `@` 应用到声明上的注解。",
        ),
        "as" => (
            "Specifies an alias in imports and exports, or performs a checked type cast.",
            "在导入和导出中指定别名，也用于受检查的类型转换。",
        ),
        "async" => (
            "Declares an async function, method, generator, or async macro (`async macro`); its body can use `await`.",
            "声明异步函数、方法、生成器或异步宏（`async macro`），其体内可使用 `await`。",
        ),
        "await" => (
            "Waits for a Promise to settle, producing its value or propagating its rejection.",
            "等待 Promise 完成，取得成功值或传播拒绝。",
        ),
        "break" => ("Exits the current loop.", "退出当前循环。"),
        "case" => (
            "Reserved word; use `match` for multi-way branching.",
            "保留字。多分支匹配使用 `match`。",
        ),
        "catch" => (
            "Handles Promise rejections from a `try` block using pattern matching.",
            "用模式匹配处理 `try` 块中的 Promise 拒绝。",
        ),
        "class" => (
            "Declares a class with constructors, fields, and methods.",
            "声明具有构造器、字段和方法的类。",
        ),
        "const" => (
            "Declares a block-scoped variable binding that cannot be reassigned.",
            "声明不可重新赋值的块级变量绑定。",
        ),
        "constructor" => (
            "Declares an instance constructor and its parameters.",
            "声明实例构造器及其参数。",
        ),
        "continue" => (
            "Ends the current iteration and continues with the next one.",
            "结束当前迭代并继续下一轮循环。",
        ),
        "debugger" => (
            "Reserved word; the language has no debugger statement.",
            "保留字，当前语法没有调试器语句。",
        ),
        "default" => (
            "Marks a module's default export, or in a `.d.tsp` interface marks a method or accessor with a default implementation.",
            "指定模块的默认导出，或在 `.d.tsp` 接口中标记带默认实现的方法或访问器。",
        ),
        "declare" => (
            "Declares an entity that already exists externally (such as `declare global`); `.d.tsp` files are already in a declaration context and do not need `declare` on each declaration.",
            "声明外部已存在的实体（如 `declare global`）；`.d.tsp` 文件已自动处于声明上下文，无需逐项书写 `declare`。",
        ),
        "delete" => (
            "Reserved word; the language has no property deletion operator.",
            "保留字，当前语法没有删除属性的运算符。",
        ),
        "do" => (
            "Runs the loop body first, then checks the continuation condition with `while`.",
            "先执行循环体，再用 `while` 检查继续条件。",
        ),
        "else" => (
            "Selects an alternative branch when the `if` condition is false.",
            "在 `if` 条件为假时选择另一分支。",
        ),
        "enum" => (
            "Declares a constant enum or a tagged union enum; constant members are numbered from 0, and tagged members may carry data.",
            "声明常量枚举或带标签联合枚举；常量枚举成员从 0 自动编号，带标签枚举成员可携带数据。",
        ),
        "export" => (
            "Exposes declarations or existing bindings to other modules.",
            "将声明或已有绑定公开给其他模块。",
        ),
        "extends" => (
            "Declares inheritance, constrains a type parameter, or tests a type relation in a conditional type.",
            "声明继承关系、约束类型参数，或在条件类型中测试类型关系。",
        ),
        "false" => ("The boolean literal `false`.", "布尔字面量，表示假。"),
        "finally" => (
            "Runs cleanup code when leaving a `try` or `catch` block.",
            "在离开 `try` 或 `catch` 时执行清理代码。",
        ),
        "for" => (
            "Starts a counted loop, a property enumeration, or an iteration over an iterable (including `for await`).",
            "开始计数循环、属性遍历或可迭代值遍历（包括 `for await`）。",
        ),
        "from" => (
            "Specifies the source module for an import or re-export.",
            "指定导入或重新导出的来源模块。",
        ),
        "function" => (
            "Declares a function, optionally with type parameters, parameters, and a return type.",
            "声明函数，可指定类型参数、参数和返回类型。",
        ),
        "get" => (
            "Declares an accessor invoked when reading a property.",
            "声明读取属性时执行的访问器。",
        ),
        "global" => (
            "Introduces globally visible declarations inside `declare global`.",
            "在 `declare global` 中声明全局可见的名称。",
        ),
        "if" => (
            "Selects a branch to execute based on a condition.",
            "根据条件选择执行分支。",
        ),
        "implements" => (
            "Lists the interface contracts that a class implements.",
            "列出类承诺实现的接口契约。",
        ),
        "import" => (
            "Imports bindings from a module; `import type` imports only types.",
            "引入模块的绑定；`import type` 只引入类型。",
        ),
        "in" => (
            "Enumerates keys in a `for...in` loop.",
            "在 `for...in` 循环中遍历键。",
        ),
        "infer" => (
            "Binds a type inferred from the matched pattern in a type pattern.",
            "在类型模式中绑定从匹配结果推导出的类型。",
        ),
        "instanceof" => (
            "Tests a value's runtime type (or assignability in type computation) and can narrow its type.",
            "测试值的运行时类型（在类型计算中测试可赋值性），可用于类型收窄。",
        ),
        "interface" => (
            "Declares an object contract, function signature, or construct signature interface.",
            "声明对象契约、函数签名或构造签名接口。",
        ),
        "let" => (
            "Declares a reassignable block-scoped binding.",
            "声明可重新赋值的块级绑定。",
        ),
        "macro" => (
            "Declares a compile-time macro applied with `@` to a target node to inspect or generate AST code.",
            "声明编译期宏，用 `@` 应用到目标节点以读取或生成语法树代码。",
        ),
        "match" => (
            "An expression that selects a branch by pattern and requires exhaustive coverage.",
            "按模式选择分支的表达式，并检查分支覆盖情况。",
        ),
        "namespace" => (
            "Groups declarations under a shared qualified name.",
            "将一组声明组织到同一限定名称下。",
        ),
        "never" => (
            "The type with no possible values.",
            "表示没有可能值的类型。",
        ),
        "new" => (
            "Calls a constructor to create an instance.",
            "调用构造器并创建实例。",
        ),
        "null" => (
            "The null literal, also usable in type positions.",
            "表示空值的字面量，也可出现在类型位置。",
        ),
        "of" => (
            "Iterates over the elements of an iterable in a `for...of` loop.",
            "在 `for...of` 中依次读取可迭代对象的元素。",
        ),
        "override" => (
            "Marks a declaration that overrides an inherited member.",
            "标记覆盖继承成员的声明。",
        ),
        "private" => (
            "Restricts member access to the declaring class.",
            "将成员的访问限制在声明类内。",
        ),
        "protected" => (
            "Allows the declaring class and its subclasses to access the member.",
            "允许声明类和子类访问成员。",
        ),
        "public" => (
            "Allows external code to access the member.",
            "允许外部代码访问成员。",
        ),
        "quote" => (
            "Constructs an AST fragment inside a macro; `${...}` interpolates nodes or node sequences.",
            "在宏中构造 AST 语法片段，可用 `${...}` 插入节点或节点序列。",
        ),
        "readonly" => (
            "Marks a class or interface field, array, or tuple type as readonly.",
            "将类/接口字段、数组或元组类型标记为只读。",
        ),
        "return" => (
            "Exits the current function or type computation block with a result.",
            "结束当前函数或类型计算并返回结果。",
        ),
        "set" => (
            "Declares an accessor invoked when assigning to a property.",
            "声明给属性赋值时执行的访问器。",
        ),
        "static" => (
            "Declares a member or initialization block that belongs to the class itself.",
            "声明属于类本身的成员或初始化块。",
        ),
        "super" => (
            "Refers to the base class constructor or an inherited member.",
            "引用基类构造器或继承的成员。",
        ),
        "switch" => (
            "Reserved word; use `match` for multi-way branching.",
            "保留字。多分支匹配使用 `match`。",
        ),
        "this" => (
            "Refers to the current receiver; in type positions it denotes the receiver's type.",
            "引用当前接收者，在类型位置可表示接收者的类型。",
        ),
        "throw" => (
            "Reserved word; recoverable errors propagate as Promise rejections.",
            "保留字。可恢复错误通过异步拒绝传播。",
        ),
        "true" => ("The boolean literal `true`.", "布尔字面量，表示真。"),
        "try" => (
            "Starts a block whose Promise rejections can be handled by `catch` or `finally`.",
            "开始由 `catch` 或 `finally` 处理的代码块，用于处理 Promise 拒绝。",
        ),
        "type" => (
            "Declares a type alias, a compile-time type computation block (`type Foo<T> { return match (T) { ... } }`), or marks imports and exports as type-only.",
            "声明类型别名、编译期类型计算块（`type Foo<T> { return match (T) { ... } }`），或标记仅涉及类型的导入与导出。",
        ),
        "typeof" => (
            "Yields the static type of a value in a type position.",
            "在类型位置取得值的静态类型。",
        ),
        "undefined" => (
            "The undefined value, also usable in type positions.",
            "表示未定义的值，也可出现在类型位置。",
        ),
        "unknown" => (
            "Accepts any value; it must be narrowed before use.",
            "接受任意值，使用前需将类型收窄。",
        ),
        "using" => (
            "Binds a disposable resource and releases it when leaving scope; `await using` supports async disposal.",
            "绑定可释放资源，并在离开作用域时释放；`await using` 支持异步释放。",
        ),
        "var" => (
            "Reserved word; use `let` or `const` for variable declarations.",
            "保留字。变量声明使用 `let` 或 `const`。",
        ),
        "void" => (
            "The type for a call that produces no usable return value.",
            "表示调用者不使用返回值的类型。",
        ),
        "while" => (
            "Repeats a loop body while a condition holds.",
            "当条件成立时反复执行循环体。",
        ),
        "with" => (
            "Reserved word; the language has no `with` statement.",
            "保留字，当前语法没有 `with` 语句。",
        ),
        "yield" => (
            "Yields a value from a generator or delivers a `match` result; `yield*` delegates iteration to another generator.",
            "从生成器产出一个值，或在 `match` 分支中交付结果；`yield*` 委托另一生成源。",
        ),
        _ => return None,
    })
}

pub fn word_at(source: &str, offset: usize) -> Option<Word> {
    words(source).into_iter().find(|word| {
        (word.span.start <= offset && offset < word.span.end)
            || (word.span.end == offset && word.span.start < offset)
    })
}

fn receiver_before_token(tokens: &[lexer::Token], dot_index: usize) -> Option<String> {
    let mut end = dot_index;
    let mut segments = Vec::new();
    loop {
        let index = end.checked_sub(1)?;
        let token = &tokens[index];
        if !matches!(token.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
            break;
        }
        segments.push(token.text.clone());
        let Some(before) = index.checked_sub(1) else {
            break;
        };
        if !matches!(
            tokens[before].kind,
            TokenKind::Punctuation(Punctuation::Dot | Punctuation::QuestionDot)
        ) {
            break;
        }
        end = before;
    }
    segments.reverse();
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("."))
    }
}

fn decorator_spans(source: &str) -> HashSet<Span> {
    let Ok(tokens) = lexer::tokenize(source) else {
        return HashSet::new();
    };

    let mut spans = HashSet::new();
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(token.kind, TokenKind::Punctuation(Punctuation::At)) {
            continue;
        }
        let Some(name) = tokens.get(index + 1) else {
            continue;
        };
        if matches!(name.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
            spans.insert(name.span);
        }
        let mut cursor = index + 2;
        while matches!(
            tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Punctuation(Punctuation::Dot))
        ) {
            let Some(segment) = tokens.get(cursor + 1) else {
                break;
            };
            if matches!(segment.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
                spans.insert(segment.span);
            }
            cursor += 2;
        }
    }
    spans
}

pub(crate) fn semantic_token_type(declaration: &Declaration) -> Option<SemanticTokenType> {
    if let Some(token_type) = std_import_semantic_token_type(declaration) {
        return Some(token_type);
    }
    Some(match declaration.kind {
        SymbolKind::Module if declaration.import_kind == Some(ImportKind::Namespace) => {
            SemanticTokenType::Namespace
        }
        SymbolKind::Module => SemanticTokenType::Variable,
        SymbolKind::Namespace => SemanticTokenType::Namespace,
        SymbolKind::Class => SemanticTokenType::Class,
        SymbolKind::Interface => SemanticTokenType::Interface,
        SymbolKind::Enum => SemanticTokenType::Enum,
        SymbolKind::TypeAlias => SemanticTokenType::Type,
        SymbolKind::TypeParameter => SemanticTokenType::TypeParameter,
        SymbolKind::Function => SemanticTokenType::Function,
        SymbolKind::Method | SymbolKind::Constructor => SemanticTokenType::Method,
        SymbolKind::Variable | SymbolKind::Constant => SemanticTokenType::Variable,
        SymbolKind::Parameter => SemanticTokenType::Parameter,
        SymbolKind::Property | SymbolKind::Field => SemanticTokenType::Property,
        SymbolKind::EnumMember => SemanticTokenType::EnumMember,
        SymbolKind::Operator => return None,
        SymbolKind::Annotation => SemanticTokenType::Annotation,
        SymbolKind::Macro => SemanticTokenType::Macro,
    })
}

fn std_import_semantic_token_type(declaration: &Declaration) -> Option<SemanticTokenType> {
    let specifier = declaration.import_source.as_deref()?;
    if !tsp_stdlib::is_std_specifier(specifier) {
        return None;
    }
    match declaration.import_kind? {
        ImportKind::Namespace => Some(SemanticTokenType::Namespace),
        ImportKind::Named => {
            let exported_name = declaration.imported_name.as_deref()?;
            let export = tsp_stdlib::export(specifier, exported_name)?;
            Some(std_export_semantic_token_type(specifier, &export))
        }
        ImportKind::Default => None,
    }
}

fn std_export_semantic_token_type(
    specifier: &str,
    export: &tsp_stdlib::StdExport,
) -> SemanticTokenType {
    if is_builtin_macro(export.name) {
        return SemanticTokenType::Macro;
    }
    if specifier == "std/ast" && ast_function(export.name).is_some() {
        return SemanticTokenType::Function;
    }
    if export.namespace {
        return SemanticTokenType::Namespace;
    }
    if export.enum_members.is_some() {
        return SemanticTokenType::Enum;
    }
    if export.constructible || crate::stdlib_files::is_prelude_class(specifier, export.name) {
        return SemanticTokenType::Class;
    }
    if export.has_type() && tsp_stdlib::is_interface_name(export.name) {
        return SemanticTokenType::Interface;
    }
    match export.kind {
        tsp_stdlib::StdExportKind::Type => SemanticTokenType::Type,
        tsp_stdlib::StdExportKind::Value => SemanticTokenType::Variable,
        tsp_stdlib::StdExportKind::TypeAndValue => SemanticTokenType::Type,
        tsp_stdlib::StdExportKind::BuiltinMacro => SemanticTokenType::Macro,
        tsp_stdlib::StdExportKind::MetaAnnotation => SemanticTokenType::Annotation,
    }
}

/// Whether `offset` names a type rather than a value.
///
/// Type positions are the right-hand side of an annotation (`let value: Type`),
/// the target of a type alias (`type Alias = Type`) and type arguments
/// (`Array<Type>`). Value positions are everything else.
pub fn is_type_position(source: &str, offset: usize) -> bool {
    let bytes = source.as_bytes();
    let mut index = offset.min(source.len());
    while index > 0 && bytes[index - 1].is_ascii_whitespace() {
        index -= 1;
    }
    if index == 0 {
        return false;
    }
    match bytes[index - 1] {
        b':' => true,
        b'<' => true,
        b'=' => {
            let line_start = source[..index].rfind('\n').map(|i| i + 1).unwrap_or(0);
            source[line_start..index].trim_start().starts_with("type ")
        }
        _ => false,
    }
}

/// Start offset of the receiver expression that precedes the `.` at `prefix_start`.
pub(crate) fn receiver_start(source: &str, prefix_start: usize) -> usize {
    let before = &source[..prefix_start.min(source.len())];
    let trimmed = before.trim_end();
    let without_dot = trimmed.strip_suffix('.').unwrap_or(trimmed);
    let without_dot = without_dot.trim_end();
    without_dot
        .char_indices()
        .rev()
        .find(|(_, character)| {
            !(character.is_alphanumeric() || matches!(character, '_' | '$' | '.'))
        })
        .map_or(0, |(index, character)| index + character.len_utf8())
}

pub(crate) fn completion_receiver(source: &str, prefix_start: usize) -> (bool, Option<String>) {
    let line_start = source[..prefix_start.min(source.len())]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let before_prefix = source[line_start..prefix_start].trim_end();
    if !before_prefix.ends_with('.') {
        return (false, None);
    }
    if let Some(receiver) = receiver_before_offset(source, prefix_start) {
        return (true, Some(receiver));
    }
    let before_dot = before_prefix
        .strip_suffix('.')
        .unwrap_or(before_prefix)
        .trim_end();
    let before_dot = before_dot
        .strip_suffix('?')
        .unwrap_or(before_dot)
        .trim_end();
    let start = word_prefix_start(before_dot, before_dot.len());
    if start == before_dot.len() {
        (true, None)
    } else {
        (true, Some(before_dot[start..].to_owned()))
    }
}

pub(crate) fn word_prefix_start(source: &str, offset: usize) -> usize {
    let offset = offset.min(source.len());
    let mut start = offset;
    for (index, character) in source[..offset].char_indices().rev() {
        if character.is_alphanumeric() || matches!(character, '_' | '$') {
            start = index;
        } else {
            break;
        }
    }
    start
}

pub fn annotation_completion_prefix(source: &str, offset: usize) -> Option<String> {
    let offset = offset.min(source.len());
    if !source.is_char_boundary(offset) {
        return None;
    }
    let prefix_start = word_prefix_start(source, offset);
    let before_prefix = source.get(..prefix_start)?.trim_end();
    before_prefix
        .ends_with('@')
        .then(|| source[prefix_start..offset].to_owned())
}

pub fn builtin_annotation_completions(prefix: &str) -> Vec<Completion> {
    BUILTIN_ANNOTATIONS
        .iter()
        .chain(BUILTIN_MACROS)
        .filter(|name| name.starts_with(prefix))
        .map(|name| {
            let (kind, detail) = if is_builtin_meta_annotation(name) {
                (
                    SymbolKind::Annotation.completion_kind(),
                    "imported meta annotation from `std`".to_owned(),
                )
            } else {
                (
                    SymbolKind::Macro.completion_kind(),
                    "imported compiler macro from `std`".to_owned(),
                )
            };
            Completion {
                label: (*name).to_owned(),
                kind,
                detail,
            }
        })
        .collect()
}

pub fn prelude_member_completions(source: &str, offset: usize) -> Option<Vec<Completion>> {
    let prefix_start = word_prefix_start(source, offset);
    let (member, receiver) = completion_receiver(source, prefix_start);
    let receiver = receiver?;
    if !member {
        return None;
    }

    let prefix = &source[prefix_start..offset.min(source.len())];
    let file = crate::stdlib_files::file("std")?;
    let (owner, is_static) = if tsp_stdlib::PRELUDE_VALUES.contains(&receiver.as_str()) {
        (receiver.clone(), true)
    } else {
        (
            declared_type_before_offset(source, &receiver, offset)?,
            false,
        )
    };
    let mut seen = HashSet::new();
    let mut completions = Vec::new();

    for member in file
        .type_members(&owner)
        .iter()
        .filter(|member| member.is_static == is_static && member.name.starts_with(prefix))
    {
        if !seen.insert(member.name.clone()) {
            continue;
        }
        let kind = if member.kind == crate::stdlib_files::StdTypeMemberKind::Method {
            2
        } else {
            5
        };
        let detail = if member.kind == crate::stdlib_files::StdTypeMemberKind::Method {
            format!(
                "static method {}.{}",
                owner,
                member.signature.trim_start_matches("static ").trim()
            )
        } else {
            format!(
                "{}property {}.{}",
                if member.readonly { "readonly " } else { "" },
                owner,
                member.signature.trim_start_matches("static ").trim()
            )
        };
        completions.push(Completion {
            label: member.name.clone(),
            kind,
            detail,
        });
    }

    if !is_static {
        completions.sort_by(|left, right| left.label.cmp(&right.label));
        return Some(completions);
    }

    for member in file.namespace_members(&owner) {
        if !member.name.starts_with(prefix)
            || !matches!(
                member.kind,
                crate::stdlib_files::DeclarationKind::Class
                    | crate::stdlib_files::DeclarationKind::Interface
                    | crate::stdlib_files::DeclarationKind::TypeAlias
                    | crate::stdlib_files::DeclarationKind::Enum
            )
            || !seen.insert(member.name.clone())
        {
            continue;
        }
        completions.push(Completion {
            label: member.name.clone(),
            kind: std_namespace_member_completion_kind(member.kind),
            detail: format!(
                "{} {}.{}",
                std_namespace_member_kind_label(member.kind),
                owner,
                member.name
            ),
        });
    }

    completions.sort_by(|left, right| left.label.cmp(&right.label));
    Some(completions)
}

pub fn local_completions(source: &str, offset: usize) -> Vec<Completion> {
    let prefix_start = word_prefix_start(source, offset);
    if completion_receiver(source, prefix_start).0
        || annotation_completion_prefix(source, offset).is_some()
    {
        return Vec::new();
    }
    let prefix = &source[prefix_start..offset.min(source.len())];
    if prefix.is_empty() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut completions = Vec::new();
    for line in source[..offset.min(source.len())].lines() {
        for (keyword, kind) in [
            ("function", SymbolKind::Function),
            ("macro", SymbolKind::Macro),
            ("annotation", SymbolKind::Annotation),
            ("class", SymbolKind::Class),
            ("interface", SymbolKind::Interface),
            ("enum", SymbolKind::Enum),
            ("const", SymbolKind::Variable),
            ("let", SymbolKind::Variable),
            ("var", SymbolKind::Variable),
            ("type", SymbolKind::TypeAlias),
        ] {
            let Some(keyword_end) = line.find(keyword).map(|index| index + keyword.len()) else {
                continue;
            };
            let before = &line[..keyword_end - keyword.len()];
            if before
                .chars()
                .last()
                .is_some_and(|character| character.is_alphanumeric() || character == '_')
            {
                continue;
            }
            let rest = line[keyword_end..].trim_start();
            let name_end = rest
                .find(|character: char| {
                    !(character.is_alphanumeric() || character == '_' || character == '$')
                })
                .unwrap_or(rest.len());
            let name = &rest[..name_end];
            if name.is_empty() || !name.starts_with(prefix) || !seen.insert(name.to_owned()) {
                continue;
            }
            completions.push(Completion {
                label: name.to_owned(),
                kind: kind.completion_kind(),
                detail: format!("{keyword} {name}"),
            });
        }
    }
    completions.sort_by(|left, right| left.label.cmp(&right.label));
    completions
}

fn declared_type_before_offset(source: &str, receiver: &str, offset: usize) -> Option<String> {
    for line in source[..offset.min(source.len())].lines() {
        let mut search_from = 0;
        while let Some(relative) = line[search_from..].find(receiver) {
            let start = search_from + relative;
            let end = start + receiver.len();
            let boundary_before = line[..start].chars().next_back().is_none_or(|character| {
                !(character.is_alphanumeric() || character == '_' || character == '$')
            });
            let boundary_after = line[end..].chars().next().is_none_or(|character| {
                !(character.is_alphanumeric() || character == '_' || character == '$')
            });
            if boundary_before && boundary_after {
                let rest = line[end..].trim_start();
                if let Some(rest) = rest.strip_prefix(':') {
                    let type_name = rest
                        .trim_start()
                        .split(|character: char| {
                            character.is_whitespace()
                                || matches!(character, '<' | '[' | '|' | '=' | ';' | ',' | ')')
                        })
                        .next()
                        .unwrap_or_default();
                    if !type_name.is_empty() {
                        return Some(type_name.to_owned());
                    }
                }
            }
            search_from = end;
        }
    }
    None
}

fn fallback_words(source: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut start = None;
    for (index, character) in source.char_indices() {
        if character.is_alphanumeric() || matches!(character, '_' | '$') {
            start.get_or_insert(index);
        } else if let Some(word_start) = start.take() {
            let text = &source[word_start..index];
            let member = source[..word_start].trim_end().ends_with('.');
            words.push(Word {
                text: text.to_owned(),
                span: Span::new(word_start, index),
                member,
                receiver: member
                    .then(|| receiver_before_offset(source, word_start))
                    .flatten(),
                quote_scope: None,
            });
        }
    }
    if let Some(word_start) = start {
        let member = source[..word_start].trim_end().ends_with('.');
        words.push(Word {
            text: source[word_start..].to_owned(),
            span: Span::new(word_start, source.len()),
            member,
            receiver: member
                .then(|| receiver_before_offset(source, word_start))
                .flatten(),
            quote_scope: None,
        });
    }
    words
}

fn receiver_before_offset(source: &str, word_start: usize) -> Option<String> {
    let line_start = source[..word_start.min(source.len())]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let mut end = word_start;
    let mut segments = Vec::new();
    loop {
        let before = source[line_start..end].trim_end();
        let Some(before_dot) = before.strip_suffix('.') else {
            break;
        };
        let before_dot = before_dot.trim_end();
        let before_dot = before_dot
            .strip_suffix('?')
            .unwrap_or(before_dot)
            .trim_end();
        let start = word_prefix_start(before_dot, before_dot.len());
        if start == before_dot.len() {
            break;
        }
        segments.push(before_dot[start..].to_owned());
        end = line_start + start;
    }
    segments.reverse();
    if segments.is_empty()
        || (segments.len() == 1 && matches!(segments[0].as_str(), "this" | "super"))
    {
        None
    } else {
        Some(segments.join("."))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CallContext {
    pub(crate) name: String,
    pub(crate) name_span: Span,
    pub(crate) member: bool,
    pub(crate) receiver: Option<String>,
    pub(crate) is_new: bool,
    pub(crate) active_parameter: usize,
    argument_hints: Vec<ArgumentTypeHint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ArgumentTypeHint {
    Known(String),
    Callable,
    Unknown,
}

fn call_context(tokens: &[lexer::Token], offset: usize) -> Option<CallContext> {
    paren_call_context(tokens, offset).or_else(|| trailing_closure_call_context(tokens, offset))
}

pub(crate) fn call_site(source: &str, offset: usize) -> Option<CallContext> {
    let tokens = lexer::tokenize(source).ok()?;
    call_context(&tokens, offset)
}

fn paren_call_context(tokens: &[lexer::Token], offset: usize) -> Option<CallContext> {
    let mut parens = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.span.start >= offset {
            break;
        }
        match token.kind {
            TokenKind::Punctuation(Punctuation::LeftParen) => parens.push(index),
            TokenKind::Punctuation(Punctuation::RightParen) => {
                parens.pop();
            }
            _ => {}
        }
    }
    let open_index = parens.last().copied()?;
    let open = &tokens[open_index];
    if offset < open.span.end {
        return None;
    }

    let mut callee_index = open_index.checked_sub(1)?;
    if matches!(
        tokens[callee_index].kind,
        TokenKind::Punctuation(Punctuation::QuestionDot)
    ) {
        callee_index = callee_index.checked_sub(1)?;
    }
    if token_ends_with_angle_close(&tokens[callee_index]) {
        callee_index = skip_type_arguments(tokens, callee_index)?;
    }

    let callee = &tokens[callee_index];
    let (is_new, member, receiver) = call_receiver(tokens, callee_index);
    if !(matches!(callee.kind, TokenKind::Identifier)
        || member && matches!(callee.kind, TokenKind::Keyword(_)))
    {
        return None;
    }

    let argument_hints = argument_hints(tokens, open_index, offset);
    let active_parameter = argument_hints.len().saturating_sub(1);

    Some(CallContext {
        name: callee.text.clone(),
        name_span: callee.span,
        member,
        receiver,
        is_new,
        active_parameter,
        argument_hints,
    })
}

fn trailing_closure_call_context(tokens: &[lexer::Token], offset: usize) -> Option<CallContext> {
    let mut braces = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.span.start >= offset {
            break;
        }
        match token.kind {
            TokenKind::Punctuation(Punctuation::LeftBrace) => braces.push(index),
            TokenKind::Punctuation(Punctuation::RightBrace) => {
                braces.pop();
            }
            _ => {}
        }
    }
    let open_index = braces.last().copied()?;
    let open = &tokens[open_index];
    if open.line_break_before {
        return None;
    }
    let previous = open_index.checked_sub(1)?;
    let (callee_index, open_paren, close_paren) = if matches!(
        tokens[previous].kind,
        TokenKind::Punctuation(Punctuation::RightParen)
    ) {
        let open_paren = matching_left_paren(tokens, previous)?;
        let mut callee_index = open_paren.checked_sub(1)?;
        if matches!(
            tokens[callee_index].kind,
            TokenKind::Punctuation(Punctuation::QuestionDot)
        ) {
            callee_index = callee_index.checked_sub(1)?;
        }
        if token_ends_with_angle_close(&tokens[callee_index]) {
            callee_index = skip_type_arguments(tokens, callee_index)?;
        }
        (callee_index, Some(open_paren), Some(previous))
    } else if matches!(
        tokens[previous].kind,
        TokenKind::Identifier | TokenKind::Keyword(_)
    ) {
        (previous, None, None)
    } else {
        return None;
    };
    let callee = tokens.get(callee_index)?;
    let (is_new, member, receiver) = call_receiver(tokens, callee_index);
    if !(matches!(callee.kind, TokenKind::Identifier)
        || member && matches!(callee.kind, TokenKind::Keyword(_)))
    {
        return None;
    }
    if callee_index > 0
        && matches!(
            tokens[callee_index - 1].kind,
            TokenKind::Keyword(
                lexer::Keyword::Function
                    | lexer::Keyword::Class
                    | lexer::Keyword::Interface
                    | lexer::Keyword::Namespace
                    | lexer::Keyword::Constructor
            )
        )
    {
        return None;
    }

    let mut argument_hints = match (open_paren, close_paren) {
        (Some(open_paren), Some(close_paren)) => {
            argument_hints(tokens, open_paren, tokens[close_paren].span.start)
        }
        _ => Vec::new(),
    };
    if argument_hints
        .last()
        .is_some_and(|hint| hint == &ArgumentTypeHint::Unknown)
    {
        argument_hints.pop();
    }
    argument_hints.push(ArgumentTypeHint::Callable);
    let active_parameter = argument_hints.len().saturating_sub(1);

    Some(CallContext {
        name: callee.text.clone(),
        name_span: callee.span,
        member,
        receiver,
        is_new,
        active_parameter,
        argument_hints,
    })
}

fn call_receiver(tokens: &[lexer::Token], callee_index: usize) -> (bool, bool, Option<String>) {
    let mut before_name = callee_index.checked_sub(1);
    let is_new = before_name
        .is_some_and(|index| matches!(tokens[index].kind, TokenKind::Keyword(lexer::Keyword::New)));
    if is_new {
        before_name = before_name.and_then(|index| index.checked_sub(1));
    }
    // A trailing dot on an earlier line (such as an unfinished `u.`) belongs
    // to the previous expression, not to this call. Mirror the TS call-site
    // scanner, which stops at line breaks when reading the callee.
    let breaks_before = tokens
        .get(callee_index)
        .is_some_and(|token| token.line_break_before);
    let member = !breaks_before
        && before_name.is_some_and(|index| {
            matches!(
                tokens[index].kind,
                TokenKind::Punctuation(Punctuation::Dot | Punctuation::QuestionDot)
            )
        });
    let receiver = before_name
        .filter(|_| member)
        .and_then(|index| receiver_chain_before(tokens, index));
    (is_new, member, receiver)
}

fn receiver_chain_before(tokens: &[lexer::Token], dot_index: usize) -> Option<String> {
    let mut end = dot_index;
    let mut segments = Vec::new();
    loop {
        let index = end.checked_sub(1)?;
        let token = tokens.get(index)?;
        if !matches!(
            token.kind,
            TokenKind::Identifier
                | TokenKind::Keyword(lexer::Keyword::This | lexer::Keyword::Super)
        ) {
            break;
        }
        segments.push(token.text.clone());
        let Some(before) = index.checked_sub(1) else {
            break;
        };
        if !matches!(
            tokens[before].kind,
            TokenKind::Punctuation(Punctuation::Dot | Punctuation::QuestionDot)
        ) {
            break;
        }
        end = before;
    }
    segments.reverse();
    (!segments.is_empty()).then(|| segments.join("."))
}

fn matching_left_paren(tokens: &[lexer::Token], right_index: usize) -> Option<usize> {
    let mut depth = 0usize;
    for index in (0..=right_index).rev() {
        match tokens[index].kind {
            TokenKind::Punctuation(Punctuation::RightParen) => depth += 1,
            TokenKind::Punctuation(Punctuation::LeftParen) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn argument_hints(tokens: &[lexer::Token], open_index: usize, end: usize) -> Vec<ArgumentTypeHint> {
    let mut hints = Vec::new();
    let mut current = Vec::new();
    let mut parenthesis_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut angle_depth = 0usize;
    for token in tokens.iter().skip(open_index + 1) {
        if token.span.start >= end || matches!(token.kind, TokenKind::Eof) {
            break;
        }
        match token.kind {
            TokenKind::Punctuation(Punctuation::Comma)
                if parenthesis_depth == 0
                    && bracket_depth == 0
                    && brace_depth == 0
                    && angle_depth == 0 =>
            {
                hints.push(argument_type_hint(&current));
                current.clear();
            }
            TokenKind::Punctuation(Punctuation::LeftParen) => {
                parenthesis_depth += 1;
                current.push(token);
            }
            TokenKind::Punctuation(Punctuation::RightParen) => {
                if parenthesis_depth == 0 {
                    break;
                }
                parenthesis_depth -= 1;
                current.push(token);
            }
            TokenKind::Punctuation(Punctuation::LeftBracket) => {
                bracket_depth += 1;
                current.push(token);
            }
            TokenKind::Punctuation(Punctuation::RightBracket) => {
                bracket_depth = bracket_depth.saturating_sub(1);
                current.push(token);
            }
            TokenKind::Punctuation(Punctuation::LeftBrace) => {
                brace_depth += 1;
                current.push(token);
            }
            TokenKind::Punctuation(Punctuation::RightBrace) => {
                brace_depth = brace_depth.saturating_sub(1);
                current.push(token);
            }
            TokenKind::Punctuation(Punctuation::Less) => {
                angle_depth += 1;
                current.push(token);
            }
            TokenKind::Punctuation(Punctuation::Greater) if angle_depth > 0 => {
                angle_depth -= 1;
                current.push(token);
            }
            _ => current.push(token),
        }
    }
    hints.push(argument_type_hint(&current));
    hints
}

fn argument_type_hint(tokens: &[&lexer::Token]) -> ArgumentTypeHint {
    let Some(first) = tokens.first() else {
        return ArgumentTypeHint::Unknown;
    };
    match first.kind {
        TokenKind::String | TokenKind::Template => ArgumentTypeHint::Known("String".to_owned()),
        TokenKind::Int => ArgumentTypeHint::Known("Int".to_owned()),
        TokenKind::Float => ArgumentTypeHint::Known("Float".to_owned()),
        TokenKind::Keyword(lexer::Keyword::True | lexer::Keyword::False) => {
            ArgumentTypeHint::Known("Boolean".to_owned())
        }
        TokenKind::Keyword(lexer::Keyword::Null) => ArgumentTypeHint::Known("null".to_owned()),
        TokenKind::Keyword(lexer::Keyword::Undefined) => {
            ArgumentTypeHint::Known("undefined".to_owned())
        }
        TokenKind::Keyword(lexer::Keyword::New) => {
            tokens.get(1).map_or(ArgumentTypeHint::Unknown, |token| {
                matches!(token.kind, TokenKind::Identifier)
                    .then(|| ArgumentTypeHint::Known(token.text.clone()))
                    .unwrap_or(ArgumentTypeHint::Unknown)
            })
        }
        TokenKind::Punctuation(Punctuation::LeftBrace) => ArgumentTypeHint::Callable,
        _ => ArgumentTypeHint::Unknown,
    }
}

fn token_ends_with_angle_close(token: &lexer::Token) -> bool {
    token.text.ends_with('>') && !token.text.ends_with("=>")
}

fn skip_type_arguments(tokens: &[lexer::Token], mut index: usize) -> Option<usize> {
    let mut depth = 0usize;
    loop {
        let token = tokens.get(index)?;
        for character in token.text.chars().rev() {
            match character {
                '>' => depth += 1,
                '<' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return index.checked_sub(1);
                    }
                }
                _ => {}
            }
        }
        index = index.checked_sub(1)?;
    }
}

fn signature_accepts(signature: &Signature, parameter: usize) -> bool {
    signature.parameters.get(parameter).is_some()
        || signature
            .parameters
            .last()
            .is_some_and(|parameter| parameter.is_rest)
}

fn signature_score(signature: &Signature, call: &CallContext) -> i32 {
    let mut score = if signature_accepts(signature, call.active_parameter) {
        0
    } else {
        -1_000
    };
    for (index, hint) in call.argument_hints.iter().enumerate() {
        let parameter = signature.parameters.get(index).or_else(|| {
            signature
                .parameters
                .last()
                .filter(|parameter| parameter.is_rest)
        });
        match hint {
            ArgumentTypeHint::Unknown => {}
            ArgumentTypeHint::Callable => {
                score += if parameter.is_some_and(signature_parameter_is_callable) {
                    20
                } else {
                    -10
                };
            }
            ArgumentTypeHint::Known(actual) => {
                let Some(parameter) = parameter else {
                    score -= 20;
                    continue;
                };
                match parameter.type_name.as_deref() {
                    Some(expected) if same_type_name(expected, actual) => score += 20,
                    Some("unknown" | "Object") => {}
                    Some(_) => score -= 10,
                    None if signature_parameter_is_callable(parameter)
                        && (actual == "Function" || actual.ends_with("=>")) =>
                    {
                        score += 10;
                    }
                    None => {}
                }
            }
        }
    }
    score
}

pub(crate) fn signature_help_for_signatures(
    call: &CallContext,
    signatures: Vec<Signature>,
) -> Option<SignatureHelp> {
    if signatures.is_empty() {
        return None;
    }
    let mut active_signature = 0usize;
    let mut best_score = i32::MIN;
    for (index, signature) in signatures.iter().enumerate() {
        let score = signature_score(signature, call);
        if score > best_score {
            active_signature = index;
            best_score = score;
        }
    }
    Some(SignatureHelp {
        active_signature,
        active_parameter: call.active_parameter,
        signatures,
    })
}

fn same_type_name(expected: &str, actual: &str) -> bool {
    expected == actual
        || expected
            .rsplit('.')
            .next()
            .is_some_and(|name| name == actual)
}

fn signature_parameter_is_callable(parameter: &SignatureParameter) -> bool {
    parameter
        .label
        .split_once(':')
        .map(|(_, type_label)| type_label.trim())
        .is_some_and(|type_label| {
            type_label.contains("=>") || (type_label.starts_with('(') && type_label.contains(')'))
        })
}

fn member_matches(declaration: &Declaration, offset: usize, container: Option<&str>) -> bool {
    if let Some(container) = container {
        declaration.container.as_deref() == Some(container)
            || declaration
                .container
                .as_deref()
                .is_some_and(|candidate| candidate.ends_with(&format!(".{container}")))
    } else {
        declaration
            .container_span
            .is_some_and(|span| span.contains(offset))
    }
}

struct IndexBuilder<'source> {
    arrow_returns: Vec<(usize, String)>,
    macro_returns: Vec<(usize, String)>,
    types: &'source EditorTypes,
    member_receivers: Vec<MemberReceiver>,
    source: &'source str,
    operators: Vec<(Span, OperatorProtocol)>,
    declarations: Vec<Declaration>,
    implemented_interfaces: HashMap<usize, Vec<String>>,
    signatures: Vec<Signature>,
    quote_scopes: Vec<QuoteScopeInfo>,
    quote_syntax_spans: Vec<Span>,
    module_references: Vec<ModuleReference>,
    call_sites: Vec<CallSite>,
    match_expressions: Vec<MatchExpression>,
}

impl<'source> IndexBuilder<'source> {
    fn record_operator(&mut self, start: usize, end: usize, protocol: Option<OperatorProtocol>) {
        let Some(protocol) = protocol else { return };
        if let Some(tokens) = self
            .source
            .get(start..end)
            .and_then(|gap| lexer::tokenize(gap).ok())
        {
            let mut punctuation = tokens
                .iter()
                .filter(|token| matches!(token.kind, TokenKind::Punctuation(_)));
            if let Some(first) = punctuation.next() {
                let last = punctuation.next_back().unwrap_or(first);
                self.operators.push((
                    Span::new(start + first.span.start, start + last.span.end),
                    protocol,
                ));
            }
        }
    }
    fn visit_index_access(
        &mut self,
        expression: &Expression,
        scope: Span,
        protocols: &[OperatorProtocol],
    ) {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => {
                self.visit_index_access(inner, scope, protocols)
            }
            ExpressionKind::Index { object, index, .. } => {
                let start = object.span.end;
                if let Some(open) = self
                    .source
                    .get(start..index.span.start)
                    .and_then(|gap| lexer::tokenize(gap).ok())
                    .and_then(|tokens| {
                        tokens.into_iter().find(|token| {
                            token.kind == TokenKind::Punctuation(Punctuation::LeftBracket)
                        })
                    })
                {
                    let brackets = [
                        Span::new(start + open.span.start, start + open.span.end),
                        Span::new(expression.span.end - 1, expression.span.end),
                    ];
                    for bracket in brackets {
                        self.operators
                            .extend(protocols.iter().map(|protocol| (bracket, *protocol)));
                    }
                }
                self.visit_expression(object, scope);
                self.visit_expression(index, scope);
            }
            _ => self.visit_expression(expression, scope),
        }
    }

    fn visit_statements(&mut self, statements: &[Statement], scope: Span, namespace: Option<&str>) {
        for statement in statements {
            self.visit_statement(statement, scope, namespace);
        }
    }

    fn visit_quote_node(&mut self, node: &QuoteNode, scope: Span, quote_scope: Span) {
        self.with_quote_scope(quote_scope, |builder| match node {
            QuoteNode::SourceFile(source_file) => {
                for statement in &source_file.statements {
                    builder.visit_statement_in_quote(statement, scope, quote_scope);
                }
            }
            QuoteNode::Type(type_node) => builder.visit_type(type_node, quote_scope),
            QuoteNode::Statement(statement) => {
                builder.visit_statement_in_quote(statement, scope, quote_scope)
            }
            QuoteNode::Expression(expression) => builder.visit_expression(expression, quote_scope),
            QuoteNode::Pattern(pattern) => {
                builder.bind_pattern(pattern, quote_scope, None, None);
            }
            QuoteNode::Identifier(identifier) => {
                if !identifier.name.starts_with("__qs") {
                    builder.push_quote_declaration(
                        identifier,
                        identifier.span,
                        SymbolKind::Variable,
                        identifier.name.clone(),
                        quote_scope,
                        quote_scope,
                    );
                }
            }
            QuoteNode::Annotation(annotation) => {
                for argument in &annotation.arguments {
                    match argument {
                        AnnotationArgument::Expression(expression) => {
                            builder.visit_expression(expression, quote_scope)
                        }
                        AnnotationArgument::Type(type_node) => {
                            builder.visit_type(type_node, quote_scope)
                        }
                        AnnotationArgument::Spread(spread) => {
                            builder.visit_expression(&spread.argument, quote_scope)
                        }
                    }
                }
            }
        });
    }

    fn visit_statement_in_quote(
        &mut self,
        statement: &Statement,
        _outer_scope: Span,
        quote_scope: Span,
    ) {
        self.with_quote_scope(quote_scope, |builder| {
            builder.visit_statement(statement, quote_scope, None);
        });
    }

    fn with_quote_scope(&mut self, quote_scope: Span, visit: impl FnOnce(&mut Self)) {
        let declaration_start = self.declarations.len();
        visit(self);
        for declaration in &mut self.declarations[declaration_start..] {
            if declaration.quote_scope.is_none() {
                declaration.quote_scope = Some(quote_scope);
            }
        }
    }

    fn push_quote_declaration(
        &mut self,
        identifier: &Identifier,
        full_span: Span,
        kind: SymbolKind,
        detail: String,
        scope: Span,
        quote_scope: Span,
    ) {
        if self
            .push(
                identifier, full_span, kind, detail, scope, true, false, None, None, None,
            )
            .is_some_and(|index| self.declarations[index].quote_scope.is_none())
        {
            let index = self.declarations.len() - 1;
            self.declarations[index].quote_scope = Some(quote_scope);
        }
    }

    fn visit_statement(&mut self, statement: &Statement, scope: Span, namespace: Option<&str>) {
        match &statement.kind {
            StatementKind::Import(import) => self.visit_import(import, scope),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    self.visit_statement(declaration, scope, namespace);
                }
                ExportKind::DefaultExpression(expression) => {
                    self.visit_expression(expression, scope)
                }
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Function(function) => {
                let detail = self.signature_until(function.span, function.body.span);
                if let Some(index) = self.push(
                    &function.name,
                    function.span,
                    SymbolKind::Function,
                    detail.clone(),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                ) {
                    self.add_signature(
                        index,
                        function.name.name.clone(),
                        None,
                        false,
                        false,
                        detail,
                        function.return_type.as_ref(),
                        &function.parameters,
                    );
                }
                self.visit_function(
                    &function.type_parameters,
                    &function.parameters,
                    &function.body,
                    function.span,
                    namespace,
                );
            }
            StatementKind::Class(class) => {
                if let Some(index) = self.push(
                    &class.name,
                    class.span,
                    SymbolKind::Class,
                    format!("class {}", class.name.name),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                ) {
                    self.index_class_heritage(index, class.extends.as_ref(), &class.implements);
                    self.add_constructor_signatures(
                        index,
                        &class.name.name,
                        &class.type_parameters,
                        &class.members,
                    );
                }
                self.visit_type_parameters(&class.type_parameters, class.span);
                self.visit_class_members(&class.name.name, class.span, &class.members, namespace);
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.visit_expression(expression, scope);
                }
            }
            StatementKind::Interface(interface) => {
                let detail = self.declaration_header(interface.span);
                if let Some(index) = self.push(
                    &interface.name,
                    interface.span,
                    SymbolKind::Interface,
                    detail,
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                ) {
                    let bases = interface
                        .extends
                        .iter()
                        .filter_map(|type_node| type_name(Some(type_node)))
                        .collect::<Vec<_>>();
                    if !bases.is_empty() {
                        self.declarations[index].base_type = Some(bases.join(" & "));
                    }
                }
                self.visit_type_parameters(&interface.type_parameters, interface.span);
                self.visit_interface_members(
                    &interface.name.name,
                    interface.span,
                    &interface.members,
                );
            }
            StatementKind::TypeAlias(type_alias) => {
                if let Some(index) = self.push(
                    &type_alias.name,
                    type_alias.span,
                    SymbolKind::TypeAlias,
                    self.type_alias_detail(type_alias),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                ) {
                    self.declarations[index].alias_target = type_alias
                        .alias_type()
                        .and_then(|node| type_name(Some(node)));
                }
                self.visit_type_parameters(&type_alias.type_parameters, type_alias.span);
                if let Some(return_type) = &type_alias.return_type {
                    self.visit_type(return_type, type_alias.span);
                }
                match &type_alias.body {
                    TypeAliasBody::Alias(type_node) => {
                        self.visit_type(type_node, type_alias.span);
                    }
                    TypeAliasBody::Computation(block) => {
                        self.visit_type_computation_block(block, type_alias.span);
                    }
                }
            }
            StatementKind::Enum(enum_declaration) => {
                self.push(
                    &enum_declaration.name,
                    enum_declaration.span,
                    SymbolKind::Enum,
                    format!("enum {}", enum_declaration.name.name),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                );
                self.visit_type_parameters(
                    &enum_declaration.type_parameters,
                    enum_declaration.span,
                );
                for member in &enum_declaration.members {
                    let detail = enum_member_detail(enum_declaration, member);
                    let declaration_index = self.push(
                        &member.name,
                        member.span,
                        SymbolKind::EnumMember,
                        detail,
                        enum_declaration.span,
                        false,
                        true,
                        Some(enum_declaration.name.name.clone()),
                        Some(enum_declaration.span),
                        None,
                    );
                    if let (Some(declaration_index), Some(fields)) =
                        (declaration_index, &member.fields)
                    {
                        let parameters = fields
                            .iter()
                            .map(|field| SignatureParameter {
                                label: format!(
                                    "{}: {}",
                                    field.name.name,
                                    type_name(Some(&field.type_node))
                                        .unwrap_or_else(|| self.slice(field.type_node.span))
                                ),
                                type_name: type_name(Some(&field.type_node)),
                                optional: false,
                                is_rest: false,
                            })
                            .collect::<Vec<_>>();
                        self.signatures.push(Signature {
                            declaration_index,
                            name: member.name.name.clone(),
                            container: Some(enum_declaration.name.name.clone()),
                            member: true,
                            is_constructor: false,
                            label: format!(
                                "{}.{}({})",
                                enum_declaration.name.name,
                                member.name.name,
                                parameters
                                    .iter()
                                    .map(|parameter| parameter.label.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            return_type: enum_return_type(enum_declaration),
                            parameters,
                        });
                    }
                    if let Some(initializer) = &member.initializer {
                        self.visit_expression(initializer, scope);
                    }
                }
            }
            StatementKind::Namespace(namespace_declaration) => {
                self.visit_namespace(namespace_declaration, scope, namespace);
            }
            StatementKind::Annotation(annotation) => {
                let declaration_index = self.push(
                    &annotation.name,
                    annotation.span,
                    SymbolKind::Annotation,
                    format!("annotation {}", annotation.name.name),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                );
                if let Some(constructor) = &annotation.constructor {
                    if let Some(declaration_index) = declaration_index {
                        let parameters = constructor
                            .parameters
                            .iter()
                            .map(|parameter| self.parameter_label(parameter))
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.add_signature(
                            declaration_index,
                            annotation.name.name.clone(),
                            None,
                            false,
                            true,
                            format!("@{}({parameters})", annotation.name.name),
                            None,
                            &constructor.parameters,
                        );
                    }
                    self.visit_parameters(
                        &constructor.parameters,
                        constructor.body.span,
                        Some(annotation.name.name.as_str()),
                        Some(annotation.span),
                    );
                    self.visit_statements(
                        &constructor.body.statements,
                        constructor.body.span,
                        namespace,
                    );
                } else if let Some(declaration_index) = declaration_index {
                    self.add_signature(
                        declaration_index,
                        annotation.name.name.clone(),
                        None,
                        false,
                        true,
                        format!("@{}()", annotation.name.name),
                        None,
                        &[],
                    );
                }
            }
            StatementKind::Macro(macro_declaration) => {
                if let Some(ty) = self
                    .types
                    .get(&EditorTypeSite::Return(macro_declaration.span))
                {
                    self.macro_returns
                        .push((macro_declaration.parameter_list_end, ty.clone()));
                }
                let detail =
                    self.signature_until(macro_declaration.span, macro_declaration.body.span);
                if let Some(index) = self.push(
                    &macro_declaration.name,
                    macro_declaration.span,
                    SymbolKind::Macro,
                    detail.clone(),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                ) {
                    self.add_signature(
                        index,
                        macro_declaration.name.name.clone(),
                        None,
                        false,
                        false,
                        detail,
                        macro_declaration.return_type.as_ref(),
                        &macro_declaration.parameters,
                    );
                }
                self.visit_function(
                    &macro_declaration.type_parameters,
                    &macro_declaration.parameters,
                    &macro_declaration.body,
                    macro_declaration.span,
                    namespace,
                );
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.visit_statements(&declare_global.body, scope, namespace);
            }
            StatementKind::Variable(variable) => self.visit_variable(variable, scope, namespace),
            StatementKind::Using(using) => {
                for declaration in &using.declarations {
                    let keyword = if using.is_await {
                        "await using"
                    } else {
                        "using"
                    };
                    let resource_type = declaration
                        .type_node
                        .as_ref()
                        .and_then(|type_node| type_name(Some(type_node)))
                        .or_else(|| self.inferred_expression_type(&declaration.initializer));
                    let detail = match resource_type.as_deref() {
                        Some(type_name) => {
                            format!("{keyword} {}: {type_name}", declaration.name.name)
                        }
                        None => format!("{keyword} {}", declaration.name.name),
                    };
                    self.push(
                        &declaration.name,
                        declaration.span,
                        SymbolKind::Constant,
                        detail,
                        scope,
                        true,
                        false,
                        namespace.map(str::to_owned),
                        None,
                        resource_type,
                    );
                    self.visit_expression(&declaration.initializer, scope);
                }
            }
            StatementKind::Block(block) => {
                self.visit_statements(&block.statements, block.span, namespace);
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.visit_expression(argument, scope);
                }
            }
            StatementKind::If(if_statement) => {
                self.visit_expression(&if_statement.condition, scope);
                self.visit_statement(&if_statement.then_branch, scope, namespace);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.visit_statement(else_branch, scope, namespace);
                }
            }
            StatementKind::While(while_statement) => {
                self.visit_expression(&while_statement.condition, scope);
                self.visit_statement(&while_statement.body, scope, namespace);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.visit_statement(&do_while_statement.body, scope, namespace);
                self.visit_expression(&do_while_statement.condition, scope);
            }
            StatementKind::For(for_statement) => {
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.visit_variable(variable, for_statement.span, namespace);
                        }
                        ForInitializer::Expression(expression) => {
                            self.visit_expression(expression, scope);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.visit_expression(condition, scope);
                }
                if let Some(update) = &for_statement.update {
                    self.visit_expression(update, scope);
                }
                self.visit_statement(&for_statement.body, scope, namespace);
            }
            StatementKind::ForIn(for_in_statement) => {
                let binding_type = self
                    .inferred_expression_type(&for_in_statement.expression)
                    .map(|_| "String".to_owned());
                self.visit_for_each_binding(
                    &for_in_statement.binding,
                    for_in_statement.span,
                    namespace,
                );
                if let Some(binding_type) = binding_type {
                    self.set_for_each_binding_type(&for_in_statement.binding, &binding_type);
                }
                self.visit_expression(&for_in_statement.expression, scope);
                self.visit_statement(&for_in_statement.body, scope, namespace);
            }
            StatementKind::ForOf(for_of_statement) => {
                let binding_type = self
                    .inferred_expression_type(&for_of_statement.expression)
                    .and_then(|type_name| iterable_element_type(&type_name))
                    .and_then(|element| {
                        if for_of_statement.is_await {
                            awaited_value_type(&element)
                        } else {
                            Some(element)
                        }
                    });
                self.visit_for_each_binding(
                    &for_of_statement.binding,
                    for_of_statement.span,
                    namespace,
                );
                if let Some(binding_type) = binding_type {
                    self.set_for_each_binding_type(&for_of_statement.binding, &binding_type);
                }
                self.visit_expression(&for_of_statement.expression, scope);
                self.visit_statement(&for_of_statement.body, scope, namespace);
            }
            StatementKind::Try(try_statement) => {
                self.visit_statements(
                    &try_statement.body.statements,
                    try_statement.body.span,
                    namespace,
                );
                for clause in &try_statement.catch_clauses {
                    if let Some(parameter) = &clause.parameter {
                        self.push(
                            &parameter.name,
                            parameter.span,
                            SymbolKind::Variable,
                            format!("catch {}", parameter.name.name),
                            clause.body.span,
                            true,
                            false,
                            namespace.map(str::to_owned),
                            None,
                            type_name(parameter.type_node.as_ref()),
                        );
                        if let Some(pattern) = &parameter.pattern {
                            let catch_type = type_name(parameter.type_node.as_ref());
                            self.bind_pattern(
                                pattern,
                                clause.body.span,
                                namespace,
                                catch_type.as_deref(),
                            );
                        }
                        if let Some(guard) = &parameter.guard {
                            self.visit_expression(guard, clause.body.span);
                        }
                    }
                    self.visit_statements(&clause.body.statements, clause.body.span, namespace);
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.visit_statements(&finally_body.statements, finally_body.span, namespace);
                }
            }
            StatementKind::Expression(expression_statement) => {
                self.visit_expression(&expression_statement.expression, scope);
            }
            StatementKind::Break(_) | StatementKind::Continue(_) | StatementKind::Empty => {}
        }
    }

    fn visit_import(&mut self, import: &ImportDeclaration, scope: Span) {
        let detail = format!("import from {:?}", import.source.value);
        if let Some(identifier) = &import.default_import {
            self.push(
                identifier,
                import.span,
                SymbolKind::Module,
                detail.clone(),
                scope,
                true,
                false,
                None,
                None,
                None,
            );
            if let Some(declaration) = self
                .declarations
                .iter_mut()
                .find(|declaration| declaration.span == identifier.span)
            {
                declaration.import_source = Some(import.source.value.clone());
                declaration.imported_name = Some("default".to_owned());
                declaration.import_kind = Some(ImportKind::Default);
            }
        }
        if let Some(identifier) = &import.namespace_import {
            self.push(
                identifier,
                import.span,
                SymbolKind::Module,
                detail.clone(),
                scope,
                true,
                false,
                None,
                None,
                None,
            );
            if let Some(declaration) = self
                .declarations
                .iter_mut()
                .find(|declaration| declaration.span == identifier.span)
            {
                declaration.import_source = Some(import.source.value.clone());
                declaration.imported_name = Some("*".to_owned());
                declaration.import_kind = Some(ImportKind::Namespace);
            }
        }
        for specifier in &import.named_imports {
            let local = specifier
                .local
                .as_ref()
                .or_else(|| specifier.imported.as_identifier())
                .expect("string import names require an explicit local binding");
            self.push(
                local,
                import.span,
                SymbolKind::Module,
                format!(
                    "{} imported from {:?}",
                    module_export_name_text(&specifier.imported),
                    import.source.value
                ),
                scope,
                true,
                false,
                None,
                None,
                None,
            );
            if let Some(declaration) = self
                .declarations
                .iter_mut()
                .find(|declaration| declaration.span == local.span)
            {
                declaration.import_source = Some(import.source.value.clone());
                declaration.imported_name = Some(module_export_name_text(&specifier.imported));
                declaration.import_kind = Some(ImportKind::Named);
            }
        }
    }

    fn visit_namespace(
        &mut self,
        declaration: &NamespaceDeclaration,
        scope: Span,
        parent_namespace: Option<&str>,
    ) {
        let mut container = parent_namespace.map(str::to_owned);
        for segment in &declaration.name.segments {
            self.push(
                segment,
                declaration.span,
                SymbolKind::Namespace,
                format!("namespace {}", declaration.name.span_text(self.source)),
                scope,
                container.is_none(),
                container.is_some(),
                container.clone(),
                container.as_ref().map(|_| declaration.span),
                None,
            );
            container = Some(match container {
                Some(container) => format!("{container}.{}", segment.name),
                None => segment.name.clone(),
            });
        }
        self.visit_statements(
            &declaration.body,
            declaration.span,
            container.as_deref().or(parent_namespace),
        );
    }

    fn visit_function(
        &mut self,
        type_parameters: &[TypeParameter],
        parameters: &[Parameter],
        body: &BlockStatement,
        full_span: Span,
        namespace: Option<&str>,
    ) {
        self.visit_type_parameters(type_parameters, full_span);
        self.visit_parameters(parameters, body.span, namespace, Some(full_span));
        self.visit_statements(&body.statements, body.span, namespace);
    }

    fn visit_parameters(
        &mut self,
        parameters: &[Parameter],
        scope: Span,
        namespace: Option<&str>,
        container_span: Option<Span>,
    ) {
        for parameter in parameters {
            self.bind_binding_pattern(
                &parameter.pattern,
                scope,
                namespace,
                SymbolKind::Parameter,
                container_span,
                parameter.type_node.as_ref(),
            );
            if let Some(default_value) = &parameter.default_value {
                self.visit_expression(default_value, scope);
            }
        }
    }

    fn visit_variable(
        &mut self,
        variable: &VariableStatement,
        scope: Span,
        namespace: Option<&str>,
    ) {
        let keyword = match variable.kind {
            VariableKind::Let => "let",
            VariableKind::Const => "const",
        };
        for declaration in &variable.declarations {
            let inferred_type = declaration
                .type_node
                .as_ref()
                .and_then(|type_node| type_name(Some(type_node)))
                .or_else(|| {
                    declaration
                        .initializer
                        .as_ref()
                        .and_then(|initializer| self.inferred_expression_type(initializer))
                });
            self.bind_binding_pattern(
                &declaration.pattern,
                scope,
                namespace,
                if variable.kind == VariableKind::Const {
                    SymbolKind::Constant
                } else {
                    SymbolKind::Variable
                },
                None,
                declaration.type_node.as_ref(),
            );
            if let Some(initializer) = &declaration.initializer {
                self.visit_expression(initializer, scope);
            }
            self.set_binding_type(
                &declaration.pattern,
                inferred_type.as_deref(),
                keyword,
                declaration.type_node.is_none(),
            );
        }
    }

    fn inferred_expression_type(&self, expression: &Expression) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self
                .declarations
                .iter()
                .rev()
                .find(|declaration| {
                    declaration.lexical
                        && declaration.name == identifier.name
                        && declaration.scope.contains(expression.span.start)
                })
                .and_then(|declaration| declaration.type_name.clone()),
            ExpressionKind::Await(inner) => self
                .inferred_expression_type(inner)
                .and_then(|type_name| awaited_value_type(&type_name)),
            ExpressionKind::Parenthesized(inner) => self.inferred_expression_type(inner),
            ExpressionKind::As { type_node, .. } => type_name(Some(type_node)),
            ExpressionKind::This => self
                .declarations
                .iter()
                .rev()
                .find(|declaration| {
                    matches!(declaration.kind, SymbolKind::Class | SymbolKind::Interface)
                        && declaration.full_span.contains(expression.span.start)
                })
                .map(|declaration| declaration.name.clone()),
            ExpressionKind::Super => self
                .declarations
                .iter()
                .rev()
                .find(|declaration| {
                    matches!(declaration.kind, SymbolKind::Class | SymbolKind::Interface)
                        && declaration.full_span.contains(expression.span.start)
                })
                .and_then(|declaration| declaration.base_type.clone()),
            ExpressionKind::Member {
                object, property, ..
            } => {
                let object_type = self.inferred_expression_type(object);
                let path_type = expression_path_name(object, self.source).and_then(|path| {
                    let declaration_index =
                        self.class_declaration_index(&path, object.span.start)?;
                    self.declarations
                        .get(declaration_index)
                        .filter(|declaration| declaration.kind == SymbolKind::Class)
                        .map(|declaration| declaration.name.clone())
                });
                let is_static = path_type.is_some();
                let receiver_type = path_type.or(object_type)?;
                self.member_value_type(
                    &receiver_type,
                    &property.name,
                    is_static,
                    expression.span.start,
                    &mut HashSet::new(),
                )
                .or_else(|| {
                    std_type_member_return_type(
                        &self.declarations,
                        &receiver_type,
                        &property.name,
                        is_static,
                        expression.span.start,
                    )
                })
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                ..
            } => {
                let name = expression_path_name(callee, self.source)?;
                let arguments = type_arguments
                    .iter()
                    .map(|argument| type_name(Some(argument)))
                    .collect::<Option<Vec<_>>>()?;
                Some(render_type_path(&name, &arguments))
            }
            ExpressionKind::Call { callee, .. } => {
                if let ExpressionKind::Member {
                    object, property, ..
                } = &callee.kind
                {
                    if let Some(receiver) = expression_path_name(object, self.source) {
                        if let Some(return_type) = std_namespace_member_return_type(
                            &self.declarations,
                            &receiver,
                            &property.name,
                            expression.span.start,
                        ) {
                            return Some(return_type);
                        }
                    }
                    let object_type = self.inferred_expression_type(object);
                    let path_type = expression_path_name(object, self.source).and_then(|path| {
                        let declaration_index =
                            self.class_declaration_index(&path, object.span.start)?;
                        self.declarations
                            .get(declaration_index)
                            .filter(|declaration| declaration.kind == SymbolKind::Class)
                            .map(|declaration| declaration.name.clone())
                    });
                    let is_static = path_type.is_some();
                    let receiver_type = path_type.or(object_type);
                    if let Some(receiver_type) = receiver_type {
                        if let Some(return_type) = self.member_return_type(
                            &receiver_type,
                            &property.name,
                            is_static,
                            expression.span.start,
                            &mut HashSet::new(),
                        ) {
                            return Some(return_type);
                        }
                        if let Some(return_type) = std_type_member_return_type(
                            &self.declarations,
                            &receiver_type,
                            &property.name,
                            is_static,
                            expression.span.start,
                        ) {
                            return Some(return_type);
                        }
                    }
                }

                let name = expression_path_name(callee, self.source)?;
                let name = name.rsplit('.').next().unwrap_or(&name);
                if let Some((_, return_type)) = ast_function(name) {
                    return Some(return_type.to_owned());
                }
                if let Some(member) = self.declarations.iter().rev().find_map(|declaration| {
                    if !declaration.lexical || !declaration.scope.contains(expression.span.start) {
                        return None;
                    }
                    ast_contract_member(declaration.type_name.as_deref()?, name)
                }) {
                    return Some(member.return_type);
                }
                self.signatures
                    .iter()
                    .rev()
                    .find(|signature| signature.name == name)
                    .and_then(|signature| signature.return_type.clone())
            }
            ExpressionKind::StringLiteral(_) | ExpressionKind::Template(_) => {
                Some("String".to_owned())
            }
            ExpressionKind::IntLiteral(_) => Some("Int".to_owned()),
            ExpressionKind::Unary { operator, operand } => {
                let ty = self.inferred_expression_type(operand)?;
                match (operator, ty.as_str()) {
                    (UnaryOperator::Not, "Boolean") => Some(ty),
                    (UnaryOperator::Negate, "Int" | "Float")
                    | (UnaryOperator::BitwiseNot, "Int")
                    | (UnaryOperator::Positive, "Int" | "Float") => Some(ty),
                    _ => None,
                }
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                if tsp::operator::is_comparison_operator(*operator) {
                    return Some("Boolean".to_owned());
                }
                let left = self.inferred_expression_type(left)?;
                let right = self.inferred_expression_type(right)?;
                (left == right
                    && ((matches!(left.as_str(), "Int" | "Float")
                        && tsp::operator::is_arithmetic_operator(*operator))
                        || (left == "Int" && tsp::operator::is_bitwise_operator(*operator))
                        || (left == "String" && *operator == BinaryOperator::Add)))
                    .then_some(left)
            }
            ExpressionKind::FloatLiteral(_) => Some("Float".to_owned()),
            ExpressionKind::BooleanLiteral(_) => Some("Boolean".to_owned()),
            ExpressionKind::NullLiteral => Some("null".to_owned()),
            ExpressionKind::UndefinedLiteral => Some("undefined".to_owned()),
            ExpressionKind::ArrayLiteral(elements) => {
                let types = elements
                    .iter()
                    .map(|element| match element {
                        ArrayElement::Expression(expression) => {
                            self.inferred_expression_type(expression)
                        }
                        ArrayElement::Spread(SpreadElement { argument, .. }) => {
                            iterable_element_type(&self.inferred_expression_type(argument)?)
                        }
                        ArrayElement::Hole => Some("undefined".to_owned()),
                    })
                    .collect::<Option<Vec<_>>>()?;
                let element = inferred_union(types)?;
                Some(format!("Array<{element}>"))
            }
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let first = self.inferred_expression_type(when_true)?;
                (self.inferred_expression_type(when_false)? == first).then_some(first)
            }
            ExpressionKind::Match(expression) => {
                let mut results = expression.arms.iter().map(|arm| match &arm.body {
                    MatchArmBody::Expression(value) => self.inferred_expression_type(value),
                    MatchArmBody::Block(_) => None,
                });
                let first = results.next()??;
                results
                    .all(|ty| ty.as_ref() == Some(&first))
                    .then_some(first)
            }
            _ => None,
        }
    }

    fn member_return_type(
        &self,
        receiver_type: &str,
        member_name: &str,
        is_static: bool,
        offset: usize,
        seen: &mut HashSet<String>,
    ) -> Option<String> {
        let receiver_type = normalize_std_type_text(receiver_type);
        let receiver_name = TypeReference::parse(&receiver_type)
            .map(|reference| reference.name)
            .unwrap_or_else(|| receiver_type.clone());
        let simple_name = receiver_name.rsplit('.').next().unwrap_or(&receiver_name);
        let declaration_index = self.class_declaration_index(simple_name, offset)?;
        let key = format!("{declaration_index}:{member_name}:{is_static}");
        if !seen.insert(key) {
            return None;
        }

        if let Some(signature) = self.signatures.iter().rev().find(|signature| {
            signature.member
                && signature.name == member_name
                && signature.container.as_deref() == Some(simple_name)
                && self
                    .declarations
                    .get(signature.declaration_index)
                    .is_some_and(|declaration| declaration.is_static == is_static)
        }) {
            if let Some(return_type) = &signature.return_type {
                return Some(self.substitute_member_type_text(
                    return_type,
                    declaration_index,
                    &receiver_type,
                ));
            }
        }

        let declaration = self.declarations.get(declaration_index)?;
        let base_type = declaration.base_type.as_deref()?;
        let base_type =
            self.substitute_member_type_text(base_type, declaration_index, &receiver_type);
        for base in split_top_level_types(&base_type, '&') {
            if let Some(return_type) =
                self.member_return_type(&base, member_name, is_static, offset, seen)
            {
                return Some(return_type);
            }
        }
        None
    }

    fn member_value_type(
        &self,
        receiver_type: &str,
        member_name: &str,
        is_static: bool,
        offset: usize,
        seen: &mut HashSet<String>,
    ) -> Option<String> {
        let receiver_type = normalize_std_type_text(receiver_type);
        let receiver_name = TypeReference::parse(&receiver_type)
            .map(|reference| reference.name)
            .unwrap_or_else(|| receiver_type.clone());
        let simple_name = receiver_name.rsplit('.').next().unwrap_or(&receiver_name);
        let declaration_index = self.class_declaration_index(simple_name, offset)?;
        if !seen.insert(format!("{declaration_index}:{member_name}:{is_static}")) {
            return None;
        }

        if let Some((member_index, declaration)) =
            self.declarations
                .iter()
                .enumerate()
                .find(|(_, declaration)| {
                    declaration.member
                        && declaration.container.as_deref() == Some(simple_name)
                        && declaration.name == member_name
                        && declaration.is_static == is_static
                })
        {
            if let Some(type_name) = &declaration.type_name {
                return Some(self.substitute_member_type_text(
                    type_name,
                    declaration_index,
                    &receiver_type,
                ));
            }
            if let Some(signature) = self
                .signatures
                .iter()
                .rev()
                .find(|signature| signature.declaration_index == member_index)
            {
                if let Some(return_type) = &signature.return_type {
                    return Some(self.substitute_member_type_text(
                        return_type,
                        declaration_index,
                        &receiver_type,
                    ));
                }
            }
        }

        let declaration = self.declarations.get(declaration_index)?;
        let base_type = declaration.base_type.as_deref()?;
        let base_type =
            self.substitute_member_type_text(base_type, declaration_index, &receiver_type);
        split_top_level_types(&base_type, '&')
            .into_iter()
            .find_map(|base| self.member_value_type(&base, member_name, is_static, offset, seen))
    }

    fn substitute_member_type_text(
        &self,
        text: &str,
        owner_index: usize,
        receiver_type: &str,
    ) -> String {
        let normalized = normalize_std_type_text(receiver_type);
        let mut substitutions = HashMap::new();
        let this_type = match TypeReference::parse(&normalized) {
            Some(reference) => {
                let Some(owner) = self.declarations.get(owner_index) else {
                    return text.to_owned();
                };
                let mut parameters = self
                    .declarations
                    .iter()
                    .filter(|candidate| {
                        candidate.kind == SymbolKind::TypeParameter
                            && candidate.scope == owner.full_span
                    })
                    .collect::<Vec<_>>();
                parameters.sort_by_key(|parameter| parameter.span.start);
                for (parameter, argument) in parameters.into_iter().zip(reference.arguments.iter())
                {
                    substitutions.insert(parameter.name.clone(), argument.render());
                }
                reference.render()
            }
            None => normalized,
        };
        substitutions.insert("this".to_owned(), this_type);
        substitute_type_parameters(text, &substitutions)
    }

    fn class_declaration_index(&self, name: &str, offset: usize) -> Option<usize> {
        let name = name.rsplit('.').next().unwrap_or(name);
        self.declarations
            .iter()
            .enumerate()
            .rev()
            .find(|(_, declaration)| {
                declaration.kind == SymbolKind::Class
                    && declaration.lexical
                    && declaration.name == name
                    && declaration.scope.contains(offset)
            })
            .map(|(index, _)| index)
    }

    fn set_binding_type(
        &mut self,
        pattern: &BindingPattern,
        fallback: Option<&str>,
        keyword: &str,
        infer: bool,
    ) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                let Some(type_name) = self
                    .types
                    .get(&EditorTypeSite::Binding(identifier.span))
                    .map(String::as_str)
                    .filter(|ty| infer && (*ty != "unknown" || fallback.is_none()))
                    .or(fallback)
                else {
                    return;
                };
                if let Some(index) = self.declarations.iter().rposition(|candidate| {
                    candidate.span == identifier.span
                        && candidate.name == identifier.name
                        && candidate.lexical
                }) {
                    self.declarations[index].type_name = Some(type_name.to_owned());
                    self.declarations[index].detail =
                        format!("{keyword} {}: {type_name}", identifier.name);
                }
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.set_binding_type(pattern, None, keyword, true);
                        }
                        ArrayBindingElement::Rest(rest) => {
                            self.set_binding_type(&rest.pattern, None, keyword, true);
                        }
                        ArrayBindingElement::Hole(_) => {}
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_signature(
        &mut self,
        declaration_index: usize,
        name: String,
        container: Option<String>,
        member: bool,
        is_constructor: bool,
        mut label: String,
        return_type: Option<&TypeNode>,
        parameters: &[Parameter],
    ) {
        let mut result = return_type.map(|type_node| self.slice(type_node.span));
        let declaration = &mut self.declarations[declaration_index];
        if result.is_none() && !is_constructor {
            if let Some(inferred) = self
                .types
                .get(&EditorTypeSite::Return(declaration.full_span))
            {
                label.push_str(": ");
                label.push_str(inferred);
                declaration.detail.clone_from(&label);
                result = Some(inferred.clone());
            }
        }
        let parameters = if declaration.kind == SymbolKind::Macro {
            let explicit = parameters.get(1..).unwrap_or_default();
            let labels = explicit
                .iter()
                .map(|parameter| self.parameter_label(parameter))
                .collect::<Vec<_>>();
            label = format!("@{name}({})", labels.join(", "));
            explicit
        } else {
            parameters
        };
        self.signatures.push(Signature {
            declaration_index,
            name,
            container,
            member,
            is_constructor,
            label,
            return_type: result,
            parameters: parameters
                .iter()
                .map(|parameter| self.signature_parameter(parameter))
                .collect(),
        });
    }

    fn add_constructor_signatures(
        &mut self,
        class_index: usize,
        class_name: &str,
        _type_parameters: &[TypeParameter],
        members: &[ClassMember],
    ) {
        let constructors = members
            .iter()
            .filter_map(|member| match &member.kind {
                ClassMemberKind::Constructor(constructor) => Some(constructor),
                _ => None,
            })
            .collect::<Vec<_>>();
        if constructors.is_empty() {
            self.add_signature(
                class_index,
                class_name.to_owned(),
                Some(class_name.to_owned()),
                true,
                true,
                format!("new {class_name}()"),
                None,
                &[],
            );
            return;
        }
        for constructor in constructors {
            let parameters = constructor
                .parameters
                .iter()
                .map(|parameter| self.parameter_label(parameter))
                .collect::<Vec<_>>()
                .join(", ");
            self.add_signature(
                class_index,
                class_name.to_owned(),
                Some(class_name.to_owned()),
                true,
                true,
                format!("new {class_name}({parameters})"),
                None,
                &constructor.parameters,
            );
        }
    }

    fn signature_parameter(&self, parameter: &Parameter) -> SignatureParameter {
        SignatureParameter {
            label: self.parameter_label(parameter),
            type_name: type_name(parameter.type_node.as_ref()),
            optional: parameter.optional,
            is_rest: parameter.is_rest,
        }
    }

    fn parameter_label(&self, parameter: &Parameter) -> String {
        self.slice(parameter.span)
    }

    fn bind_binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        scope: Span,
        namespace: Option<&str>,
        kind: SymbolKind,
        container_span: Option<Span>,
        type_node: Option<&TypeNode>,
    ) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                let inferred = self.types.get(&EditorTypeSite::Binding(identifier.span));
                let ty = type_name(type_node).or_else(|| inferred.cloned());
                let detail = match inferred
                    .filter(|_| kind == SymbolKind::Parameter && type_node.is_none())
                {
                    Some(ty) => format!("{} {}: {ty}", kind.label(), identifier.name),
                    None => format!("{} {}", kind.label(), identifier.name),
                };
                self.push(
                    identifier,
                    identifier.span,
                    kind,
                    detail,
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    container_span,
                    ty,
                );
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            self.bind_binding_pattern(
                                pattern,
                                scope,
                                namespace,
                                kind,
                                container_span,
                                type_node,
                            );
                            if let Some(default_value) = default_value {
                                self.visit_expression(default_value, scope);
                            }
                        }
                        ArrayBindingElement::Rest(rest) => self.bind_binding_pattern(
                            &rest.pattern,
                            scope,
                            namespace,
                            kind,
                            container_span,
                            type_node,
                        ),
                        ArrayBindingElement::Hole(_) => {}
                    }
                }
            }
        }
    }

    fn visit_for_each_binding(
        &mut self,
        binding: &ForEachBinding,
        scope: Span,
        namespace: Option<&str>,
    ) {
        match binding {
            ForEachBinding::Variable(variable) => self.visit_variable(variable, scope, namespace),
            ForEachBinding::Expression(expression) => self.visit_expression(expression, scope),
        }
    }

    fn set_for_each_binding_type(&mut self, binding: &ForEachBinding, type_name: &str) {
        let ForEachBinding::Variable(variable) = binding else {
            return;
        };
        let keyword = match variable.kind {
            VariableKind::Let => "let",
            VariableKind::Const => "const",
        };
        for declaration in &variable.declarations {
            self.set_binding_type(&declaration.pattern, Some(type_name), keyword, false);
        }
    }

    fn index_class_heritage(
        &mut self,
        index: usize,
        extends: Option<&ClassHeritage>,
        implements: &[TypeNode],
    ) {
        self.declarations[index].base_type = class_heritage_type_name(extends, self.source);
        if !implements.is_empty() {
            self.implemented_interfaces.insert(
                index,
                implements
                    .iter()
                    .filter_map(|node| type_name(Some(node)))
                    .collect(),
            );
        }
    }

    fn visit_class_members(
        &mut self,
        class_name: &str,
        class_span: Span,
        members: &[ClassMember],
        namespace: Option<&str>,
    ) {
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.push_member_name(
                        &field.name,
                        field.span,
                        SymbolKind::Field,
                        format!("field {}", member_name_text(&field.name, self.source)),
                        class_name,
                        class_span,
                        type_name(field.type_node.as_ref()).or_else(|| {
                            field.initializer.as_ref().and_then(|initializer| {
                                expression_type_name(initializer, self.source)
                            })
                        }),
                        field.modifiers.access,
                        field.modifiers.is_static,
                    );
                    self.visit_member_name(&field.name, class_span);
                    if let Some(initializer) = &field.initializer {
                        self.visit_expression(initializer, class_span);
                    }
                }
                ClassMemberKind::Method(method) => {
                    let detail = self.signature_until(method.span, method.body.span);
                    if let Some(index) = self.push_member_name(
                        &method.name,
                        method.span,
                        SymbolKind::Method,
                        detail.clone(),
                        class_name,
                        class_span,
                        type_name(method.return_type.as_ref()),
                        method.modifiers.access,
                        method.modifiers.is_static,
                    ) {
                        self.add_signature(
                            index,
                            member_name_text(&method.name, self.source),
                            Some(class_name.to_owned()),
                            true,
                            false,
                            detail,
                            method.return_type.as_ref(),
                            &method.parameters,
                        );
                    }
                    self.visit_member_name(&method.name, class_span);
                    self.visit_type_parameters(&method.type_parameters, method.span);
                    self.visit_parameters(
                        &method.parameters,
                        method.body.span,
                        namespace,
                        Some(method.span),
                    );
                    self.visit_statements(&method.body.statements, method.body.span, namespace);
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    self.push_member_name(
                        &accessor.name,
                        accessor.span,
                        SymbolKind::Property,
                        format!(
                            "{} {}",
                            if matches!(member.kind, ClassMemberKind::Getter(_)) {
                                "getter"
                            } else {
                                "setter"
                            },
                            member_name_text(&accessor.name, self.source)
                        ),
                        class_name,
                        class_span,
                        type_name(accessor.return_type.as_ref()),
                        accessor.modifiers.access,
                        accessor.modifiers.is_static,
                    );
                    self.visit_member_name(&accessor.name, class_span);
                    let body_span = accessor
                        .body
                        .as_ref()
                        .map(|body| body.span)
                        .unwrap_or(accessor.span);
                    self.visit_parameters(
                        &accessor.parameters,
                        body_span,
                        namespace,
                        Some(accessor.span),
                    );
                    if let Some(body) = &accessor.body {
                        self.visit_statements(&body.statements, body.span, namespace);
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    let detail = format!(
                        "new {}({})",
                        class_name,
                        constructor
                            .parameters
                            .iter()
                            .map(|parameter| self.parameter_label(parameter))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    self.declarations.push(Declaration {
                        name: "constructor".to_owned(),
                        span: constructor_name_span(
                            self.source,
                            constructor.span.start,
                            constructor.body.span.start,
                        ),
                        full_span: constructor.span,
                        kind: SymbolKind::Constructor,
                        detail: detail.clone(),
                        scope: class_span,
                        lexical: false,
                        member: true,
                        container: Some(class_name.to_owned()),
                        container_span: Some(class_span),
                        type_name: None,
                        import_source: None,
                        imported_name: None,
                        import_kind: None,
                        access: constructor.modifiers.access,
                        is_static: false,
                        base_type: None,
                        alias_target: None,
                        quote_scope: None,
                    });
                    self.visit_type_parameters(&constructor.type_parameters, constructor.span);
                    self.visit_parameters(
                        &constructor.parameters,
                        constructor.body.span,
                        namespace,
                        Some(constructor.span),
                    );
                    self.visit_statements(
                        &constructor.body.statements,
                        constructor.body.span,
                        namespace,
                    );
                }
                ClassMemberKind::IndexSignature(signature) => {
                    self.declarations.push(Declaration {
                        name: format!("[{}]", signature.parameter_name.name),
                        span: signature.parameter_name.span,
                        full_span: signature.span,
                        kind: SymbolKind::Property,
                        detail: format!(
                            "index signature [{}: {}]",
                            signature.parameter_name.name,
                            self.slice(signature.parameter_type.span)
                        ),
                        scope: class_span,
                        lexical: false,
                        member: true,
                        container: Some(class_name.to_owned()),
                        container_span: Some(class_span),
                        type_name: type_name(Some(&signature.type_node)),
                        import_source: None,
                        imported_name: None,
                        import_kind: None,
                        access: None,
                        is_static: false,
                        base_type: None,
                        alias_target: None,
                        quote_scope: None,
                    });
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.visit_statements(&block.body.statements, block.body.span, namespace);
                }
            }
        }
    }

    fn visit_interface_members(
        &mut self,
        interface_name: &str,
        interface_span: Span,
        members: &[InterfaceMember],
    ) {
        for member in members {
            match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    self.push_member_name(
                        &field.name,
                        field.span,
                        SymbolKind::Field,
                        format!("field {}", member_name_text(&field.name, self.source)),
                        interface_name,
                        interface_span,
                        type_name(Some(&field.type_node)),
                        field.modifiers.access,
                        field.modifiers.is_static,
                    );
                    self.visit_member_name(&field.name, interface_span);
                }
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => {
                    let detail = if let Some(body) = &method.body {
                        self.signature_until(method.span, body.span)
                    } else {
                        self.slice(method.span)
                    };
                    if let Some(index) = self.push_member_name(
                        &method.name,
                        method.span,
                        SymbolKind::Method,
                        detail.clone(),
                        interface_name,
                        interface_span,
                        type_name(method.return_type.as_ref()),
                        None,
                        false,
                    ) {
                        self.add_signature(
                            index,
                            member_name_text(&method.name, self.source),
                            Some(interface_name.to_owned()),
                            true,
                            false,
                            detail,
                            method.return_type.as_ref(),
                            &method.parameters,
                        );
                    }
                    self.visit_member_name(&method.name, interface_span);
                    self.visit_type_parameters(&method.type_parameters, method.span);
                    let body_span = method
                        .body
                        .as_ref()
                        .map(|body| body.span)
                        .unwrap_or(method.span);
                    self.visit_parameters(&method.parameters, body_span, None, Some(method.span));
                    if let Some(body) = &method.body {
                        self.visit_statements(&body.statements, body.span, None);
                    }
                }
                InterfaceMemberKind::IndexSignature(signature) => {
                    self.declarations.push(Declaration {
                        name: format!("[{}]", signature.parameter_name.name),
                        span: signature.parameter_name.span,
                        full_span: signature.span,
                        kind: SymbolKind::Property,
                        detail: format!(
                            "index signature [{}: {}]",
                            signature.parameter_name.name,
                            self.slice(signature.parameter_type.span)
                        ),
                        scope: interface_span,
                        lexical: false,
                        member: true,
                        container: Some(interface_name.to_owned()),
                        container_span: Some(interface_span),
                        type_name: type_name(Some(&signature.type_node)),
                        import_source: None,
                        imported_name: None,
                        import_kind: None,
                        access: None,
                        is_static: false,
                        base_type: None,
                        alias_target: None,
                        quote_scope: None,
                    });
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    let is_construction =
                        matches!(member.kind, InterfaceMemberKind::ConstructSignature(_));
                    let name = if is_construction { "new" } else { "call" };
                    let detail = self.slice(member.span);
                    self.declarations.push(Declaration {
                        name: name.to_owned(),
                        span: member.span,
                        full_span: member.span,
                        kind: SymbolKind::Method,
                        detail: detail.clone(),
                        scope: interface_span,
                        lexical: false,
                        member: true,
                        container: Some(interface_name.to_owned()),
                        container_span: Some(interface_span),
                        type_name: None,
                        import_source: None,
                        imported_name: None,
                        import_kind: None,
                        access: None,
                        is_static: is_construction,
                        base_type: None,
                        alias_target: None,
                        quote_scope: None,
                    });
                    let index = self.declarations.len() - 1;
                    self.add_signature(
                        index,
                        name.to_owned(),
                        Some(interface_name.to_owned()),
                        true,
                        is_construction,
                        detail,
                        Some(&signature.return_type),
                        &signature.parameters,
                    );
                    self.visit_type_parameters(&signature.type_parameters, member.span);
                    self.visit_parameters(
                        &signature.parameters,
                        member.span,
                        None,
                        Some(member.span),
                    );
                }
            }
        }
    }

    fn visit_type_computation_block(&mut self, block: &TypeComputationBlock, scope: Span) {
        for statement in &block.statements {
            match statement {
                TypeComputationStatement::TypeAlias(alias) => {
                    if let Some(return_type) = &alias.return_type {
                        self.visit_type(return_type, alias.span);
                    }
                    if let Some(type_node) = alias.alias_type() {
                        self.visit_type(type_node, alias.span);
                    }
                }
                TypeComputationStatement::Return(return_type) => {
                    self.visit_type(&return_type.type_node, scope);
                }
                TypeComputationStatement::If(if_statement) => {
                    self.visit_type(&if_statement.condition, scope);
                    self.visit_type_computation_block(&if_statement.then_branch, scope);
                    if let Some(else_branch) = &if_statement.else_branch {
                        self.visit_type_computation_statement(else_branch, scope);
                    }
                }
                TypeComputationStatement::Block(block) => {
                    self.visit_type_computation_block(block, scope);
                }
            }
        }
    }

    fn visit_type_computation_statement(
        &mut self,
        statement: &TypeComputationStatement,
        scope: Span,
    ) {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => {
                if let Some(return_type) = &alias.return_type {
                    self.visit_type(return_type, alias.span);
                }
                if let Some(type_node) = alias.alias_type() {
                    self.visit_type(type_node, alias.span);
                }
            }
            TypeComputationStatement::Return(return_type) => {
                self.visit_type(&return_type.type_node, scope);
            }
            TypeComputationStatement::If(if_statement) => {
                self.visit_type(&if_statement.condition, scope);
                self.visit_type_computation_block(&if_statement.then_branch, scope);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.visit_type_computation_statement(else_branch, scope);
                }
            }
            TypeComputationStatement::Block(block) => {
                self.visit_type_computation_block(block, scope);
            }
        }
    }

    fn visit_type_parameters(&mut self, parameters: &[TypeParameter], scope: Span) {
        for parameter in parameters {
            self.push(
                &parameter.name,
                parameter.span,
                SymbolKind::TypeParameter,
                format!("type parameter {}", self.slice(parameter.span)),
                scope,
                true,
                false,
                None,
                None,
                type_name(parameter.constraint.as_ref()),
            );
            if let Some(constraint) = &parameter.constraint {
                self.visit_type(constraint, scope);
            }
            if let Some(default) = &parameter.default {
                self.visit_type(default, scope);
            }
        }
    }

    fn visit_type(&mut self, type_node: &TypeNode, scope: Span) {
        match &type_node.kind {
            TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
                for argument in arguments {
                    self.visit_type(argument, scope);
                }
            }
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.visit_type(inner, scope),
            TypeNodeKind::Infer { name, constraint } => {
                self.push(
                    name,
                    type_node.span,
                    SymbolKind::TypeParameter,
                    format!("infer {}", name.name),
                    scope,
                    true,
                    false,
                    None,
                    None,
                    None,
                );
                if let Some(constraint) = constraint {
                    self.visit_type(constraint, scope);
                }
            }
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.visit_type(object_type, scope);
                self.visit_type(index_type, scope);
            }
            TypeNodeKind::Tuple(elements)
            | TypeNodeKind::Union(elements)
            | TypeNodeKind::Intersection(elements) => {
                for element in elements {
                    self.visit_type(element, scope);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.visit_type(type_node, scope),
            TypeNodeKind::Function(function) => {
                self.visit_type_parameters(&function.type_parameters, type_node.span);
                for parameter in &function.parameters {
                    if let Some(name) = &parameter.name {
                        self.push(
                            name,
                            parameter.span,
                            SymbolKind::Parameter,
                            format!("parameter {}", name.name),
                            type_node.span,
                            true,
                            false,
                            None,
                            None,
                            type_name(Some(&parameter.type_node)),
                        );
                    }
                    self.visit_type(&parameter.type_node, type_node.span);
                }
                self.visit_type(&function.type_node, type_node.span);
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.visit_type(check_type, scope);
                self.visit_type(extends_type, type_node.span);
                self.visit_type(true_type, type_node.span);
                self.visit_type(false_type, type_node.span);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.visit_type(left, scope);
                self.visit_type(right, scope);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    match &member.kind {
                        TypeMemberKind::Property(property) => {
                            self.push_type_member_name(
                                &property.name,
                                member.span,
                                type_node.span,
                                type_name(Some(&property.type_node)),
                            );
                            self.visit_type(&property.type_node, type_node.span);
                        }
                        TypeMemberKind::Method(method)
                        | TypeMemberKind::Getter(method)
                        | TypeMemberKind::Setter(method) => {
                            self.push_type_member_name(
                                &method.name,
                                member.span,
                                type_node.span,
                                type_name(method.return_type.as_ref()),
                            );
                            self.visit_type_parameters(&method.type_parameters, member.span);
                            for parameter in &method.parameters {
                                self.visit_type(&parameter.type_node, member.span);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.visit_type(return_type, member.span);
                            }
                        }
                        TypeMemberKind::IndexSignature(signature) => {
                            self.visit_type(&signature.parameter_type, type_node.span);
                            self.visit_type(&signature.type_node, type_node.span);
                        }
                        TypeMemberKind::CallSignature(function)
                        | TypeMemberKind::ConstructSignature(function) => {
                            self.visit_type_parameters(&function.type_parameters, member.span);
                            for parameter in &function.parameters {
                                self.visit_type(&parameter.type_node, member.span);
                            }
                            self.visit_type(&function.type_node, member.span);
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.push(
                    &mapped.type_parameter,
                    mapped.type_parameter.span,
                    SymbolKind::TypeParameter,
                    format!("type parameter {}", mapped.type_parameter.name),
                    type_node.span,
                    true,
                    false,
                    None,
                    None,
                    None,
                );
                self.visit_type(&mapped.constraint, type_node.span);
                if let Some(name_type) = &mapped.name_type {
                    self.visit_type(name_type, type_node.span);
                }
                self.visit_type(&mapped.value_type, type_node.span);
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.visit_type(type_node, scope);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.visit_type(&match_expression.subject, scope);
                for arm in &match_expression.arms {
                    self.visit_type(&arm.pattern, match_expression.span);
                    if let Some(guard) = &arm.guard {
                        self.visit_type(guard, match_expression.span);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => {
                            self.visit_type(type_node, match_expression.span)
                        }
                        TypeMatchArmBody::Block(block) => {
                            for statement in &block.statements {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. }
                                    | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                        self.visit_type(type_node, match_expression.span)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            TypeNodeKind::TypeQuery(query) => {
                if let TypeQueryOperand::Import(source) = &query.operand {
                    self.module_references.push(ModuleReference {
                        span: string_literal_content_span(source.span),
                        source: source.value.clone(),
                        is_type_only: true,
                        is_dynamic: true,
                    });
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
        }
    }

    fn visit_expression(&mut self, expression: &Expression, scope: Span) {
        match &expression.kind {
            ExpressionKind::Identifier(_)
            | ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.visit_expression(expression, scope)
                        }
                        ArrayElement::Spread(spread) => {
                            self.visit_expression(&spread.argument, scope)
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) | ExpressionKind::Await(inner) => {
                self.visit_expression(inner, scope)
            }
            ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                let start = if *prefix {
                    expression.span.start
                } else {
                    expression.span.end - 2
                };
                let protocol = match operator {
                    UpdateOperator::Increment => OperatorProtocol::Addition,
                    UpdateOperator::Decrement => OperatorProtocol::Subtraction,
                };
                self.operators.push((Span::new(start, start + 2), protocol));
                self.visit_index_access(
                    operand,
                    scope,
                    &[
                        OperatorProtocol::IndexReadable,
                        OperatorProtocol::IndexWritable,
                    ],
                );
            }
            ExpressionKind::Unary { operator, operand } => {
                self.operators.push((
                    Span::new(expression.span.start, expression.span.start + 1),
                    tsp::operator::unary_protocol(*operator),
                ));
                self.visit_expression(operand, scope);
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                self.record_operator(
                    left.span.end,
                    right.span.start,
                    tsp::operator::binary_protocol(*operator),
                );
                self.visit_expression(left, scope);
                self.visit_expression(right, scope);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.visit_expression(value, scope);
                self.visit_type(type_node, scope);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.visit_expression(condition, scope);
                self.visit_expression(when_true, scope);
                self.visit_expression(when_false, scope);
            }
            ExpressionKind::Assignment {
                operator,
                target,
                value,
            } => {
                self.record_operator(
                    target.span.end,
                    value.span.start,
                    tsp::operator::assignment_protocol(*operator),
                );
                let access: &[OperatorProtocol] = if *operator == AssignmentOperator::Assign {
                    &[OperatorProtocol::IndexWritable]
                } else {
                    &[
                        OperatorProtocol::IndexReadable,
                        OperatorProtocol::IndexWritable,
                    ]
                };
                self.visit_index_access(target, scope, access);
                self.visit_expression(value, scope);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                ..
            }
            | ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.visit_expression(callee, scope);
                for type_argument in type_arguments {
                    self.visit_type(type_argument, scope);
                }
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => {
                            self.visit_expression(expression, scope)
                        }
                        CallArgument::Spread(spread) => {
                            self.visit_expression(&spread.argument, scope)
                        }
                    }
                }
                if let Some(closure) = trailing_closure {
                    self.visit_arrow(closure, scope);
                }
                let is_new = matches!(expression.kind, ExpressionKind::New { .. });
                let (callee_span, member) = call_callee_site(callee);
                let mut argument_sites = arguments
                    .iter()
                    .enumerate()
                    .map(|(index, argument)| match argument {
                        CallArgument::Expression(expression) => CallArgumentSite {
                            span: expression.span,
                            index,
                            is_spread: false,
                            is_trailing_closure: false,
                        },
                        CallArgument::Spread(spread) => CallArgumentSite {
                            span: spread.span,
                            index,
                            is_spread: true,
                            is_trailing_closure: false,
                        },
                    })
                    .collect::<Vec<_>>();
                if let Some(closure) = trailing_closure {
                    argument_sites.push(CallArgumentSite {
                        span: closure.span,
                        index: arguments.len(),
                        is_spread: false,
                        is_trailing_closure: true,
                    });
                }
                self.call_sites.push(CallSite {
                    span: expression.span,
                    callee_span,
                    member,
                    is_new,
                    arguments: argument_sites,
                });
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                let mut root = object.as_ref();
                while let ExpressionKind::Member { object, .. } = &root.kind {
                    root = object;
                }
                let is_path = matches!(
                    root.kind,
                    ExpressionKind::Identifier(_) | ExpressionKind::This | ExpressionKind::Super
                );
                let checked = self
                    .types
                    .get(&EditorTypeSite::Receiver(object.span))
                    .cloned();
                let inferred = checked
                    .clone()
                    .or_else(|| self.inferred_expression_type(object));
                if !is_path || checked.is_some() {
                    self.member_receivers.push(MemberReceiver {
                        property: property.span,
                        expression: object.span,
                        type_name: inferred,
                        is_path,
                    });
                }
                self.visit_expression(object, scope);
            }
            ExpressionKind::Index { .. } => {
                self.visit_index_access(expression, scope, &[OperatorProtocol::IndexReadable])
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.visit_expression(argument, scope);
                }
            }
            ExpressionKind::Arrow(arrow) => self.visit_arrow(arrow, scope),
            ExpressionKind::Function(function) => {
                self.visit_function(
                    &function.type_parameters,
                    &function.parameters,
                    &function.body,
                    function.span,
                    None,
                );
            }
            ExpressionKind::Class(class) => {
                let class_index = if let Some(name) = &class.name {
                    self.push(
                        name,
                        class.span,
                        SymbolKind::Class,
                        format!("class {}", name.name),
                        class.span,
                        true,
                        false,
                        None,
                        None,
                        None,
                    )
                } else {
                    None
                };
                if let Some(index) = class_index {
                    if let Some(name) = &class.name {
                        self.index_class_heritage(index, class.extends.as_ref(), &class.implements);
                        self.add_constructor_signatures(
                            index,
                            &name.name,
                            &class.type_parameters,
                            &class.members,
                        );
                    }
                }
                self.visit_type_parameters(&class.type_parameters, class.span);
                let class_name = class
                    .name
                    .as_ref()
                    .map(|name| name.name.as_str())
                    .unwrap_or("class");
                self.visit_class_members(class_name, class.span, &class.members, None);
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.visit_expression(expression, scope);
                }
            }
            ExpressionKind::Import(import) => {
                if let ExpressionKind::StringLiteral(string) = &import.argument.kind {
                    self.module_references.push(ModuleReference {
                        span: string_literal_content_span(string.span),
                        source: string.value.clone(),
                        is_type_only: false,
                        is_dynamic: true,
                    });
                }
                self.visit_expression(&import.argument, scope);
            }
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                self.visit_expression(inner, scope);
                self.visit_type(type_node, scope);
            }
            ExpressionKind::Match(match_expression) => {
                self.match_expressions.push((**match_expression).clone());
                self.visit_expression(&match_expression.subject, scope);
                let subject_type = self.inferred_expression_type(&match_expression.subject);
                for arm in &match_expression.arms {
                    self.bind_pattern(&arm.pattern, arm.span, None, subject_type.as_deref());
                    if let Some(guard) = &arm.guard {
                        self.visit_expression(guard, arm.span);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.visit_expression(expression, arm.span)
                        }
                        MatchArmBody::Block(block) => {
                            self.visit_statements(&block.statements, block.span, None)
                        }
                    }
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.visit_expression(expression, scope);
                }
            }
            ExpressionKind::Quote(quote) => {
                let quote_scope = quote.body.span;
                let mut interpolations = Vec::new();
                for item in &quote.body.items {
                    match item {
                        QuoteItem::Syntax(syntax) => {
                            self.quote_syntax_spans.push(syntax.span);
                        }
                        QuoteItem::Interpolation(interpolation) => {
                            interpolations.push(interpolation.span);
                            self.visit_expression(&interpolation.expression, scope);
                        }
                    }
                }
                self.quote_scopes.push(QuoteScopeInfo {
                    span: quote_scope,
                    interpolations,
                });
                if let Some(node) = &quote.body.node {
                    self.visit_quote_node(node, scope, quote_scope);
                }
            }
            ExpressionKind::Annotation(annotation) => {
                for argument in &annotation.arguments {
                    match argument {
                        AnnotationArgument::Expression(expression) => {
                            self.visit_expression(expression, scope)
                        }
                        AnnotationArgument::Type(type_node) => self.visit_type(type_node, scope),
                        AnnotationArgument::Spread(spread) => {
                            self.visit_expression(&spread.argument, scope)
                        }
                    }
                }
            }
        }
    }

    fn visit_arrow(&mut self, arrow: &ArrowFunctionExpression, scope: Span) {
        if let (Some(end), Some(ty)) = (
            arrow.parameter_list_end,
            self.types.get(&EditorTypeSite::Return(arrow.span)),
        ) {
            self.arrow_returns.push((end, ty.clone()));
        }
        self.visit_type_parameters(&arrow.type_parameters, arrow.span);
        match &arrow.body {
            ArrowFunctionBody::Block(block) => {
                self.visit_parameters(&arrow.parameters, block.span, None, Some(arrow.span));
                self.visit_statements(&block.statements, block.span, None);
            }
            ArrowFunctionBody::Expression(expression) => {
                self.visit_parameters(&arrow.parameters, arrow.span, None, Some(arrow.span));
                self.visit_expression(expression, arrow.span);
            }
        }
        let _ = scope;
    }

    fn bind_pattern(
        &mut self,
        pattern: &Pattern,
        scope: Span,
        namespace: Option<&str>,
        context_type: Option<&str>,
    ) {
        match &pattern.kind {
            PatternKind::Binding(identifier) => {
                let detail = match context_type {
                    Some(type_name) => format!("binding {}: {type_name}", identifier.name),
                    None => format!("binding {}", identifier.name),
                };
                self.push(
                    identifier,
                    pattern.span,
                    SymbolKind::Variable,
                    detail,
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    context_type.map(str::to_owned),
                );
            }
            PatternKind::Type {
                binding: Some(identifier),
                type_node,
            } => {
                self.push(
                    identifier,
                    pattern.span,
                    SymbolKind::Variable,
                    format!("binding {}", identifier.name),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    type_name(Some(type_node)),
                );
                self.visit_type(type_node, scope);
            }
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    self.bind_pattern(pattern, scope, namespace, context_type);
                }
            }
            PatternKind::Array(array) => {
                let element_type = context_type.and_then(iterable_element_type);
                for pattern in &array.elements {
                    self.bind_pattern(pattern, scope, namespace, element_type.as_deref());
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload,
                ..
            } => {
                if let Some(payload) = payload {
                    let enum_name = name
                        .segments
                        .last()
                        .map(|segment| segment.name.as_str())
                        .unwrap_or_default();
                    let payload_types =
                        self.enum_payload_types(enum_name, &member.name, context_type);
                    for (index, pattern) in payload.iter().enumerate() {
                        self.bind_pattern(
                            pattern,
                            scope,
                            namespace,
                            payload_types.get(index).map(String::as_str),
                        );
                    }
                }
            }
            PatternKind::Rest(inner) => self.bind_pattern(inner, scope, namespace, context_type),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_)
            | PatternKind::Type { binding: None, .. } => {}
        }
    }

    fn enum_payload_types(
        &self,
        enum_name: &str,
        member_name: &str,
        subject_type: Option<&str>,
    ) -> Vec<String> {
        let Some(enum_declaration) = self
            .declarations
            .iter()
            .filter(|declaration| {
                declaration.kind == SymbolKind::Enum && declaration.name == enum_name
            })
            .min_by_key(|declaration| declaration.scope.len())
        else {
            return Vec::new();
        };
        let parameters = {
            let mut parameters = self
                .declarations
                .iter()
                .filter(|declaration| {
                    declaration.kind == SymbolKind::TypeParameter
                        && declaration.scope == enum_declaration.full_span
                })
                .collect::<Vec<_>>();
            parameters.sort_by_key(|parameter| parameter.span.start);
            parameters
                .into_iter()
                .map(|parameter| parameter.name.clone())
                .collect::<Vec<_>>()
        };
        let arguments = subject_type
            .and_then(TypeReference::parse)
            .filter(|reference| reference.name.rsplit('.').next() == Some(enum_name))
            .map(|reference| reference.arguments)
            .unwrap_or_default();
        let substitutions = parameters
            .iter()
            .cloned()
            .zip(arguments.iter().map(TypeReference::render))
            .collect::<HashMap<_, _>>();
        let Some(signature) = self.signatures.iter().find(|signature| {
            signature.container.as_deref() == Some(enum_name)
                && signature.name == member_name
                && signature.member
        }) else {
            return Vec::new();
        };
        signature
            .parameters
            .iter()
            .map(|parameter| {
                parameter
                    .type_name
                    .as_deref()
                    .map(|type_name| substitute_type_parameters(type_name, &substitutions))
                    .unwrap_or_else(|| "unknown".to_owned())
            })
            .collect()
    }

    fn visit_member_name(&mut self, name: &MemberName, scope: Span) {
        if let MemberName::Computed(expression) = name {
            self.visit_expression(expression, scope);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_member_name(
        &mut self,
        name: &MemberName,
        full_span: Span,
        kind: SymbolKind,
        detail: String,
        container: &str,
        container_span: Span,
        type_name: Option<String>,
        access: Option<AccessModifier>,
        is_static: bool,
    ) -> Option<usize> {
        let name_text = member_name_text_opt(name)?;
        let index = self.declarations.len();
        self.declarations.push(Declaration {
            name: name_text,
            span: name.span(),
            full_span,
            kind,
            detail,
            scope: container_span,
            lexical: false,
            member: true,
            container: Some(container.to_owned()),
            container_span: Some(container_span),
            type_name,
            import_source: None,
            imported_name: None,
            import_kind: None,
            access,
            is_static,
            base_type: None,
            alias_target: None,
            quote_scope: None,
        });
        Some(index)
    }

    fn push_type_member_name(
        &mut self,
        name: &TypeMemberName,
        full_span: Span,
        container_span: Span,
        type_name: Option<String>,
    ) {
        let name_text = match name {
            TypeMemberName::Identifier(identifier) => identifier.name.clone(),
            TypeMemberName::String(string) => string.value.clone(),
            TypeMemberName::Number { text, .. } => text.clone(),
        };
        self.declarations.push(Declaration {
            name: name_text.clone(),
            span: name.span(),
            full_span,
            kind: SymbolKind::Property,
            detail: format!("property {name_text}"),
            scope: container_span,
            lexical: false,
            member: true,
            container: None,
            container_span: Some(container_span),
            type_name,
            import_source: None,
            imported_name: None,
            import_kind: None,
            access: None,
            is_static: false,
            base_type: None,
            alias_target: None,
            quote_scope: None,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        identifier: &Identifier,
        full_span: Span,
        kind: SymbolKind,
        detail: String,
        scope: Span,
        lexical: bool,
        member: bool,
        container: Option<String>,
        container_span: Option<Span>,
        type_name: Option<String>,
    ) -> Option<usize> {
        if identifier.name.is_empty() {
            return None;
        }
        let index = self.declarations.len();
        self.declarations.push(Declaration {
            name: identifier.name.clone(),
            span: identifier.span,
            full_span,
            kind,
            detail,
            scope,
            lexical,
            member,
            container,
            container_span,
            type_name,
            import_source: None,
            imported_name: None,
            import_kind: None,
            access: None,
            is_static: false,
            base_type: None,
            alias_target: None,
            quote_scope: None,
        });
        Some(index)
    }

    fn type_alias_detail(&self, type_alias: &TypeAliasDeclaration) -> String {
        let parameters = if type_alias.type_parameters.is_empty() {
            String::new()
        } else {
            format!(
                "<{}>",
                type_alias
                    .type_parameters
                    .iter()
                    .map(|parameter| parameter.name.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        match &type_alias.body {
            TypeAliasBody::Alias(type_node) => format!(
                "type {}{} = {}",
                type_alias.name.name,
                parameters,
                self.slice(type_node.span)
            ),
            TypeAliasBody::Computation(block) => {
                let bound = type_alias
                    .return_type
                    .as_ref()
                    .map(|return_type| self.slice(return_type.span))
                    .or_else(|| self.inferred_type_computation_bound(block));
                let bound = bound.map_or_else(String::new, |bound| format!(": {bound}"));
                format!(
                    "type {}{}{} {{ ... }}",
                    type_alias.name.name, parameters, bound
                )
            }
        }
    }

    fn inferred_type_computation_bound(&self, block: &TypeComputationBlock) -> Option<String> {
        let mut returns = Vec::new();
        self.collect_type_computation_returns(block, &mut returns);
        returns.retain(|return_type| !return_type.is_empty());
        let had_return = !returns.is_empty();
        let mut unique_returns = Vec::new();
        for return_type in returns {
            if !unique_returns.contains(&return_type) {
                unique_returns.push(return_type);
            }
        }
        unique_returns.retain(|return_type| return_type != "never");
        if unique_returns.len() == 1 {
            return unique_returns.pop();
        }
        if unique_returns.len() > 1 {
            return Some(unique_returns.join(" | "));
        }
        had_return.then(|| "never".to_owned())
    }

    fn collect_type_computation_returns(
        &self,
        block: &TypeComputationBlock,
        returns: &mut Vec<String>,
    ) {
        for statement in &block.statements {
            match statement {
                TypeComputationStatement::Return(return_type) => {
                    returns.push(self.slice(return_type.type_node.span));
                }
                TypeComputationStatement::If(if_statement) => {
                    self.collect_type_computation_returns(&if_statement.then_branch, returns);
                    if let Some(else_branch) = &if_statement.else_branch {
                        self.collect_type_computation_statement_returns(else_branch, returns);
                    }
                }
                TypeComputationStatement::Block(block) => {
                    self.collect_type_computation_returns(block, returns);
                }
                TypeComputationStatement::TypeAlias(_) => {}
            }
        }
    }

    fn collect_type_computation_statement_returns(
        &self,
        statement: &TypeComputationStatement,
        returns: &mut Vec<String>,
    ) {
        match statement {
            TypeComputationStatement::If(if_statement) => {
                self.collect_type_computation_returns(&if_statement.then_branch, returns);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.collect_type_computation_statement_returns(else_branch, returns);
                }
            }
            TypeComputationStatement::Block(block) => {
                self.collect_type_computation_returns(block, returns);
            }
            TypeComputationStatement::Return(return_type) => {
                returns.push(self.slice(return_type.type_node.span));
            }
            TypeComputationStatement::TypeAlias(_) => {}
        }
    }

    fn signature_until(&self, start: Span, body: Span) -> String {
        let end = body
            .start
            .clamp(start.start, start.end)
            .min(self.source.len());
        let signature = self.source[start.start.min(end)..end].trim();
        if signature.is_empty() {
            "function".to_owned()
        } else {
            signature
                .trim_end_matches(['{', ';', ' ', '\r', '\n'])
                .to_owned()
        }
    }

    fn declaration_header(&self, span: Span) -> String {
        let text = self.slice(span);
        text.split_once('{')
            .map(|(header, _)| header.trim_end().to_owned())
            .unwrap_or(text)
    }

    fn slice(&self, span: Span) -> String {
        self.source
            .get(span.start.min(self.source.len())..span.end.min(self.source.len()))
            .unwrap_or("")
            .trim()
            .to_owned()
    }
}

fn string_literal_content_span(span: Span) -> Span {
    if span.end >= span.start.saturating_add(2) {
        Span::new(span.start + 1, span.end - 1)
    } else {
        span
    }
}

trait SpanExt {
    fn contains(self, offset: usize) -> bool;
}

impl SpanExt for Span {
    fn contains(self, offset: usize) -> bool {
        self.start <= offset && offset < self.end
    }
}

trait NamespaceSpanText {
    fn span_text(&self, source: &str) -> String;
}

impl NamespaceSpanText for EntityName {
    fn span_text(&self, source: &str) -> String {
        source
            .get(self.span.start.min(source.len())..self.span.end.min(source.len()))
            .unwrap_or("")
            .trim()
            .to_owned()
    }
}

fn import_bindings(import: &ImportDeclaration) -> Vec<&Identifier> {
    let mut bindings = Vec::new();
    if let Some(default_import) = &import.default_import {
        bindings.push(default_import);
    }
    if let Some(namespace_import) = &import.namespace_import {
        bindings.push(namespace_import);
    }
    for specifier in &import.named_imports {
        bindings.push(specifier.local.as_ref().unwrap_or_else(|| {
            specifier
                .imported
                .as_identifier()
                .expect("named imports without a local binding use identifier names")
        }));
    }
    bindings
}

fn type_name(type_node: Option<&TypeNode>) -> Option<String> {
    let type_node = type_node?;
    let arguments = |arguments: &[TypeNode]| {
        arguments
            .iter()
            .map(|argument| type_name(Some(argument)))
            .collect::<Option<Vec<_>>>()
    };
    match &type_node.kind {
        TypeNodeKind::Named {
            name,
            arguments: args,
        } => Some(render_type_path(&name.name, &arguments(args)?)),
        TypeNodeKind::Qualified {
            name,
            arguments: args,
        } => Some(render_type_path(
            &name
                .segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
            &arguments(args)?,
        )),
        TypeNodeKind::Parenthesized(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner) => type_name(Some(inner)),
        TypeNodeKind::Array(inner) => Some(render_type_path("Array", &[type_name(Some(inner))?])),
        TypeNodeKind::Tuple(_) => Some("Array".to_owned()),
        TypeNodeKind::Union(members) => Some(
            members
                .iter()
                .map(|member| type_name(Some(member)))
                .collect::<Option<Vec<_>>>()?
                .join(" | "),
        ),
        TypeNodeKind::Intersection(members) => Some(
            members
                .iter()
                .map(|member| type_name(Some(member)))
                .collect::<Option<Vec<_>>>()?
                .join(" & "),
        ),
        _ => None,
    }
}

fn type_member_containers(ty: &str) -> Vec<String> {
    let normalized = normalize_std_type_text(ty.trim());
    let trimmed = normalized.trim();
    if let Some(inner) = trimmed
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return type_member_containers(inner);
    }
    for separator in ['|', '&'] {
        let parts = split_top_level_types(trimmed, separator);
        if parts.len() > 1 {
            return parts
                .iter()
                .flat_map(|part| type_member_containers(part))
                .collect();
        }
    }
    TypeReference::parse(trimmed)
        .map(|reference| vec![reference.name])
        .unwrap_or_default()
}

fn render_type_path(name: &str, arguments: &[String]) -> String {
    if arguments.is_empty() {
        name.to_owned()
    } else {
        format!("{name}<{}>", arguments.join(", "))
    }
}

fn enum_member_detail(enum_declaration: &EnumDeclaration, member: &EnumMember) -> String {
    match &member.fields {
        Some(fields) => format!(
            "{}.{}({})",
            enum_declaration.name.name,
            member.name.name,
            fields
                .iter()
                .map(|field| {
                    format!(
                        "{}: {}",
                        field.name.name,
                        type_name(Some(&field.type_node)).unwrap_or_else(|| "unknown".to_owned())
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => format!("{}.{}", enum_declaration.name.name, member.name.name),
    }
}

fn enum_return_type(enum_declaration: &EnumDeclaration) -> Option<String> {
    let name = &enum_declaration.name.name;
    if enum_declaration.type_parameters.is_empty() {
        Some(name.clone())
    } else {
        Some(format!(
            "{}<{}>",
            name,
            enum_declaration
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}

fn class_heritage_type_name(heritage: Option<&ClassHeritage>, source: &str) -> Option<String> {
    match heritage? {
        ClassHeritage::Type(type_node) => type_name(Some(type_node)),
        ClassHeritage::Expression(expression) => expression_path_name(expression, source),
    }
}

fn expression_type_name(expression: &Expression, source: &str) -> Option<String> {
    match &expression.kind {
        ExpressionKind::New { callee, .. } => expression_path_name(callee, source),
        ExpressionKind::Parenthesized(inner) => expression_type_name(inner, source),
        ExpressionKind::As { type_node, .. } => type_name(Some(type_node)),
        _ => None,
    }
}

fn iterable_element_type(type_name: &str) -> Option<String> {
    if let Some(inner) = type_name.strip_suffix("[]") {
        return Some(inner.to_owned());
    }
    let reference = TypeReference::parse(type_name)?;
    if !matches!(
        reference.name.as_str(),
        "Array" | "ReadonlyArray" | "Iterable" | "ReadonlyIterable" | "Iterator" | "Generator"
    ) {
        return None;
    }
    reference.arguments.first().map(TypeReference::render)
}

fn inferred_union(types: impl IntoIterator<Item = String>) -> Option<String> {
    let mut unique = Vec::new();
    for ty in types {
        if !unique.contains(&ty) {
            unique.push(ty);
        }
    }
    unique
        .into_iter()
        .reduce(|left, right| format!("{left} | {right}"))
}

fn awaited_value_type(type_name: &str) -> Option<String> {
    let reference = TypeReference::parse(type_name)?;
    if !matches!(reference.name.as_str(), "Promise" | "Awaitable") {
        return None;
    }
    reference.arguments.first().map(TypeReference::render)
}

fn expression_path_name(expression: &Expression, source: &str) -> Option<String> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => Some(identifier.name.clone()),
        ExpressionKind::Member {
            object, property, ..
        } => Some(format!(
            "{}.{}",
            expression_path_name(object, source)?,
            property.name
        )),
        _ => source
            .get(expression.span.start.min(source.len())..expression.span.end.min(source.len()))
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
    }
}

fn member_name_text(name: &MemberName, source: &str) -> String {
    match name {
        MemberName::Identifier(identifier) => identifier.name.clone(),
        MemberName::String(string) => string.value.clone(),
        MemberName::Number { text, .. } => text.clone(),
        MemberName::Computed(expression) => source
            .get(expression.span.start.min(source.len())..expression.span.end.min(source.len()))
            .unwrap_or("")
            .to_owned(),
    }
}

fn member_name_text_opt(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

fn build_namespace_members(
    statements: &[Statement],
    declarations: &[Declaration],
) -> Vec<NamespaceMember> {
    let mut members = Vec::new();
    collect_namespace_members(statements, None, None, declarations, &mut members);
    members
}

fn collect_namespace_members(
    statements: &[Statement],
    parent_namespace: Option<&str>,
    namespace_scope: Option<Span>,
    declarations: &[Declaration],
    members: &mut Vec<NamespaceMember>,
) {
    for statement in statements {
        let (inner, exported) = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    (inner.as_ref(), true)
                }
                ExportKind::Named {
                    source: None,
                    specifiers,
                    ..
                } => {
                    let (Some(namespace), Some(scope)) = (parent_namespace, namespace_scope) else {
                        continue;
                    };
                    for specifier in specifiers {
                        let local = module_export_name_text(&specifier.local);
                        let exported_name = specifier
                            .exported
                            .as_ref()
                            .map(module_export_name_text)
                            .unwrap_or_else(|| local.clone());
                        let Some(declaration_index) =
                            find_declaration_in_scope(&local, scope, declarations)
                        else {
                            continue;
                        };
                        push_namespace_member(
                            members,
                            namespace,
                            exported_name,
                            declaration_index,
                            true,
                        );
                    }
                    continue;
                }
                ExportKind::DefaultExpression(_)
                | ExportKind::Named {
                    source: Some(_), ..
                }
                | ExportKind::All { .. } => continue,
            },
            _ => (statement, false),
        };

        match &inner.kind {
            StatementKind::Namespace(namespace) => {
                let mut path = parent_namespace.unwrap_or_default().to_owned();
                for (position, segment) in namespace.name.segments.iter().enumerate() {
                    if !path.is_empty() {
                        if let Some(declaration_index) =
                            find_declaration_by_span(segment, declarations)
                        {
                            push_namespace_member(
                                members,
                                &path,
                                segment.name.clone(),
                                declaration_index,
                                position > 0 || exported,
                            );
                        }
                    }
                    if path.is_empty() {
                        path.push_str(&segment.name);
                    } else {
                        path.push('.');
                        path.push_str(&segment.name);
                    }
                }
                collect_namespace_members(
                    &namespace.body,
                    Some(&path),
                    Some(namespace.span),
                    declarations,
                    members,
                );
            }
            _ => {
                let Some(namespace) = parent_namespace else {
                    continue;
                };
                for identifier in declaration_bindings(inner) {
                    let Some(declaration_index) =
                        find_declaration_by_span(identifier, declarations)
                    else {
                        continue;
                    };
                    push_namespace_member(
                        members,
                        namespace,
                        identifier.name.clone(),
                        declaration_index,
                        exported,
                    );
                }
            }
        }
    }
}

fn push_namespace_member(
    members: &mut Vec<NamespaceMember>,
    namespace: &str,
    name: String,
    declaration_index: usize,
    exported: bool,
) {
    if members.iter().any(|member| {
        member.namespace == namespace
            && member.name == name
            && member.declaration_index == declaration_index
            && member.exported == exported
    }) {
        return;
    }
    members.push(NamespaceMember {
        namespace: namespace.to_owned(),
        name,
        declaration_index,
        exported,
    });
}

fn find_declaration_by_span(
    identifier: &Identifier,
    declarations: &[Declaration],
) -> Option<usize> {
    declarations
        .iter()
        .position(|declaration| {
            declaration.span == identifier.span && declaration.name == identifier.name
        })
        .or_else(|| {
            declarations.iter().position(|declaration| {
                declaration.lexical
                    && declaration.name == identifier.name
                    && declaration.span.contains(identifier.span.start)
            })
        })
}

fn find_declaration_in_scope(
    name: &str,
    scope: Span,
    declarations: &[Declaration],
) -> Option<usize> {
    declarations.iter().position(|declaration| {
        declaration.lexical && declaration.name == name && declaration.scope == scope
    })
}

fn find_visible_declaration(
    identifier: &Identifier,
    declarations: &[Declaration],
) -> Option<usize> {
    declarations
        .iter()
        .enumerate()
        .filter(|(_, declaration)| {
            declaration.lexical
                && !declaration.member
                && declaration.name == identifier.name
                && declaration.scope.contains(identifier.span.start)
        })
        .min_by_key(|(_, declaration)| {
            declaration
                .scope
                .end
                .saturating_sub(declaration.scope.start)
        })
        .map(|(index, _)| index)
}

fn build_exports(statements: &[Statement], declarations: &[Declaration]) -> Vec<ExportBinding> {
    let mut exports = Vec::new();
    for statement in statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        match &export.kind {
            ExportKind::Declaration(declaration) => {
                for identifier in declaration_bindings(declaration) {
                    exports.push(local_export(identifier, declarations, false));
                }
            }
            ExportKind::DefaultDeclaration(declaration) => {
                let identifier = declaration_bindings(declaration).into_iter().next();
                exports.push(ExportBinding {
                    name: "default".to_owned(),
                    span: identifier
                        .map(|identifier| identifier.span)
                        .unwrap_or(export.span),
                    declaration_index: identifier
                        .and_then(|identifier| find_declaration(identifier, declarations)),
                    module_source: None,
                    imported_name: None,
                    is_type_only: false,
                });
            }
            ExportKind::DefaultExpression(_) => exports.push(ExportBinding {
                name: "default".to_owned(),
                span: export.span,
                declaration_index: None,
                module_source: None,
                imported_name: None,
                is_type_only: false,
            }),
            ExportKind::Named {
                is_type_only,
                specifiers,
                source,
            } => {
                for specifier in specifiers {
                    let local = module_export_name_text(&specifier.local);
                    let exported = specifier
                        .exported
                        .as_ref()
                        .map(module_export_name_text)
                        .unwrap_or_else(|| local.clone());
                    let declaration_index = specifier
                        .local
                        .as_identifier()
                        .and_then(|identifier| find_visible_declaration(identifier, declarations));
                    exports.push(ExportBinding {
                        name: exported,
                        span: specifier
                            .exported
                            .as_ref()
                            .map(ModuleExportName::span)
                            .unwrap_or_else(|| specifier.local.span()),
                        declaration_index,
                        module_source: source.as_ref().map(|source| source.value.clone()),
                        imported_name: source.as_ref().map(|_| local).filter(|name| name != "*"),
                        is_type_only: *is_type_only || specifier.is_type_only,
                    });
                }
            }
            ExportKind::All {
                is_type_only,
                namespace,
                source,
            } => {
                let (name, span, imported_name) = match namespace {
                    Some(namespace) => (module_export_name_text(namespace), namespace.span(), None),
                    None => ("*".to_owned(), export.span, None),
                };
                exports.push(ExportBinding {
                    name,
                    span,
                    declaration_index: None,
                    module_source: Some(source.value.clone()),
                    imported_name,
                    is_type_only: *is_type_only,
                });
            }
        }
    }
    exports
}

fn local_export(
    identifier: &Identifier,
    declarations: &[Declaration],
    is_type_only: bool,
) -> ExportBinding {
    ExportBinding {
        name: identifier.name.clone(),
        span: identifier.span,
        declaration_index: find_declaration(identifier, declarations),
        module_source: None,
        imported_name: None,
        is_type_only,
    }
}

fn find_declaration(identifier: &Identifier, declarations: &[Declaration]) -> Option<usize> {
    declarations
        .iter()
        .position(|declaration| {
            declaration.lexical
                && declaration.name == identifier.name
                && declaration.span == identifier.span
        })
        .or_else(|| {
            declarations.iter().position(|declaration| {
                declaration.lexical
                    && declaration.name == identifier.name
                    && declaration.span.contains(identifier.span.start)
            })
        })
}

fn declaration_bindings(statement: &Statement) -> Vec<&Identifier> {
    match &statement.kind {
        StatementKind::Function(declaration) => vec![&declaration.name],
        StatementKind::Class(declaration) => vec![&declaration.name],
        StatementKind::Interface(declaration) => vec![&declaration.name],
        StatementKind::TypeAlias(declaration) => vec![&declaration.name],
        StatementKind::Enum(declaration) => vec![&declaration.name],
        StatementKind::Namespace(declaration) => {
            declaration.name.segments.first().into_iter().collect()
        }
        StatementKind::Annotation(declaration) => vec![&declaration.name],
        StatementKind::Macro(declaration) => vec![&declaration.name],
        StatementKind::Variable(declaration) => declaration
            .declarations
            .iter()
            .flat_map(|declaration| binding_pattern_identifiers(&declaration.pattern))
            .collect(),
        StatementKind::Using(declaration) => declaration
            .declarations
            .iter()
            .map(|binding| &binding.name)
            .collect(),
        _ => Vec::new(),
    }
}

fn call_callee_site(callee: &Expression) -> (Span, bool) {
    match &callee.kind {
        ExpressionKind::Identifier(identifier) => (identifier.span, false),
        ExpressionKind::Member { property, .. } => (property.span, true),
        ExpressionKind::Parenthesized(inner) => call_callee_site(inner),
        _ => (callee.span, false),
    }
}

fn binding_pattern_identifiers(pattern: &BindingPattern) -> Vec<&Identifier> {
    match pattern {
        BindingPattern::Identifier(identifier) => vec![identifier],
        BindingPattern::Array(array) => array
            .elements
            .iter()
            .flat_map(|element| match element {
                ArrayBindingElement::Binding { pattern, .. } => {
                    binding_pattern_identifiers(pattern)
                }
                ArrayBindingElement::Rest(rest) => binding_pattern_identifiers(&rest.pattern),
                ArrayBindingElement::Hole(_) => Vec::new(),
            })
            .collect(),
    }
}

fn module_export_name_text(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

fn build_outline(source: &str, statements: &[Statement]) -> Vec<OutlineSymbol> {
    let mut outline = Vec::new();
    outline_statements(source, statements, &mut outline);
    outline
}

fn outline_statements(source: &str, statements: &[Statement], output: &mut Vec<OutlineSymbol>) {
    for statement in statements {
        outline_statement(source, statement, output);
    }
}

fn outline_statement(source: &str, statement: &Statement, output: &mut Vec<OutlineSymbol>) {
    match &statement.kind {
        StatementKind::Import(import) => {
            for identifier in import_bindings(import) {
                output.push(OutlineSymbol {
                    name: identifier.name.clone(),
                    detail: format!("from {:?}", import.source.value),
                    kind: SymbolKind::Module,
                    span: import.span,
                    selection_span: identifier.span,
                    children: Vec::new(),
                });
            }
        }
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(declaration) | ExportKind::DefaultDeclaration(declaration) => {
                outline_statement(source, declaration, output);
            }
            ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => {}
        },
        StatementKind::Function(function) => output.push(OutlineSymbol {
            name: function.name.name.clone(),
            detail: signature_until(source, function.span, function.body.span),
            kind: SymbolKind::Function,
            span: function.span,
            selection_span: function.name.span,
            children: block_using_outline(&function.body),
        }),
        StatementKind::Class(class) => output.push(OutlineSymbol {
            name: class.name.name.clone(),
            detail: format!("class {}", class.name.name),
            kind: SymbolKind::Class,
            span: class.span,
            selection_span: class.name.span,
            children: class_member_outline(source, &class.members),
        }),
        StatementKind::Interface(interface) => output.push(OutlineSymbol {
            name: interface.name.name.clone(),
            detail: format!("interface {}", interface.name.name),
            kind: SymbolKind::Interface,
            span: interface.span,
            selection_span: interface.name.span,
            children: interface_member_outline(source, &interface.members),
        }),
        StatementKind::TypeAlias(type_alias) => output.push(OutlineSymbol {
            name: type_alias.name.name.clone(),
            detail: format!("type {}", type_alias.name.name),
            kind: SymbolKind::TypeAlias,
            span: type_alias.span,
            selection_span: type_alias.name.span,
            children: Vec::new(),
        }),
        StatementKind::Enum(enum_declaration) => output.push(OutlineSymbol {
            name: enum_declaration.name.name.clone(),
            detail: format!("enum {}", enum_declaration.name.name),
            kind: SymbolKind::Enum,
            span: enum_declaration.span,
            selection_span: enum_declaration.name.span,
            children: enum_declaration
                .value_members()
                .map(|member| OutlineSymbol {
                    name: member.name.name.clone(),
                    detail: format!("{}.{}", enum_declaration.name.name, member.name.name),
                    kind: SymbolKind::EnumMember,
                    span: member.span,
                    selection_span: member.name.span,
                    children: Vec::new(),
                })
                .collect(),
        }),
        StatementKind::Namespace(namespace) => {
            let mut children = Vec::new();
            outline_statements(source, &namespace.body, &mut children);
            output.push(OutlineSymbol {
                name: namespace
                    .name
                    .segments
                    .last()
                    .map(|segment| segment.name.clone())
                    .unwrap_or_default(),
                detail: format!("namespace {}", namespace.name.span_text(source)),
                kind: SymbolKind::Namespace,
                span: namespace.span,
                selection_span: namespace.name.span,
                children,
            });
        }
        StatementKind::Annotation(annotation) => output.push(OutlineSymbol {
            name: annotation.name.name.clone(),
            detail: format!("annotation {}", annotation.name.name),
            kind: SymbolKind::Annotation,
            span: annotation.span,
            selection_span: annotation.name.span,
            children: annotation
                .constructor
                .as_ref()
                .map(|constructor| {
                    vec![OutlineSymbol {
                        name: "constructor".to_owned(),
                        detail: "annotation constructor".to_owned(),
                        kind: SymbolKind::Constructor,
                        span: constructor.span,
                        selection_span: constructor.span,
                        children: Vec::new(),
                    }]
                })
                .unwrap_or_default(),
        }),
        StatementKind::Macro(macro_declaration) => output.push(OutlineSymbol {
            name: macro_declaration.name.name.clone(),
            detail: signature_until(source, macro_declaration.span, macro_declaration.body.span),
            kind: SymbolKind::Macro,
            span: macro_declaration.span,
            selection_span: macro_declaration.name.span,
            children: block_using_outline(&macro_declaration.body),
        }),
        StatementKind::DeclareGlobal(declare_global) => {
            let mut children = Vec::new();
            outline_statements(source, &declare_global.body, &mut children);
            output.push(OutlineSymbol {
                name: "global".to_owned(),
                detail: "declare global".to_owned(),
                kind: SymbolKind::Namespace,
                span: declare_global.span,
                selection_span: declare_global.span,
                children,
            });
        }
        StatementKind::Variable(variable) => {
            let keyword = match variable.kind {
                VariableKind::Let => "let",
                VariableKind::Const => "const",
            };
            for declaration in &variable.declarations {
                outline_binding(
                    keyword,
                    &declaration.pattern,
                    declaration.type_node.as_ref(),
                    source,
                    output,
                );
            }
        }
        StatementKind::Using(using) => {
            for declaration in &using.declarations {
                output.push(OutlineSymbol {
                    name: declaration.name.name.clone(),
                    detail: format!(
                        "{} {}",
                        if using.is_await {
                            "await using"
                        } else {
                            "using"
                        },
                        declaration.name.name
                    ),
                    kind: SymbolKind::Constant,
                    span: declaration.span,
                    selection_span: declaration.name.span,
                    children: Vec::new(),
                });
            }
        }
        StatementKind::Block(block) => {
            outline_statements(source, &block.statements, output);
        }
        StatementKind::Return(_)
        | StatementKind::If(_)
        | StatementKind::While(_)
        | StatementKind::DoWhile(_)
        | StatementKind::For(_)
        | StatementKind::ForIn(_)
        | StatementKind::ForOf(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Try(_)
        | StatementKind::Expression(_)
        | StatementKind::Empty => {}
    }
}

fn block_using_outline(block: &BlockStatement) -> Vec<OutlineSymbol> {
    let mut output = Vec::new();
    collect_using_outline(&block.statements, &mut output);
    output
}

fn collect_using_outline(statements: &[Statement], output: &mut Vec<OutlineSymbol>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Using(using) => {
                for declaration in &using.declarations {
                    output.push(OutlineSymbol {
                        name: declaration.name.name.clone(),
                        detail: format!(
                            "{} {}",
                            if using.is_await {
                                "await using"
                            } else {
                                "using"
                            },
                            declaration.name.name
                        ),
                        kind: SymbolKind::Constant,
                        span: declaration.span,
                        selection_span: declaration.name.span,
                        children: Vec::new(),
                    });
                }
            }
            StatementKind::Block(block) => {
                collect_using_outline(&block.statements, output);
            }
            StatementKind::If(if_statement) => {
                collect_using_outline(
                    std::slice::from_ref(if_statement.then_branch.as_ref()),
                    output,
                );
                if let Some(else_branch) = &if_statement.else_branch {
                    collect_using_outline(std::slice::from_ref(else_branch.as_ref()), output);
                }
            }
            StatementKind::While(while_statement) => {
                collect_using_outline(std::slice::from_ref(while_statement.body.as_ref()), output);
            }
            StatementKind::DoWhile(do_while_statement) => {
                collect_using_outline(
                    std::slice::from_ref(do_while_statement.body.as_ref()),
                    output,
                );
            }
            StatementKind::For(for_statement) => {
                collect_using_outline(std::slice::from_ref(for_statement.body.as_ref()), output);
            }
            StatementKind::ForIn(for_in_statement) => {
                collect_using_outline(std::slice::from_ref(for_in_statement.body.as_ref()), output);
            }
            StatementKind::ForOf(for_of_statement) => {
                collect_using_outline(std::slice::from_ref(for_of_statement.body.as_ref()), output);
            }
            StatementKind::Try(try_statement) => {
                collect_using_outline(&try_statement.body.statements, output);
                for clause in &try_statement.catch_clauses {
                    collect_using_outline(&clause.body.statements, output);
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    collect_using_outline(&finally_body.statements, output);
                }
            }
            StatementKind::Export(export) => {
                if let ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) = &export.kind
                {
                    collect_using_outline(std::slice::from_ref(declaration.as_ref()), output);
                }
            }
            _ => {}
        }
    }
}

fn outline_binding(
    keyword: &str,
    pattern: &BindingPattern,
    type_node: Option<&TypeNode>,
    source: &str,
    output: &mut Vec<OutlineSymbol>,
) {
    match pattern {
        BindingPattern::Identifier(identifier) => output.push(OutlineSymbol {
            name: identifier.name.clone(),
            detail: match type_node {
                Some(type_node) => format!(
                    "{keyword} {}: {}",
                    identifier.name,
                    source
                        .get(
                            type_node.span.start.min(source.len())
                                ..type_node.span.end.min(source.len())
                        )
                        .unwrap_or("")
                        .trim()
                ),
                None => format!("{keyword} {}", identifier.name),
            },
            kind: if keyword == "const" {
                SymbolKind::Constant
            } else {
                SymbolKind::Variable
            },
            span: pattern.span(),
            selection_span: identifier.span,
            children: Vec::new(),
        }),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        outline_binding(keyword, pattern, type_node, source, output);
                    }
                    ArrayBindingElement::Rest(rest) => {
                        outline_binding(keyword, &rest.pattern, type_node, source, output);
                    }
                    ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }
}

fn constructor_name_span(source: &str, start: usize, header_end: usize) -> Span {
    words(&source[start..header_end])
        .into_iter()
        .find(|word| word.text == "constructor")
        .map(|word| Span::new(start + word.span.start, start + word.span.end))
        .unwrap_or_else(|| Span::empty(start))
}

fn class_member_outline(source: &str, members: &[ClassMember]) -> Vec<OutlineSymbol> {
    members
        .iter()
        .map(|member| match &member.kind {
            ClassMemberKind::Field(field) => OutlineSymbol {
                name: member_name_text(&field.name, source),
                detail: format!("field {}", member_name_text(&field.name, source)),
                kind: SymbolKind::Field,
                span: member.span,
                selection_span: field.name.span(),
                children: Vec::new(),
            },
            ClassMemberKind::Method(method) => OutlineSymbol {
                name: member_name_text(&method.name, source),
                detail: signature_until(source, method.span, method.body.span),
                kind: SymbolKind::Method,
                span: member.span,
                selection_span: method.name.span(),
                children: block_using_outline(&method.body),
            },
            ClassMemberKind::Getter(accessor) => OutlineSymbol {
                name: member_name_text(&accessor.name, source),
                detail: format!("getter {}", member_name_text(&accessor.name, source)),
                kind: SymbolKind::Property,
                span: member.span,
                selection_span: accessor.name.span(),
                children: accessor
                    .body
                    .as_ref()
                    .map(block_using_outline)
                    .unwrap_or_default(),
            },
            ClassMemberKind::Setter(accessor) => OutlineSymbol {
                name: member_name_text(&accessor.name, source),
                detail: format!("setter {}", member_name_text(&accessor.name, source)),
                kind: SymbolKind::Property,
                span: member.span,
                selection_span: accessor.name.span(),
                children: accessor
                    .body
                    .as_ref()
                    .map(block_using_outline)
                    .unwrap_or_default(),
            },
            ClassMemberKind::Constructor(constructor) => OutlineSymbol {
                name: "constructor".to_owned(),
                detail: "constructor".to_owned(),
                kind: SymbolKind::Constructor,
                span: member.span,
                selection_span: constructor_name_span(
                    source,
                    constructor.span.start,
                    constructor.body.span.start,
                ),
                children: block_using_outline(&constructor.body),
            },
            ClassMemberKind::IndexSignature(signature) => OutlineSymbol {
                name: format!("[{}]", signature.parameter_name.name),
                detail: "index signature".to_owned(),
                kind: SymbolKind::Property,
                span: member.span,
                selection_span: signature.parameter_name.span,
                children: Vec::new(),
            },
            ClassMemberKind::StaticBlock(block) => OutlineSymbol {
                name: "static".to_owned(),
                detail: "static initialization block".to_owned(),
                kind: SymbolKind::Function,
                span: member.span,
                selection_span: block.span,
                children: block_using_outline(&block.body),
            },
        })
        .collect()
}

fn interface_member_outline(source: &str, members: &[InterfaceMember]) -> Vec<OutlineSymbol> {
    members
        .iter()
        .map(|member| match &member.kind {
            InterfaceMemberKind::Field(field) => OutlineSymbol {
                name: member_name_text(&field.name, source),
                detail: format!("field {}", member_name_text(&field.name, source)),
                kind: SymbolKind::Field,
                span: member.span,
                selection_span: field.name.span(),
                children: Vec::new(),
            },
            InterfaceMemberKind::Method(method) => OutlineSymbol {
                name: member_name_text(&method.name, source),
                detail: format!("method {}", member_name_text(&method.name, source)),
                kind: SymbolKind::Method,
                span: member.span,
                selection_span: method.name.span(),
                children: Vec::new(),
            },
            InterfaceMemberKind::Getter(method) => OutlineSymbol {
                name: member_name_text(&method.name, source),
                detail: format!("getter {}", member_name_text(&method.name, source)),
                kind: SymbolKind::Property,
                span: member.span,
                selection_span: method.name.span(),
                children: Vec::new(),
            },
            InterfaceMemberKind::Setter(method) => OutlineSymbol {
                name: member_name_text(&method.name, source),
                detail: format!("setter {}", member_name_text(&method.name, source)),
                kind: SymbolKind::Property,
                span: member.span,
                selection_span: method.name.span(),
                children: Vec::new(),
            },
            InterfaceMemberKind::IndexSignature(signature) => OutlineSymbol {
                name: format!("[{}]", signature.parameter_name.name),
                detail: "index signature".to_owned(),
                kind: SymbolKind::Property,
                span: member.span,
                selection_span: signature.parameter_name.span,
                children: Vec::new(),
            },
            InterfaceMemberKind::CallSignature(_) => OutlineSymbol {
                name: "call".to_owned(),
                detail: "call signature".to_owned(),
                kind: SymbolKind::Method,
                span: member.span,
                selection_span: member.span,
                children: Vec::new(),
            },
            InterfaceMemberKind::ConstructSignature(_) => OutlineSymbol {
                name: "new".to_owned(),
                detail: "construct signature".to_owned(),
                kind: SymbolKind::Method,
                span: member.span,
                selection_span: member.span,
                children: Vec::new(),
            },
        })
        .collect()
}

fn signature_until(source: &str, start: Span, body: Span) -> String {
    let end = body.start.clamp(start.start, start.end).min(source.len());
    source
        .get(start.start.min(end)..end)
        .unwrap_or("")
        .trim()
        .trim_end_matches(['{', ';', ' ', '\r', '\n'])
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        is_reserved_word, keyword_documentation_for, module_specifier_at, parse_recovering,
        parse_recovering_for_path, std_context_completions, word_at, Analysis, ImportKind, Locale,
        SemanticTokenType, SymbolKind,
    };
    use std::path::Path;
    use tsp::{parse, Span};

    #[test]
    fn indexes_imports_and_exports() {
        let source = r#"
import Default, { answer as value, type Shape } from "./models"
import * as Models from "./models"

export const local = value
export { value as renamed } from "./models"
export * from "./other"
export * as Other from "./other"
export default function create(): Int {
  return local
}
"#;
        let source_file = parse(source).expect("source should parse");
        let analysis = Analysis::new(source, &source_file);

        let default_import = analysis
            .declarations
            .iter()
            .find(|declaration| declaration.name == "Default")
            .expect("default import");
        assert_eq!(default_import.import_source.as_deref(), Some("./models"));
        assert_eq!(default_import.imported_name.as_deref(), Some("default"));
        assert_eq!(default_import.import_kind, Some(ImportKind::Default));

        let named_import = analysis
            .declarations
            .iter()
            .find(|declaration| declaration.name == "value")
            .expect("named import");
        assert_eq!(named_import.imported_name.as_deref(), Some("answer"));
        assert_eq!(named_import.import_kind, Some(ImportKind::Named));

        let namespace_import = analysis
            .declarations
            .iter()
            .find(|declaration| declaration.name == "Models")
            .expect("namespace import");
        assert_eq!(namespace_import.imported_name.as_deref(), Some("*"));
        assert_eq!(namespace_import.import_kind, Some(ImportKind::Namespace));

        assert!(analysis
            .exports
            .iter()
            .any(|binding| binding.name == "local" && binding.declaration_index.is_some()));
        assert!(analysis.exports.iter().any(|binding| {
            binding.name == "renamed"
                && binding.module_source.as_deref() == Some("./models")
                && binding.imported_name.as_deref() == Some("value")
        }));
        assert!(analysis
            .exports
            .iter()
            .any(|binding| binding.name == "*"
                && binding.module_source.as_deref() == Some("./other")));
        assert!(analysis
            .exports
            .iter()
            .any(|binding| binding.name == "Other"
                && binding.module_source.as_deref() == Some("./other")));
        assert!(analysis
            .exports
            .iter()
            .any(|binding| binding.name == "default"));
    }

    #[ignore = "legacy test superseded by updated language-design.md"]
    #[test]
    fn classifies_std_named_imports_by_export_kind_and_matches_uses() {
        let source = concat!(
            "import { Array } from \"std/collections\";\n",
            "import { Promise, SettleMode } from \"std/async\";\n",
            "import { Disposable, AnnotationTarget } from \"std\";\n",
            "import { Platform } from \"std\";\n",
            "const values: Array<Int> = [];\n",
            "const pending: Promise<Int> = Promise.resolve(1);\n",
            "const resource: Disposable = value;\n",
            "const target: AnnotationTarget = AnnotationTarget.ClassDeclaration;\n",
            "const mode: SettleMode = SettleMode.AllSettled;\n",
            "const platform = Platform;\n",
        );
        let source_file = parse(source).expect("standard import source should parse");
        let analysis = Analysis::new(source, &source_file);
        let tokens = analysis.semantic_tokens(source);

        let token_type = |needle: &str, occurrence: usize| {
            let offset = source
                .match_indices(needle)
                .nth(occurrence)
                .map(|(offset, _)| offset)
                .expect("token occurrence");
            tokens
                .iter()
                .find(|token| token.span.start == offset)
                .map(|token| token.token_type)
                .unwrap_or_else(|| {
                    panic!("missing semantic token for `{needle}` occurrence {occurrence}")
                })
        };

        for (needle, expected) in [
            ("Array", SemanticTokenType::Class),
            ("Promise", SemanticTokenType::Class),
            ("Disposable", SemanticTokenType::Interface),
            ("AnnotationTarget", SemanticTokenType::Enum),
            ("SettleMode", SemanticTokenType::Enum),
            ("Platform", SemanticTokenType::Macro),
        ] {
            assert_eq!(
                token_type(needle, 0),
                expected,
                "import binding for `{needle}`"
            );
            assert_eq!(
                token_type(needle, 1),
                expected,
                "use binding for `{needle}`"
            );
        }
    }

    #[test]
    fn macro_signature_help_only_lists_explicit_parameters() {
        let source = r#"
import type { NamespaceDeclaration } from "std/ast"
macro Describe(target: NamespaceDeclaration, description = "", count: Int = 1) { return target }
macro Keep(target: NamespaceDeclaration) { return target }
@Describe("demo", 2) namespace Example {}
@Keep() namespace Other {}
"#;
        let analysis = Analysis::new(source, &parse(source).unwrap());
        for (prefix, active) in [("@Describe(", 0), ("@Describe(\"demo\", ", 1)] {
            let offset = source.find(prefix).unwrap() + prefix.len();
            let help = analysis.signature_help(source, offset).unwrap();
            assert_eq!(help.active_parameter, active);
            let signature = &help.signatures[0];
            assert_eq!(
                signature.label,
                r#"@Describe(description = "", count: Int = 1)"#
            );
            assert_eq!(signature.parameters.len(), 2);
            assert_eq!(
                signature.parameters[active].label,
                [r#"description = """#, "count: Int = 1"][active]
            );
        }
        let offset = source.find("@Keep(").unwrap() + "@Keep(".len();
        let signature = &analysis.signature_help(source, offset).unwrap().signatures[0];
        assert_eq!(signature.label, "@Keep()");
        assert!(signature.parameters.is_empty());
    }

    #[test]
    fn provides_annotation_constructor_signature_help() {
        let source = concat!(
            "annotation Route {\n",
            "  constructor(public path: String, public method: String = \"GET\", ...tags: String[]) {}\n",
            "}\n",
            "@Route(\"x\")\n",
            "class First {}\n",
            "@Route(\"x\", \"POST\")\n",
            "class Second {}\n",
        );
        let source_file = parse(source).expect("annotation source should parse");
        let analysis = Analysis::new(source, &source_file);

        let first = source.find("@Route(\"x\")").expect("first annotation") + "@Route(".len();
        let help = analysis
            .signature_help(source, first)
            .expect("annotation signature help");
        assert_eq!(help.active_parameter, 0);
        assert_eq!(help.signatures.len(), 1);
        assert!(help.signatures[0].is_constructor);
        assert_eq!(
            help.signatures[0].label,
            "@Route(public path: String, public method: String = \"GET\", ...tags: String[])"
        );
        assert_eq!(
            help.signatures[0]
                .parameters
                .iter()
                .map(|parameter| parameter.label.as_str())
                .collect::<Vec<_>>(),
            [
                "public path: String",
                "public method: String = \"GET\"",
                "...tags: String[]"
            ]
        );
        assert!(help.signatures[0].parameters[2].is_rest);

        let second =
            source.rfind("@Route(\"x\", ").expect("second annotation") + "@Route(\"x\", ".len();
        let help = analysis
            .signature_help(source, second)
            .expect("annotation signature help after an argument");
        assert_eq!(help.active_parameter, 1);
        assert_eq!(
            help.signatures[0].label,
            "@Route(public path: String, public method: String = \"GET\", ...tags: String[])"
        );
    }

    #[test]
    fn returns_signature_help_for_functions_methods_and_constructors() {
        let source = r#"
function convert(value: String): Int { return 1 }
function convert(value: Int): String { return String(value) }
function format(value: String): String { return value }
function format(value: String, width: Int): String { return value }

class Box {
  constructor(value: Int) {}
  method(first: String, optional?: Boolean): void {}
}

const box: Box = new Box(1)
convert("one", )
format("one", )
box.method("one", )
const next = new Box(1)
"#;
        let source_file = parse(source).expect("source should parse");
        let analysis = Analysis::new(source, &source_file);

        let convert_offset = source.find("convert(\"one\", ").unwrap() + "convert(\"one\", ".len();
        let convert = analysis
            .signature_help(source, convert_offset)
            .expect("function signature help");
        assert_eq!(convert.signatures.len(), 2);
        assert_eq!(convert.active_parameter, 1);
        assert!(convert
            .signatures
            .iter()
            .any(|signature| signature.parameters[0].label == "value: String"));

        let format_offset = source.find("format(\"one\", ").unwrap() + "format(\"one\", ".len();
        let format = analysis
            .signature_help(source, format_offset)
            .expect("overloaded function signature help");
        assert_eq!(format.signatures.len(), 2);
        assert_eq!(format.active_signature, 1);
        assert_eq!(format.active_parameter, 1);

        let method_offset =
            source.find("box.method(\"one\", ").unwrap() + "box.method(\"one\", ".len();
        let method = analysis
            .signature_help(source, method_offset)
            .expect("method signature help");
        assert_eq!(method.signatures.len(), 1);
        assert_eq!(method.active_parameter, 1);
        assert_eq!(method.signatures[0].name, "method");
        assert!(method.signatures[0].parameters[1].optional);

        let constructor_offset =
            source.find("const next = new Box(").unwrap() + "const next = new Box(".len();
        let constructor = analysis
            .signature_help(source, constructor_offset)
            .expect("constructor signature help");
        assert_eq!(constructor.signatures.len(), 1);
        assert!(constructor.signatures[0].is_constructor);
        assert_eq!(constructor.signatures[0].name, "Box");
    }

    #[test]
    fn provides_tagged_enum_member_details_completion_and_signature_help() {
        let source = r#"
enum Result<T, E> {
  Ok(value: T),
  Err(error: E),
  Empty(),
}

const value = Result.Ok(1)
"#;
        let source_file = parse(source).expect("source should parse");
        let analysis = Analysis::new(source, &source_file);

        let ok_offset = source.find("Ok(1)").expect("tagged enum member") + 1;
        let ok_word = word_at(source, ok_offset).expect("enum member word");
        let ok_index = analysis
            .resolve_word(&ok_word)
            .expect("resolved enum member");
        assert_eq!(
            analysis.declarations[ok_index].kind,
            super::SymbolKind::EnumMember
        );
        assert_eq!(
            analysis.declarations[ok_index].detail,
            "Result.Ok(value: T)"
        );

        let completion_offset = source.find("Result.").expect("enum receiver") + "Result.".len();
        let labels = analysis
            .completions(source, completion_offset)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        assert!(labels.contains(&"Ok".to_owned()));
        assert!(labels.contains(&"Err".to_owned()));
        assert!(labels.contains(&"Empty".to_owned()));

        let help_offset = source.find("Result.Ok(").expect("tagged enum call") + "Result.Ok(".len();
        let help = analysis
            .signature_help(source, help_offset)
            .expect("tagged enum signature help");
        assert_eq!(
            help.signatures[help.active_signature].label,
            "Result.Ok(value: T)"
        );
        assert_eq!(help.active_parameter, 0);
    }

    #[test]
    fn infers_tagged_enum_and_iteration_binding_types() {
        let source = r#"
enum Result<T, E> {
  Ok(value: T),
  Err(error: E),
}

interface User {
  name: String;
}

interface Resource {
  dispose(): void;
}

const result: Result<Int, String> = Result.Ok(1)
match (result) {
  Result.Ok(value) => value.__complete,
  Result.Err(error) => error.__complete,
}

const users: Array<User> = []
for (const user of users) {
  user.__complete
}

const pending: Array<Promise<User>> = []
for await (const user of pending) {
  user.__complete
}

async function run(): Promise<void> {
  await using resource = new Resource()
  resource.__complete
}
"#;
        let source_file = parse(source).expect("source should parse");
        let analysis = Analysis::new(source, &source_file);

        let value = analysis
            .declarations
            .iter()
            .find(|declaration| declaration.name == "value" && declaration.detail.contains("Int"))
            .expect("tagged enum payload binding");
        assert_eq!(value.type_name.as_deref(), Some("Int"));
        assert_eq!(value.detail, "binding value: Int");

        let error = analysis
            .declarations
            .iter()
            .find(|declaration| {
                declaration.name == "error" && declaration.detail.contains("String")
            })
            .expect("tagged enum error binding");
        assert_eq!(error.type_name.as_deref(), Some("String"));

        let user_bindings = analysis
            .declarations
            .iter()
            .filter(|declaration| declaration.name == "user" && declaration.type_name.is_some())
            .collect::<Vec<_>>();
        assert_eq!(user_bindings.len(), 2);
        assert!(user_bindings
            .iter()
            .all(|declaration| declaration.type_name.as_deref() == Some("User")));

        let resource = analysis
            .declarations
            .iter()
            .find(|declaration| declaration.name == "resource")
            .expect("await using binding");
        assert_eq!(resource.type_name.as_deref(), Some("Resource"));
        assert_eq!(resource.detail, "await using resource: Resource");
        assert!(analysis
            .outline
            .iter()
            .flat_map(|symbol| &symbol.children)
            .any(|symbol| symbol.name == "resource" && symbol.detail == "await using resource"));
    }

    #[ignore = "legacy test superseded by updated language-design.md"]
    #[test]
    fn filters_std_imports_by_type_context_and_offers_static_signatures() {
        let type_only = "import type {  } from \"std/async\";\n";
        let offset = type_only.find('{').unwrap() + 2;
        let completions = std_context_completions(type_only, offset).expect("type completions");
        let labels = completions
            .iter()
            .map(|completion| completion.label.as_str())
            .collect::<Vec<_>>();
        assert!(labels.contains(&"Promise"));
        assert!(labels.contains(&"SettleMode"));
        assert!(labels.contains(&"Timer"));
        assert!(!labels.contains(&"setTimeout"));

        let value_import = "import {  } from \"std/async\";\n";
        let offset = value_import.find('{').unwrap() + 2;
        let completions = std_context_completions(value_import, offset).expect("value completions");
        let labels = completions
            .iter()
            .map(|completion| completion.label.as_str())
            .collect::<Vec<_>>();
        assert!(labels.contains(&"Timer"));
        assert!(!labels.contains(&"setTimeout"));
        assert!(!labels.contains(&"clearTimeout"));
        assert!(!labels.contains(&"setInterval"));
        assert!(!labels.contains(&"clearInterval"));

        let source = concat!(
            "import { Promise } from \"std/async\";\n",
            "import { IteratorResult } from \"std/collections\";\n",
            "const selected = Promise.__complete\n",
            "const resolved = Promise.resolve(1)\n",
            "const yielded = IteratorResult.Yield(1)\n",
        );
        let source_file = parse(source).expect("source should parse");
        let analysis = Analysis::new(source, &source_file);
        let promise_offset = source.find("Promise.__complete").unwrap() + "Promise.".len();
        let labels = analysis
            .completions(source, promise_offset)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        assert!(labels.contains(&"resolve".to_owned()));
        assert!(labels.contains(&"reject".to_owned()));
        assert!(labels.contains(&"all".to_owned()));
        assert!(!labels.contains(&"allSettled".to_owned()));
        assert!(!labels.contains(&"try".to_owned()));

        let resolve_offset = source.find("Promise.resolve(1)").unwrap() + "Promise.resolve(".len();
        let help = analysis
            .signature_help(source, resolve_offset)
            .expect("Promise.resolve signature help");
        assert!(help.signatures[0].label.starts_with("Promise.resolve"));

        let yield_offset =
            source.find("IteratorResult.Yield(").unwrap() + "IteratorResult.Yield(".len();
        let help = analysis
            .signature_help(source, yield_offset)
            .expect("IteratorResult.Yield signature help");
        assert_eq!(help.signatures[0].label, "IteratorResult.Yield(value: T)");
    }

    #[test]
    fn advertises_spec_aligned_promise_static_signatures() {
        let promise = tsp::stdlib::type_contract("Promise").expect("Promise contract");
        for method in promise.members.iter().filter(|member| member.is_static) {
            assert!(
                !method.signature.contains(" | "),
                "Promise.{} must not use the removed union type syntax: {}",
                method.name,
                method.signature
            );
        }

        let reject = promise
            .members
            .iter()
            .find(|method| method.name == "reject" && method.is_static)
            .expect("Promise.reject signature");
        assert!(
            reject.signature.contains("E extends Error = never"),
            "Promise.reject must constrain its rejection type: {}",
            reject.signature
        );
        assert!(!reject.signature.contains("unknown"));

        let resolve_empty = promise
            .members
            .iter()
            .find(|method| {
                method.name == "resolve"
                    && method.is_static
                    && method.signature == "resolve(): Promise<void>"
            })
            .expect("Promise.resolve() signature");
        assert_eq!(resolve_empty.return_type, Some("Promise<void>"));
        assert!(promise.members.iter().any(|method| {
            method.is_static
                && method.signature == "resolve<T>(value: T): Promise<Awaited<T>, AwaitedError<T>>"
        }));

        assert!(!promise
            .members
            .iter()
            .any(|method| method.is_static && method.name == "try"));
        assert!(!promise
            .members
            .iter()
            .any(|method| method.is_static && method.name == "allSettled"));

        let all = promise
            .members
            .iter()
            .filter(|method| method.name == "all" && method.is_static)
            .collect::<Vec<_>>();
        assert_eq!(all.len(), 2, "Promise.all must expose two overloads");
        assert_eq!(
            all[0].signature,
            "all<T, R = void>(values: Iterable<T, R>, mode?: SettleMode.FailFast): Promise<Array<Awaited<T>>, AwaitedError<T>>"
        );
        assert_eq!(
            all[1].signature,
            "all<T, R = void>(values: Iterable<T, R>, mode: SettleMode.AllSettled): Promise<Array<Promise.SettledResult<Awaited<T>, AwaitedError<T>>>, never>"
        );
        assert_eq!(
            all[1].return_type,
            Some("Promise<Array<Promise.SettledResult<Awaited<T>, AwaitedError<T>>>, never>")
        );

        let with_resolvers = promise
            .members
            .iter()
            .find(|method| method.name == "withResolvers" && method.is_static)
            .expect("Promise.withResolvers signature");
        assert_eq!(
            with_resolvers.signature,
            "withResolvers<T = unknown, E extends Error = never>(): Promise.WithResolvers<T, E>"
        );

        let then = promise
            .members
            .iter()
            .filter(|method| method.name == "then" && !method.is_static)
            .collect::<Vec<_>>();
        assert_eq!(then.len(), 3, "Promise.then must expose three overloads");
        assert!(then
            .iter()
            .all(|method| !method.signature.contains("Nullable")));

        let timer = tsp::stdlib::type_contract("Timer").expect("Timer contract");
        for (name, count) in [("sleep", 2), ("timeout", 2), ("interval", 2)] {
            assert_eq!(
                timer
                    .members
                    .iter()
                    .filter(|method| method.name == name && method.is_static)
                    .count(),
                count,
                "Timer.{name} overload count"
            );
        }
    }

    #[ignore = "legacy test superseded by updated language-design.md"]
    #[test]
    fn completes_and_hovers_standard_member_contracts() {
        let source = concat!(
            "import { Array } from \"std/collections\";\n",
            "import { Generator } from \"std/collections\";\n",
            "import { Promise, AbortSignal } from \"std/async\";\n",
            "import { RegExp, Error, Disposable, Hashable, Cloneable } from \"std\";\n",
            "const values: Array<Int> = [];\n",
            "const pending: Promise<Int> = Promise.resolve(1);\n",
            "const regexp: RegExp = value;\n",
            "const signal: AbortSignal = controller.signal;\n",
            "const generator: Generator<Int> = createGenerator();\n",
            "const resource: Disposable = acquire();\n",
            "const hashable: Hashable = key;\n",
            "const cloneable: Cloneable = value;\n",
            "const valuesAt = values.at;\n",
            "const pendingThen = pending.then;\n",
            "const regexpExec = regexp.exec;\n",
            "const signalAborted = signal.aborted;\n",
            "const generatorNext = generator.next;\n",
            "const generatorIterator = generator.iterator;\n",
            "const generatorDispose = generator.dispose;\n",
            "const resourceDispose = resource.dispose;\n",
            "const hash = hashable.hashCode;\n",
            "const clone = cloneable.clone;\n",
            "const all = Promise.all;\n",
            "const called = pending.then(value => value);\n",
            "const picked = values.at(0);\n",
        );
        let source_file = parse(source).expect("standard member source should parse");
        let analysis = Analysis::new(source, &source_file);

        let cases = [
            ("values.at", &["at", "length", "iterator"][..]),
            ("pending.then", &["then", "catch", "finally"][..]),
            ("regexp.exec", &["exec", "test", "source"][..]),
            ("signal.aborted", &["aborted", "reason"][..]),
            ("generator.next", &["next", "iterator", "dispose"][..]),
            ("resource.dispose", &["dispose"][..]),
            ("hashable.hashCode", &["hashCode", "equals"][..]),
            ("cloneable.clone", &["clone"][..]),
            ("Promise.all", &["all", "any", "race", "withResolvers"][..]),
        ];
        for (needle, expected) in cases {
            let offset = source.find(needle).expect("member marker")
                + needle.rfind('.').expect("member separator")
                + 1;
            let labels = analysis
                .completions(source, offset)
                .into_iter()
                .map(|completion| completion.label)
                .collect::<Vec<_>>();
            for label in expected {
                assert!(
                    labels.contains(&(*label).to_owned()),
                    "{needle} completion should contain {label}: {labels:?}"
                );
            }
        }

        for (needle, owner, signature) in [
            (
                "values.at",
                "Array",
                "at(index: Int): Optional<T>",
            ),
            (
                "pending.then",
                "Promise",
                "then<U, V>(onFulfilled: Promise.Handler<T, U>, onRejected: Promise.Handler<E, V>): Promise<Awaited<U | V>, AwaitedError<U | V>>",
            ),
            (
                "regexp.exec",
                "RegExp",
                "exec(text: String): Optional<RegExp.Match>",
            ),
            (
                "signal.aborted",
                "AbortSignal",
                "readonly aborted: Boolean",
            ),
            ("generator.next", "Iterator", "next(): Output"),
            (
                "generator.iterator",
                "Iterable",
                "iterator(): Iterator<T, R, Output>",
            ),
            ("generator.dispose", "Generator", "dispose(): void"),
            ("resource.dispose", "Disposable", "dispose(): R"),
            (
                "hashable.hashCode",
                "Hashable",
                "hashCode(): Int",
            ),
            ("cloneable.clone", "Cloneable", "clone(): Output"),
            (
                "Promise.all",
                "Promise",
                "all<T, R = void>(values: Iterable<T, R>, mode?: SettleMode.FailFast): Promise<Array<Awaited<T>>, AwaitedError<T>>",
            ),
        ] {
            let offset = source.find(needle).expect("member marker")
                + needle.rfind('.').expect("member separator")
                + 1;
            let word = word_at(source, offset).expect("member word");
            let info = analysis.std_word_info(&word).expect("standard member info");
            assert_eq!(info.contract.expect("contract").name, owner);
            assert_eq!(info.member.expect("member").signature, signature);
        }

        let unresolved = source.find("Error").unwrap();
        let word = word_at(source, unresolved).expect("imported standard export");
        let info = analysis.std_word_info(&word).expect("standard export info");
        assert_eq!(info.export.expect("export").name, "Error");

        let then_call = source.find("pending.then(").unwrap() + "pending.then(".len();
        let help = analysis
            .signature_help(source, then_call)
            .expect("Promise.then signature help");
        assert!(help.signatures[0].label.starts_with("Promise.then<U, V>("));
        let at_call = source.find("values.at(").unwrap() + "values.at(".len();
        let help = analysis
            .signature_help(source, at_call)
            .expect("Array.at signature help");
        assert_eq!(
            help.signatures[0].label,
            "Array.at(index: Int): Optional<T>"
        );
    }

    #[test]
    fn scopes_standard_member_contracts_by_imported_identity() {
        let labels_at_member = |source: &str, receiver: &str| {
            let source_file = parse(source).expect("standard member source should parse");
            let analysis = Analysis::new(source, &source_file);
            let marker = format!("{receiver}.");
            let offset = source.rfind(&marker).expect("receiver marker") + marker.len();
            analysis
                .completions(source, offset)
                .into_iter()
                .map(|completion| completion.label)
                .collect::<Vec<_>>()
        };

        let aliased = concat!(
            "import { Array as List } from \"std/collections\";\n",
            "const values: List<Int> = [];\n",
            "values.at\n",
        );
        assert!(labels_at_member(aliased, "values").contains(&"at".to_owned()));

        let qualified = concat!(
            "import * as std from \"std/collections\";\n",
            "const values: std.Array<Int> = [];\n",
            "values.at\n",
        );
        assert!(labels_at_member(qualified, "values").contains(&"at".to_owned()));

        let wrong_module = concat!(
            "import { Array } from \"std\";\n",
            "const values: Array<Int> = [];\n",
            "values.at\n",
        );
        assert!(!labels_at_member(wrong_module, "values").contains(&"at".to_owned()));

        let unimported = concat!(
            "const pending: Promise<Int> = null as Promise<Int>;\n",
            "pending.then\n",
        );
        assert!(!labels_at_member(unimported, "pending").contains(&"then".to_owned()));

        let local_shadow = concat!(
            "class Array<T> { value: T; }\n",
            "const values: Array<Int> = new Array();\n",
            "values.at\n",
        );
        assert!(!labels_at_member(local_shadow, "values").contains(&"at".to_owned()));
    }

    #[test]
    fn recovers_unclosed_calls_for_signature_help() {
        let source = "function greet(name: String, times?: Int): void {}\ngreet(";
        let offset = source.len();
        let (recovered, source_file) =
            parse_recovering(source, offset).expect("source should be recoverable");
        let analysis = Analysis::new(&recovered, &source_file);
        let help = analysis
            .signature_help(&recovered, offset)
            .expect("signature help should survive an unfinished call");
        assert_eq!(
            help.signatures[0].label,
            "function greet(name: String, times?: Int): void"
        );
        assert_eq!(help.active_parameter, 0);
    }

    #[test]
    fn recovers_unclosed_chained_calls_inside_enclosing_delimiters() {
        let source = concat!(
            "class Builder {\n",
            "  setCode(value?: String): this { return this }\n",
            "}\n",
            "function report(diagnostic: Builder): void {}\n",
            "report(\n",
            "  new Builder()\n",
            "    .setCode(\n",
            "  )\n",
            "}\n",
        );
        let offset = source.find(".setCode(").expect("unclosed call") + ".setCode(".len();
        let (recovered, source_file) = parse_recovering_for_path(source, offset, Path::new(""))
            .expect("source should be recoverable");
        assert!(recovered.starts_with(&source[..offset]));
        let analysis = Analysis::new(&recovered, &source_file);
        let help = analysis.signature_help(&recovered, offset).expect(
            "signature help should survive an unclosed chained call inside an enclosing call",
        );
        assert_eq!(help.signatures[0].label, "setCode(value?: String): this");
        assert_eq!(help.active_parameter, 0);
    }

    #[test]
    fn recovers_valid_lines_around_syntax_errors() {
        let source = "const before = 1;\nconst broken = ;\nconst after = 2;\n";
        let (recovered, source_file) =
            parse_recovering_for_path(source, source.len(), Path::new(""))
                .expect("source should be recoverable");
        assert_eq!(recovered.len(), source.len());
        let analysis = Analysis::new(&recovered, &source_file);
        let names = analysis
            .declarations
            .iter()
            .map(|declaration| declaration.name.as_str())
            .collect::<Vec<_>>();
        assert!(names.contains(&"before"));
        assert!(names.contains(&"after"));
        assert!(!names.contains(&"broken"));
    }

    #[test]
    fn recovers_statements_after_an_invalid_open_construct() {
        let source = concat!(
            "const before = 1;\n",
            "class Broken {\n",
            "  value: Int;\n",
            "const after = 2;\n",
        );
        let (recovered, source_file) =
            parse_recovering_for_path(source, source.len(), Path::new(""))
                .expect("source should be recoverable");
        assert!(recovered.len() >= source.len());
        let analysis = Analysis::new(&recovered, &source_file);
        let names = analysis
            .declarations
            .iter()
            .map(|declaration| declaration.name.as_str())
            .collect::<Vec<_>>();
        assert!(names.contains(&"before"));
        assert!(names.contains(&"after"));
        assert!(analysis
            .declarations
            .iter()
            .all(|declaration| declaration.full_span.end <= source.len()));
    }

    #[test]
    fn clamps_recovery_offsets_to_utf8_boundaries() {
        let source = "const value = f(\"中\"";
        let offset = source.find('中').expect("source should contain CJK text") + 1;
        let _ = parse_recovering(source, offset);
    }

    #[test]
    fn distinguishes_reserved_and_contextual_words() {
        assert!(is_reserved_word("class"));
        assert!(is_reserved_word("static"));
        assert!(!is_reserved_word("type"));
        assert!(!is_reserved_word("namespace"));
        assert!(!is_reserved_word("value"));
    }

    #[test]
    fn resolves_qualified_namespace_members_and_exports() {
        let source = r#"
namespace Models {
  export class User {
    name: String;
  }
  class Hidden {}
}
namespace Models {
  export const version = 1;
  export namespace Nested {
    export class Setting {}
  }
}
namespace Models.Admin {
  export class Role {}
}
namespace Service {
  export class Config {}
}
class Service {}
const user: Models.User = new Models.User();
const role: Models.Admin.Role = new Models.Admin.Role();
type Configuration = Service.Config;
type NestedConfiguration = Models.Nested.Setting;
type Missing = Models.Hidden;
"#;
        let source_file = parse(source).expect("source should parse");
        let analysis = Analysis::new(source, &source_file);

        let user_offset = source.find("Models.User").unwrap() + "Models.".len();
        let user_word = word_at(source, user_offset).expect("user word");
        let user = analysis.resolve_word(&user_word).expect("qualified user");
        assert_eq!(analysis.declarations[user].name, "User");

        let role_offset = source.find("Models.Admin.Role").unwrap() + "Models.Admin.".len();
        let role_word = word_at(source, role_offset).expect("role word");
        let role = analysis.resolve_word(&role_word).expect("qualified role");
        assert_eq!(analysis.declarations[role].name, "Role");

        let hidden_offset = source.find("Models.Hidden").unwrap() + "Models.".len();
        let hidden_word = word_at(source, hidden_offset).expect("hidden word");
        assert!(analysis.resolve_word(&hidden_word).is_none());

        let completions = analysis.completions(source, user_offset);
        let labels = completions
            .iter()
            .map(|completion| completion.label.as_str())
            .collect::<Vec<_>>();
        assert!(labels.contains(&"User"));
        assert!(labels.contains(&"version"));
        assert!(labels.contains(&"Admin"));
        assert!(labels.contains(&"Nested"));
        assert!(!labels.contains(&"Hidden"));

        let admin_offset = source.find("Models.Admin.Role").unwrap() + "Models.Admin.".len();
        let completions = analysis.completions(source, admin_offset);
        assert!(completions
            .iter()
            .any(|completion| completion.label == "Role"));

        let nested_offset = source.find("Models.Nested.Setting").unwrap() + "Models.Nested.".len();
        let nested_word = word_at(source, nested_offset).expect("nested word");
        let setting = analysis
            .resolve_word(&nested_word)
            .expect("nested namespace member");
        assert_eq!(analysis.declarations[setting].name, "Setting");
        let completions = analysis.completions(source, nested_offset);
        assert!(completions
            .iter()
            .any(|completion| completion.label == "Setting"));

        let config_offset = source.find("Service.Config").unwrap() + "Service.".len();
        let config_word = word_at(source, config_offset).expect("config word");
        let config = analysis
            .resolve_word(&config_word)
            .expect("merged namespace member");
        assert_eq!(analysis.declarations[config].name, "Config");

        let references = analysis.references(source, user, true);
        assert_eq!(references.len(), 3);
    }

    #[ignore = "legacy test superseded by updated language-design.md"]
    #[test]
    fn completes_std_imports_namespaces_and_prelude_boundary() {
        for (specifier, expected, expected_kind) in [
            ("std", "Int", 7),
            ("std", "Optional", 7),
            ("std/operator", "Addition", 8),
            ("std/collections", "Array", 7),
            ("std/async", "Promise", 7),
            ("std/async", "Timer", 7),
            ("std/math", "absolute", 6),
            ("std/time", "Date", 7),
            ("std/encoding", "Json", 6),
            ("std/encoding", "TextEncoding", 7),
            ("std/process", "Process", 7),
            ("std/process", "Console", 6),
            ("std/ast", "TypeNode", 8),
            ("std/ast", "createIdentifier", 6),
        ] {
            let source = format!("import {{  }} from \"{specifier}\";\n");
            let source_file = parse(&source).expect("std import should parse");
            let analysis = Analysis::new(&source, &source_file);
            let offset = source.find('{').unwrap() + 1;
            let completion = analysis
                .completions(&source, offset)
                .into_iter()
                .find(|completion| completion.label == expected)
                .unwrap_or_else(|| panic!("missing `{expected}` for `{specifier}`"));
            assert_eq!(completion.kind, expected_kind, "{specifier}::{expected}");
            assert!(completion.detail.contains(specifier));
        }

        let source = "import {  } from \"std\";\n";
        let source_file = parse(source).expect("std import should parse");
        let analysis = Analysis::new(source, &source_file);
        let labels = analysis
            .completions(source, source.find('{').unwrap() + 1)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        assert!(labels.contains(&"Error".to_owned()));
        assert!(!labels.contains(&"Array".to_owned()));
        assert!(!labels.contains(&"Addition".to_owned()));
        assert!(!labels.contains(&"Ordering".to_owned()));

        let source = "import * as Std from \"std/collections\";\nStd.Arr";
        let source_file = parse(source).expect("namespace import should parse");
        let analysis = Analysis::new(source, &source_file);
        let offset = source.find("Std.Arr").unwrap() + "Std.".len();
        let completion = analysis
            .completions(source, offset)
            .into_iter()
            .find(|completion| completion.label == "Array")
            .expect("std namespace member completion");
        assert_eq!(completion.kind, 7);
        assert!(completion.detail.contains("std/collections"));

        let source = "import * as Std from \"std/unknown\";\nStd.Arr";
        let source_file = parse(source).expect("unknown std import should parse");
        let analysis = Analysis::new(source, &source_file);
        let offset = source.find("Std.Arr").unwrap() + "Std.".len();
        assert!(analysis.completions(source, offset).is_empty());
    }

    #[test]
    fn completes_hovers_and_classifies_std_enum_members() {
        let source = concat!(
            "import { Ordering } from \"std/operator\";\n",
            "import * as Std from \"std/operator\";\n",
            "const direct = Ordering.Le\n",
            "const qualified = Std.Ordering.Le\n",
            "const value = Ordering.Less;\n",
        );
        let source_file = parse(source).expect("std enum source should parse");
        let analysis = Analysis::new(source, &source_file);

        for needle in ["Ordering.Le", "Std.Ordering.Le"] {
            let offset = source.find(needle).unwrap() + needle.len();
            let labels = analysis
                .completions(source, offset)
                .into_iter()
                .map(|completion| completion.label)
                .collect::<Vec<_>>();
            assert_eq!(labels, vec!["Less"]);
        }

        let offset = source.rfind("Less").unwrap();
        let word = word_at(source, offset).expect("enum member word");
        let info = analysis.std_word_info(&word).expect("std enum member info");
        assert_eq!(info.module, "std/operator");
        assert_eq!(info.enum_name.as_deref(), Some("Ordering"));
        assert_eq!(info.enum_member.map(|member| member.name), Some("Less"));

        let token = analysis
            .semantic_tokens(source)
            .into_iter()
            .find(|token| token.span.start == offset)
            .expect("enum member semantic token");
        assert_eq!(
            token.token_type,
            crate::analysis::SemanticTokenType::EnumMember
        );
    }

    #[test]
    fn classifies_std_namespace_imports_and_references_as_namespaces() {
        let source = concat!(
            "import { Console } from \"std/process\"\n",
            "import { Json, Base64, TextEncoding } from \"std/encoding\"\n",
            "Console.info(\"hi\")\n",
            "const parsed = Json.parse(\"{}\")\n",
            "const encoded = Base64.encode([1])\n",
            "const encoding = TextEncoding.Utf8\n",
        );
        let source_file = parse(source).expect("std namespace source should parse");
        let analysis = Analysis::new(source, &source_file);
        let tokens = analysis.semantic_tokens(source);

        for name in ["Console", "Json", "Base64", "TextEncoding"] {
            let starts = source
                .match_indices(name)
                .map(|(offset, _)| offset)
                .collect::<Vec<_>>();
            assert_eq!(starts.len(), 2, "expected import and reference for {name}");
            for start in starts {
                assert!(
                    tokens.iter().any(|token| {
                        token.span.start == start
                            && token.token_type == SemanticTokenType::Namespace
                    }),
                    "missing namespace token for {name} at {start}"
                );
            }
        }
    }

    #[test]
    fn union_type_alias_alternatives_are_type_references_in_the_editor() {
        let source = concat!(
            "import { Optional } from 'std/types'\n",
            "class Model {}\n",
            "type Scalar = Model | Int\n",
            "enum Code { First, Second }\n",
            "const sample = Optional.Undefined\n",
            "const other = Scalar.Model\n",
        );
        let syntax = parse(source).unwrap();
        let analysis = Analysis::new(source, &syntax);
        let word = word_at(source, source.find("Model |").unwrap()).unwrap();
        let declaration = &analysis.declarations[analysis.resolve_word(&word).unwrap()];
        assert_eq!(declaration.kind, super::SymbolKind::Class);
        assert_eq!(declaration.name, "Model");
        let scalar = analysis
            .outline
            .iter()
            .find(|symbol| symbol.name == "Scalar")
            .unwrap();
        assert!(scalar.children.is_empty());
        let code = analysis
            .outline
            .iter()
            .find(|symbol| symbol.name == "Code")
            .unwrap();
        assert_eq!(code.children.len(), 2);
        for (receiver, name) in [("Optional.", "Undefined"), ("Scalar.", "Model")] {
            let offset = source.find(receiver).unwrap() + receiver.len();
            let member = word_at(source, offset + 1).unwrap();
            assert!(analysis.std_word_info(&member).is_none());
            assert!(analysis.resolve_word(&member).is_none());
            assert!(!analysis
                .completions(source, offset)
                .iter()
                .any(|item| item.label == name));
        }
    }

    #[test]
    fn completes_std_module_specifiers() {
        let source = "import { Value } from \"std\";\n";
        let source_file = parse(source).expect("std import should parse");
        let analysis = Analysis::new(source, &source_file);
        let offset = source.find("\"std\"").unwrap() + 1 + "std".len();
        let completions = analysis.completions(source, offset);
        assert!(completions
            .iter()
            .any(|completion| { completion.label == "std/collections" && completion.kind == 9 }));
        assert!(completions
            .iter()
            .any(|completion| completion.label == "std/ast"));
        assert!(completions
            .iter()
            .any(|completion| completion.label == "std/operator" && completion.kind == 9));

        let source = "export { Value } from \"std/async\";\n";
        let source_file = parse(source).expect("std export should parse");
        let analysis = Analysis::new(source, &source_file);
        let offset = source.find("\"std/async\"").unwrap() + 1 + "std/a".len();
        let completions = analysis.completions(source, offset);
        assert!(completions
            .iter()
            .any(|completion| completion.label == "std/async"));

        let source = "import {  } from \"std/unknown\";\n";
        let source_file = parse(source).expect("unknown std import should parse");
        let analysis = Analysis::new(source, &source_file);
        assert!(analysis
            .completions(source, source.find('{').unwrap() + 1)
            .is_empty());
    }

    #[ignore = "legacy test superseded by updated language-design.md"]
    #[test]
    fn direct_completions_use_parsed_prelude_class_declarations() {
        let source = "const value = 1\n";
        let source_file = parse(source).expect("prelude completion source should parse");
        let analysis = Analysis::new(source, &source_file);
        let completions = analysis.completions(source, source.len());

        for name in ["Int", "Float", "String", "Boolean", "Object", "RegExp"] {
            let matches = completions
                .iter()
                .filter(|completion| completion.label == name)
                .collect::<Vec<_>>();
            assert_eq!(matches.len(), 1, "{name}: {completions:#?}");
            assert_eq!(matches[0].kind, SymbolKind::Class.completion_kind());
            assert_eq!(matches[0].detail, format!("class {name}"));
        }

        let source = "const String = 1\n";
        let source_file = parse(source).expect("shadowing source should parse");
        let analysis = Analysis::new(source, &source_file);
        let matches = analysis
            .completions(source, source.len())
            .into_iter()
            .filter(|completion| completion.label == "String")
            .collect::<Vec<_>>();
        assert_eq!(matches.len(), 1, "{matches:#?}");
        assert_ne!(matches[0].kind, SymbolKind::Class.completion_kind());
        assert_ne!(matches[0].detail, "class String");
    }

    #[test]
    fn completes_std_module_prefixes_for_static_side_effect_dynamic_and_export_forms() {
        for (source, marker, expected) in [
            (
                "import { Value } from \"s\";\n",
                "from \"s",
                "std/collections",
            ),
            ("import { Value } from \"st\";\n", "from \"st", "std"),
            ("import \"std/c\";\n", "\"std/c", "std/collections"),
            (
                "const loaded = import(\"std/a\");\n",
                "\"std/a",
                "std/async",
            ),
            ("export { } from \"s\";\n", "from \"s", "std"),
        ] {
            let source_file = parse(source).expect("std module context should parse");
            let analysis = Analysis::new(source, &source_file);
            let offset = source.find(marker).expect("marker") + marker.len();
            let completions = analysis.completions(source, offset);
            assert!(
                completions
                    .iter()
                    .any(|completion| completion.label == expected),
                "missing `{expected}` in `{source}`"
            );
        }

        for (source, expected) in [
            ("import \"std/collections\";\n", "std/collections"),
            ("const loaded = import(\"std/ast\");\n", "std/ast"),
            ("export { } from \"std/async\";\n", "std/async"),
        ] {
            let offset = source.find("\"std").expect("specifier") + 2;
            let specifier = module_specifier_at(source, offset).expect("module context");
            assert_eq!(specifier.value, expected);
        }
    }

    #[test]
    fn indexes_quote_syntax_and_interpolations() {
        let source = concat!(
            "class PlainOnly {}\n",
            "class Interpolated {}\n",
            "const members = []\n",
            "const plain: TypeNode = quote { PlainOnly }\n",
            "const node: ClassDeclaration = quote { class ${Interpolated} { ${...members} } }\n",
        );
        let source_file = parse(source).expect("quote source should parse");
        let analysis = Analysis::new(source, &source_file);

        let plain_offset = source.match_indices("PlainOnly").nth(1).unwrap().0;
        let interpolation_offset = source.match_indices("Interpolated").nth(1).unwrap().0;
        let spread_offset = source.match_indices("members").nth(1).unwrap().0;

        assert!(analysis.is_quote_syntax(plain_offset));
        assert!(!analysis.is_quote_syntax(interpolation_offset));
        assert!(!analysis.is_quote_syntax(spread_offset));
        assert_eq!(
            analysis
                .navigation_word_at(source, plain_offset)
                .expect("quoted word")
                .text,
            "PlainOnly"
        );
        assert_eq!(
            analysis
                .navigation_word_at(source, interpolation_offset)
                .expect("interpolation word")
                .text,
            "Interpolated"
        );
        assert_eq!(
            analysis
                .navigation_word_at(source, spread_offset)
                .expect("spread word")
                .text,
            "members"
        );

        let plain_index = analysis
            .declarations
            .iter()
            .position(|declaration| {
                declaration.name == "PlainOnly" && declaration.kind == SymbolKind::Class
            })
            .expect("PlainOnly declaration");
        assert_eq!(
            analysis.references(source, plain_index, true),
            vec![
                analysis.declarations[plain_index].span,
                Span::new(plain_offset, plain_offset + "PlainOnly".len()),
            ]
        );

        let interpolated_index = analysis
            .declarations
            .iter()
            .position(|declaration| {
                declaration.name == "Interpolated" && declaration.kind == SymbolKind::Class
            })
            .expect("Interpolated declaration");
        assert_eq!(
            analysis.references(source, interpolated_index, true).len(),
            2
        );

        let tokens = analysis.semantic_tokens(source);
        assert!(tokens.iter().any(|token| {
            token.span.start == plain_offset && token.token_type == SemanticTokenType::Class
        }));
        assert!(tokens.iter().any(|token| {
            token.span.start == interpolation_offset && token.token_type == SemanticTokenType::Class
        }));
        assert!(tokens.iter().any(|token| {
            token.span.start == spread_offset && token.token_type == SemanticTokenType::Variable
        }));
    }

    #[test]
    fn scopes_quote_local_declarations_and_keeps_module_scope_isolated() {
        let source = concat!(
            "class User { name: String = \"\" }\n",
            "function helper(): void {}\n",
            "macro Test(): ExportDeclaration {\n",
            "  return quote {\n",
            "    class User { age: Int = 0 }\n",
            "    function helper(x: String): void {}\n",
            "    function test(text: String) {\n",
            "      const u: User = new User()\n",
            "      u.\n",
            "      helper(text)\n",
            "    }\n",
            "  }\n",
            "}\n",
        );
        let (analysis_source, source_file) =
            parse_recovering_for_path(source, source.len(), Path::new("quote-shadow.tsp"))
                .expect("recovering quote source");
        let analysis = Analysis::new(&analysis_source, &source_file);

        let module_user = analysis
            .declarations
            .iter()
            .position(|declaration| {
                declaration.name == "User"
                    && declaration.kind == SymbolKind::Class
                    && declaration.quote_scope.is_none()
            })
            .expect("module User");
        let quote_user = analysis
            .declarations
            .iter()
            .position(|declaration| {
                declaration.name == "User"
                    && declaration.kind == SymbolKind::Class
                    && declaration.quote_scope.is_some()
            })
            .expect("quote User");
        assert_eq!(
            analysis.references(&analysis_source, module_user, true),
            vec![analysis.declarations[module_user].span]
        );

        let quote_offset = source.find("new User()").unwrap() + "new ".len();
        let word = analysis
            .navigation_word_at(&analysis_source, quote_offset)
            .expect("quoted User word");
        assert_eq!(analysis.resolve_word(&word), Some(quote_user));

        let completion_offset = source.find("u.").unwrap() + "u.".len();
        let labels = analysis
            .completions(&analysis_source, completion_offset)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        assert!(labels.iter().any(|label| label == "age"), "{labels:?}");
        assert!(!labels.iter().any(|label| label == "name"), "{labels:?}");

        let helper_call = source.find("helper(text)").unwrap() + "helper(".len();
        let signature = analysis
            .signature_help(&analysis_source, helper_call)
            .expect("quoted helper signature");
        assert!(
            signature.signatures[0].label.contains("x: String"),
            "{:?}",
            signature.signatures[0].label
        );
    }

    #[test]
    fn recovers_incomplete_quote_bodies_for_navigation_and_tokens() {
        let source = concat!(
            "import { Console } from \"std/process\"\n",
            "macro Test(node: FunctionDeclaration): ExportDeclaration {\n",
            "  return quote {\n",
            "    export function test(text: String) {\n",
            "      Console.info(message: text + \"Hello\")\n",
            "    }\n",
            "  }\n",
            "}\n",
        );
        let (analysis_source, source_file) =
            parse_recovering_for_path(source, source.len(), Path::new("quote-recover.tsp"))
                .expect("recovering quote source");
        let analysis = Analysis::new(&analysis_source, &source_file);

        let quoted_test = analysis
            .declarations
            .iter()
            .find(|declaration| declaration.name == "test" && declaration.quote_scope.is_some())
            .expect("recovered quoted function");
        assert_eq!(quoted_test.kind, SymbolKind::Function);
        assert!(analysis.outline.iter().all(|symbol| symbol.name != "test"));

        let text_offset = source.find("text + \"Hello\"").unwrap();
        assert!(analysis.quote_scope_at(text_offset).is_some());
        let word = analysis
            .navigation_word_at(&analysis_source, text_offset)
            .expect("quoted text word");
        let resolved = analysis
            .resolve_word(&word)
            .expect("quoted parameter resolution");
        assert_eq!(analysis.declarations[resolved].name, "text");
        assert!(analysis.declarations[resolved].quote_scope.is_some());

        let tokens = analysis.semantic_tokens(&analysis_source);
        assert!(tokens.iter().any(|token| {
            token.token_type == SemanticTokenType::Function
                && token.span.start == source.find("function test").unwrap() + "function ".len()
        }));
        assert!(tokens.iter().any(|token| {
            token.token_type == SemanticTokenType::Parameter && token.span.start == text_offset
        }));
    }

    #[test]
    fn recovers_unfinished_quote_member_completion_scope() {
        let source = concat!(
            "class User { name: String = \"\" }\n",
            "macro Test(): ExportDeclaration {\n",
            "  return quote {\n",
            "    class User { age: Int = 0 }\n",
            "    function test(u: User) {\n",
            "      u.\n",
            "    }\n",
            "  }\n",
            "}\n",
        );
        let (analysis_source, source_file) =
            parse_recovering_for_path(source, source.len(), Path::new("quote-incomplete.tsp"))
                .expect("recovering quote source");
        let analysis = Analysis::new(&analysis_source, &source_file);
        let receiver_offset = source.find("u.").unwrap();
        let offset = receiver_offset + "u.".len();
        assert!(analysis.quote_scope_at(offset).is_some());
        let word = analysis
            .navigation_word_at(&analysis_source, receiver_offset)
            .expect("quoted receiver word");
        assert!(word.quote_scope.is_some());
        let labels = analysis
            .completions(&analysis_source, offset)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        assert!(labels.iter().any(|label| label == "age"), "{labels:?}");
        assert!(!labels.iter().any(|label| label == "name"), "{labels:?}");
    }

    #[test]
    fn indexes_annotations_and_macros_with_independent_identities() {
        let source = concat!(
            "import { Architecture, Evaluation, Inherited, Platform, Repeatable, Retention, Target } from \"std\"\n",
            "annotation __tsp_completion {}\n",
            "annotation Marker { constructor() {} }\n",
            "macro Rewrite(declaration: ClassDeclaration): ClassDeclaration {\n",
            "  return declaration\n",
            "}\n",
            "@Marker\n",
            "@Rewrite\n",
            "class Decorated {}\n",
            "@__tsp_completion\n",
            "class Pending {}\n",
        );
        let source_file = parse(source).expect("annotation and macro source should parse");
        let analysis = Analysis::new(source, &source_file);

        let marker = analysis
            .declarations
            .iter()
            .find(|declaration| declaration.name == "Marker")
            .expect("annotation declaration");
        assert_eq!(marker.kind, SymbolKind::Annotation);
        assert_eq!(marker.kind.lsp_kind(), 27);
        let rewrite = analysis
            .declarations
            .iter()
            .find(|declaration| declaration.name == "Rewrite")
            .expect("macro declaration");
        assert_eq!(rewrite.kind, SymbolKind::Macro);
        assert_eq!(rewrite.kind.lsp_kind(), 28);

        let marker_outline = analysis
            .outline
            .iter()
            .find(|symbol| symbol.name == "Marker")
            .expect("annotation outline");
        assert_eq!(marker_outline.kind, SymbolKind::Annotation);
        let rewrite_outline = analysis
            .outline
            .iter()
            .find(|symbol| symbol.name == "Rewrite")
            .expect("macro outline");
        assert_eq!(rewrite_outline.kind, SymbolKind::Macro);

        let marker_declaration = source.find("Marker").unwrap();
        let marker_use = source.find("@Marker").unwrap() + 1;
        let rewrite_declaration = source.find("Rewrite").unwrap();
        let rewrite_use = source.find("@Rewrite").unwrap() + 1;
        let tokens = analysis.semantic_tokens(source);
        for (offset, token_type) in [
            (marker_declaration, SemanticTokenType::Annotation),
            (marker_use, SemanticTokenType::Annotation),
            (rewrite_declaration, SemanticTokenType::Macro),
            (rewrite_use, SemanticTokenType::Macro),
        ] {
            assert!(
                tokens
                    .iter()
                    .any(|token| token.span.start == offset && token.token_type == token_type),
                "missing semantic token at {offset}"
            );
        }

        let completion_offset = source.find("@__tsp_completion").unwrap() + 1;
        let labels = analysis
            .completions(source, completion_offset)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        for expected in [
            "Marker",
            "Rewrite",
            "Target",
            "Retention",
            "Repeatable",
            "Inherited",
            "Evaluation",
            "Platform",
            "Architecture",
        ] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing `@{expected}` completion in {labels:?}"
            );
        }
        assert!(!labels.iter().any(|label| label == "Decorated"));

        let unimported = concat!(
            "annotation __tsp_completion {}\n",
            "@__tsp_completion\n",
            "class Pending {}\n",
        );
        let source_file = parse(unimported).expect("unimported builtin source should parse");
        let analysis = Analysis::new(unimported, &source_file);
        let completion_offset = unimported.find("@__tsp_completion").unwrap() + 1;
        let labels = analysis
            .completions(unimported, completion_offset)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        assert!(!labels.iter().any(|label| label == "Target"));
        assert!(!labels.iter().any(|label| label == "Transparent"));
    }

    #[test]
    fn exposes_the_std_ast_macro_context_contract() {
        let source = concat!(
            "import { useMacroContext } from \"std/ast\"\n",
            "macro M(declaration: TypeNode, diagnostic: Diagnostic): TypeNode {\n",
            "  const context = useMacroContext()\n",
            "  const checker = context.getTypeChecker()\n",
            "  const sourceFile = context.getSourceFile()\n",
            "  context.report(diagnostic)\n",
            "  checker.getTypeOf(declaration)\n",
            "  return declaration\n",
            "}\n",
        );
        let source_file = parse(source).expect("macro context source should parse");
        let analysis = Analysis::new(source, &source_file);

        for (name, expected_type) in [
            ("context", "MacroContext"),
            ("checker", "TypeChecker"),
            ("sourceFile", "SourceFile"),
        ] {
            let declaration = analysis
                .declarations
                .iter()
                .find(|declaration| declaration.name == name)
                .unwrap_or_else(|| panic!("missing `{name}` declaration"));
            assert_eq!(
                declaration.type_name.as_deref(),
                Some(expected_type),
                "{name}"
            );
        }

        let member_offset = source.find("context.getTypeChecker").unwrap() + "context.".len();
        let labels = analysis
            .completions(source, member_offset)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        for expected in ["getTypeChecker", "getSourceFile", "report"] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing MacroContext member `{expected}` in {labels:?}"
            );
        }
        assert_eq!(
            labels
                .iter()
                .filter(|label| ["getTypeChecker", "getSourceFile", "report",]
                    .iter()
                    .any(|name| label == name))
                .count(),
            3,
            "MacroContext must expose only its confirmed members: {labels:?}"
        );

        let checker_member_offset = source.find("checker.getTypeOf").unwrap() + "checker.".len();
        let checker_labels = analysis
            .completions(source, checker_member_offset)
            .into_iter()
            .map(|completion| completion.label)
            .collect::<Vec<_>>();
        assert_eq!(checker_labels, ["getTypeOf", "getTypeOfName"]);

        let use_context_call = source.find("useMacroContext(").unwrap() + "useMacroContext(".len();
        let help = analysis
            .signature_help(source, use_context_call)
            .expect("useMacroContext signature help");
        assert_eq!(help.signatures[0].label, "useMacroContext(): MacroContext");
        assert_eq!(
            help.signatures[0].return_type.as_deref(),
            Some("MacroContext")
        );

        let report_call = source.find("context.report(").unwrap() + "context.report(".len();
        let help = analysis
            .signature_help(source, report_call)
            .expect("MacroContext.report signature help");
        assert_eq!(
            help.signatures[0].label,
            "MacroContext.report(diagnostic: Diagnostic): void"
        );
        assert_eq!(help.signatures[0].return_type.as_deref(), Some("void"));

        let checker_use = source.find("context.getTypeChecker").unwrap() + "context.".len();
        let word = word_at(source, checker_use).expect("getTypeChecker word");
        let info = analysis
            .std_word_info(&word)
            .and_then(|info| info.ast_member)
            .expect("MacroContext.getTypeChecker info");
        assert_eq!(info.contract_name, "MacroContext");
        assert_eq!(info.signature, "getTypeChecker(): TypeChecker");
        assert_eq!(info.return_type, "TypeChecker");

        let type_of_use = source.find("checker.getTypeOf").unwrap() + "checker.".len();
        let word = word_at(source, type_of_use).expect("getTypeOf word");
        let info = analysis
            .std_word_info(&word)
            .and_then(|info| info.ast_member)
            .expect("TypeChecker.getTypeOf info");
        assert_eq!(info.contract_name, "TypeChecker");
        assert_eq!(info.signature, "getTypeOf(value: unknown): Type");
        assert_eq!(info.return_type, "Type");

        let extra_member_offset = source.find("context.report").unwrap() + "context.".len();
        let extra_member_completions = analysis
            .completions(source, extra_member_offset)
            .into_iter()
            .any(|completion| completion.label == "getText");
        assert!(
            !extra_member_completions,
            "members returned by confirmed MacroContext methods are not public MacroContext members"
        );
    }

    #[test]
    fn indexes_values_and_type_queries_for_dynamic_imports() {
        let source = concat!(
            "const loaded = import(\"./module\")\n",
            "type Loaded = typeof import(\"./module\")\n",
            "const missing = import(\"./missing\")\n",
        );
        let source_file = parse(source).expect("dynamic imports should parse");
        let analysis = Analysis::new(source, &source_file);

        let references = analysis
            .module_references
            .iter()
            .map(|reference| {
                (
                    reference.source.as_str(),
                    reference.is_type_only,
                    reference.is_dynamic,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            references,
            vec![
                ("./module", false, true),
                ("./module", true, true),
                ("./missing", false, true),
            ]
        );
    }

    #[test]
    fn keyword_documentation_covers_every_lexer_keyword_in_both_locales() {
        const ALL_KEYWORDS: &[&str] = &[
            "abstract",
            "annotation",
            "as",
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "constructor",
            "continue",
            "debugger",
            "default",
            "declare",
            "delete",
            "do",
            "else",
            "enum",
            "export",
            "extends",
            "false",
            "finally",
            "for",
            "from",
            "function",
            "get",
            "if",
            "implements",
            "import",
            "in",
            "infer",
            "instanceof",
            "interface",
            "let",
            "macro",
            "match",
            "namespace",
            "never",
            "new",
            "null",
            "of",
            "private",
            "protected",
            "public",
            "quote",
            "readonly",
            "return",
            "set",
            "static",
            "super",
            "switch",
            "this",
            "throw",
            "true",
            "try",
            "type",
            "typeof",
            "undefined",
            "unknown",
            "using",
            "var",
            "void",
            "while",
            "with",
            "yield",
        ];
        assert_eq!(ALL_KEYWORDS.len(), 66);
        for keyword in ALL_KEYWORDS {
            assert!(
                tsp::lexer::Keyword::from_word(keyword).is_some(),
                "`{keyword}` is not a lexer keyword"
            );
            for locale in [Locale::En, Locale::Zh] {
                let documentation = keyword_documentation_for(keyword, locale)
                    .unwrap_or_else(|| panic!("missing {locale:?} documentation for `{keyword}`"));
                assert!(
                    !documentation.trim().is_empty(),
                    "empty {locale:?} documentation for `{keyword}`"
                );
            }
        }
    }

    #[test]
    fn keyword_documentation_for_selects_locale() {
        for (keyword, english, chinese) in [
            ("default", "default export", "默认导出"),
            ("declare", "declaration context", "声明上下文"),
            ("readonly", "readonly", "只读"),
            ("type", "type alias", "类型别名"),
            ("async", "async function", "异步函数"),
            ("static", "class itself", "类本身"),
        ] {
            let english_documentation = keyword_documentation_for(keyword, Locale::En)
                .unwrap_or_else(|| panic!("missing English documentation for `{keyword}`"));
            let chinese_documentation = keyword_documentation_for(keyword, Locale::Zh)
                .unwrap_or_else(|| panic!("missing Chinese documentation for `{keyword}`"));
            assert!(
                english_documentation.contains(english),
                "unexpected English documentation for `{keyword}`: {english_documentation}"
            );
            assert!(
                chinese_documentation.contains(chinese),
                "unexpected Chinese documentation for `{keyword}`: {chinese_documentation}"
            );
            assert_ne!(english_documentation, chinese_documentation);
        }
    }
}
