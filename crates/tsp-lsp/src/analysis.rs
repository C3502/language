use std::collections::HashSet;
use tsp::ast::*;
use tsp::lexer::{self, Punctuation, TokenKind};
use tsp::Span;

pub fn parse_recovering(source: &str, offset: usize) -> Option<(String, SourceFile)> {
    if let Ok(source_file) = tsp::parse(source) {
        return Some((source.to_owned(), source_file));
    }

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

    let offset = offset.min(source.len());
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
    tsp::parse(&recovered)
        .ok()
        .map(|source_file| (recovered, source_file))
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
}

#[derive(Debug, Clone)]
pub struct Completion {
    pub label: String,
    pub kind: u8,
    pub detail: String,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureParameter {
    pub label: String,
    pub optional: bool,
    pub is_rest: bool,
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

#[derive(Debug, Clone, Default)]
pub struct Analysis {
    pub declarations: Vec<Declaration>,
    pub signatures: Vec<Signature>,
    pub exports: Vec<ExportBinding>,
    pub outline: Vec<OutlineSymbol>,
    pub folding_ranges: Vec<FoldingRange>,
    pub module_references: Vec<ModuleReference>,
}

impl Analysis {
    pub fn new(source: &str, source_file: &SourceFile) -> Self {
        let mut builder = IndexBuilder {
            source,
            declarations: Vec::new(),
            signatures: Vec::new(),
        };
        builder.visit_statements(&source_file.statements, source_file.span, None);
        let exports = build_exports(&source_file.statements, &builder.declarations);
        let mut module_references = Vec::new();
        collect_module_references(&source_file.statements, &mut module_references);
        Self {
            declarations: builder.declarations,
            signatures: builder.signatures,
            exports,
            outline: build_outline(source, &source_file.statements),
            folding_ranges: build_folding_ranges(source),
            module_references,
        }
    }

    pub fn declaration_index_at(&self, offset: usize) -> Option<usize> {
        self.declarations
            .iter()
            .enumerate()
            .filter(|(_, declaration)| {
                declaration.span.start <= offset && offset < declaration.span.end
            })
            .min_by_key(|(_, declaration)| declaration.span.len())
            .map(|(index, _)| index)
    }

    pub fn resolve_word(&self, word: &Word) -> Option<usize> {
        if let Some(index) = self.declaration_index_at(word.span.start) {
            if self.declarations[index].name == word.text {
                return Some(index);
            }
        }

        if word.member {
            let container = word
                .receiver
                .as_deref()
                .and_then(|receiver| self.resolve_name(receiver, word.span.start, false, None))
                .map(|index| {
                    let declaration = &self.declarations[index];
                    declaration
                        .type_name
                        .clone()
                        .unwrap_or_else(|| declaration.name.clone())
                });
            self.resolve_name(&word.text, word.span.start, true, container.as_deref())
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
            self.resolve_member(name, offset, container)
        } else {
            self.resolve_lexical(name, offset)
        }
    }

    pub fn references(&self, source: &str, target: usize, include_declaration: bool) -> Vec<Span> {
        let Some(declaration) = self.declarations.get(target) else {
            return Vec::new();
        };
        let mut spans = Vec::new();
        for word in words(source) {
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

    pub fn completions(&self, source: &str, offset: usize) -> Vec<Completion> {
        let prefix_start = word_prefix_start(source, offset);
        let prefix = &source[prefix_start..offset];
        let (member, receiver) = completion_receiver(source, prefix_start);

        let mut completions = Vec::new();
        let mut seen = HashSet::new();

        if member {
            let container = receiver.and_then(|receiver| {
                if receiver == "this" || receiver == "super" {
                    self.enclosing_container(offset)
                } else {
                    self.resolve_name(&receiver, offset, false, None)
                        .map(|index| {
                            let declaration = &self.declarations[index];
                            declaration
                                .type_name
                                .clone()
                                .unwrap_or_else(|| declaration.name.clone())
                        })
                        .or(Some(receiver))
                }
            });
            for declaration in &self.declarations {
                if !declaration.member
                    || !declaration.name.starts_with(prefix)
                    || !member_matches(declaration, offset, container.as_deref())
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
        } else {
            for declaration in &self.declarations {
                if !declaration.lexical
                    || !declaration.scope.contains(offset)
                    || !declaration.name.starts_with(prefix)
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
            for builtin in BUILTINS {
                if builtin.starts_with(prefix) && seen.insert((*builtin).to_owned()) {
                    completions.push(Completion {
                        label: (*builtin).to_owned(),
                        kind: 7,
                        detail: "built-in type or value".to_owned(),
                    });
                }
            }
        }

        completions.sort_by(|left, right| left.label.cmp(&right.label));
        completions
    }

    pub fn signature_help(&self, source: &str, offset: usize) -> Option<SignatureHelp> {
        let tokens = lexer::tokenize(source).ok()?;
        let call = call_context(&tokens, offset)?;
        let declaration_index = if call.member {
            let container = match call.receiver.as_deref() {
                Some("this" | "super") | None => self.enclosing_container(offset),
                Some(receiver) => self
                    .resolve_name(receiver, offset, false, None)
                    .map(|index| {
                        let declaration = &self.declarations[index];
                        declaration
                            .type_name
                            .clone()
                            .unwrap_or_else(|| declaration.name.clone())
                    }),
            };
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
        let mut signatures = if matches!(declaration.kind, SymbolKind::Class) {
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
                            && signature.container == declaration.container)
                })
                .cloned()
                .collect();
        }
        if signatures.is_empty() {
            return None;
        }

        let active_signature = signatures
            .iter()
            .position(|signature| signature_accepts(signature, call.active_parameter))
            .unwrap_or(0);
        Some(SignatureHelp {
            active_signature,
            active_parameter: call.active_parameter,
            signatures,
        })
    }

    fn resolve_lexical(&self, name: &str, offset: usize) -> Option<usize> {
        let mut candidates = self
            .declarations
            .iter()
            .enumerate()
            .filter(|(_, declaration)| {
                declaration.lexical
                    && declaration.name == name
                    && declaration.scope.contains(offset)
            })
            .collect::<Vec<_>>();

        candidates.sort_by_key(|(_, declaration)| {
            let contains = declaration.span.contains(offset);
            let before = declaration.span.start <= offset;
            (
                !contains,
                declaration.scope.len(),
                !before,
                usize::MAX - declaration.span.start.min(usize::MAX - 1),
            )
        });
        candidates.first().map(|(index, _)| *index)
    }

    fn resolve_member(&self, name: &str, offset: usize, container: Option<&str>) -> Option<usize> {
        let mut candidates = self
            .declarations
            .iter()
            .enumerate()
            .filter(|(_, declaration)| declaration.member && declaration.name == name)
            .collect::<Vec<_>>();

        if let Some(container) = container {
            candidates.retain(|(_, declaration)| {
                declaration.container.as_deref() == Some(container)
                    || declaration
                        .container
                        .as_deref()
                        .is_some_and(|candidate| candidate.ends_with(&format!(".{container}")))
            });
        } else {
            candidates.retain(|(_, declaration)| {
                declaration
                    .container_span
                    .is_some_and(|span| span.contains(offset))
            });
        }

        if candidates.is_empty() && container.is_some() {
            candidates = self
                .declarations
                .iter()
                .enumerate()
                .filter(|(_, declaration)| {
                    declaration.member
                        && declaration.name == name
                        && declaration
                            .container_span
                            .is_some_and(|span| span.contains(offset))
                })
                .collect();
        }

        candidates
            .into_iter()
            .min_by_key(|(_, declaration)| declaration.scope.len())
            .map(|(index, _)| index)
    }

    fn enclosing_container(&self, offset: usize) -> Option<String> {
        self.declarations
            .iter()
            .filter(|declaration| {
                matches!(declaration.kind, SymbolKind::Class | SymbolKind::Interface)
                    && declaration.full_span.contains(offset)
            })
            .min_by_key(|declaration| declaration.full_span.len())
            .map(|declaration| declaration.name.clone())
    }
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
                }),
                ExportKind::All {
                    is_type_only,
                    source,
                    ..
                } => references.push(ModuleReference {
                    span: source.span,
                    source: source.value.clone(),
                    is_type_only: *is_type_only,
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

const BUILTINS: &[&str] = &[
    "Number",
    "String",
    "Boolean",
    "Error",
    "Promise",
    "Array",
    "Map",
    "Set",
    "Object",
    "Function",
    "AbortController",
    "AbortSignal",
    "NaN",
    "Infinity",
];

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
        });
    }
    words
}

pub fn word_at(source: &str, offset: usize) -> Option<Word> {
    words(source).into_iter().find(|word| {
        (word.span.start <= offset && offset < word.span.end)
            || (word.span.end == offset && word.span.start < offset)
    })
}

fn receiver_before_token(tokens: &[lexer::Token], dot_index: usize) -> Option<String> {
    let index = dot_index.checked_sub(1)?;
    let token = &tokens[index];
    if !matches!(token.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
        return None;
    }
    if matches!(token.text.as_str(), "this" | "super") {
        return None;
    }
    Some(token.text.clone())
}

fn completion_receiver(source: &str, prefix_start: usize) -> (bool, Option<String>) {
    let before_prefix = source[..prefix_start].trim_end();
    let Some(before_dot) = before_prefix.strip_suffix('.') else {
        return (false, None);
    };
    let before_dot = before_dot.trim_end();
    let before_dot = before_dot
        .strip_suffix('?')
        .unwrap_or(before_dot)
        .trim_end();
    let start = word_prefix_start(source, before_dot.len());
    if start == before_dot.len() {
        return (true, None);
    }
    (true, Some(source[start..before_dot.len()].to_owned()))
}

fn word_prefix_start(source: &str, offset: usize) -> usize {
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
        });
    }
    words
}

fn receiver_before_offset(source: &str, word_start: usize) -> Option<String> {
    let before = source[..word_start].trim_end();
    let before_dot = before.strip_suffix('.')?.trim_end();
    let before_dot = before_dot
        .strip_suffix('?')
        .unwrap_or(before_dot)
        .trim_end();
    let start = word_prefix_start(source, before_dot.len());
    let receiver = &source[start..before_dot.len()];
    if receiver.is_empty() || matches!(receiver, "this" | "super") {
        None
    } else {
        Some(receiver.to_owned())
    }
}

#[derive(Debug, Clone)]
struct CallContext {
    name: String,
    name_span: Span,
    member: bool,
    receiver: Option<String>,
    is_new: bool,
    active_parameter: usize,
}

fn call_context(tokens: &[lexer::Token], offset: usize) -> Option<CallContext> {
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
    if !matches!(callee.kind, TokenKind::Identifier) {
        return None;
    }

    let mut before_name = callee_index.checked_sub(1);
    let is_new = before_name
        .is_some_and(|index| matches!(tokens[index].kind, TokenKind::Keyword(lexer::Keyword::New)));
    if is_new {
        before_name = before_name.and_then(|index| index.checked_sub(1));
    }
    let member = before_name.is_some_and(|index| {
        matches!(
            tokens[index].kind,
            TokenKind::Punctuation(Punctuation::Dot | Punctuation::QuestionDot)
        )
    });
    let receiver = if member {
        before_name
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| receiver_token_text(&tokens[index]))
    } else {
        None
    };

    Some(CallContext {
        name: callee.text.clone(),
        name_span: callee.span,
        member,
        receiver,
        is_new,
        active_parameter: active_parameter(tokens, open_index, offset),
    })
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

fn receiver_token_text(token: &lexer::Token) -> Option<String> {
    match token.kind {
        TokenKind::Identifier
        | TokenKind::Keyword(lexer::Keyword::This | lexer::Keyword::Super) => {
            Some(token.text.clone())
        }
        _ => None,
    }
}

fn active_parameter(tokens: &[lexer::Token], open_index: usize, offset: usize) -> usize {
    let mut active = 0usize;
    let mut parenthesis_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut angle_depth = 0usize;
    for token in tokens.iter().skip(open_index + 1) {
        if token.span.start >= offset {
            break;
        }
        match token.kind {
            TokenKind::Punctuation(Punctuation::LeftParen) => parenthesis_depth += 1,
            TokenKind::Punctuation(Punctuation::RightParen) => {
                parenthesis_depth = parenthesis_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::LeftBracket) => bracket_depth += 1,
            TokenKind::Punctuation(Punctuation::RightBracket) => {
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::LeftBrace) => brace_depth += 1,
            TokenKind::Punctuation(Punctuation::RightBrace) => {
                brace_depth = brace_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::Comma)
                if parenthesis_depth == 0
                    && bracket_depth == 0
                    && brace_depth == 0
                    && angle_depth == 0 =>
            {
                active += 1;
            }
            TokenKind::Punctuation(Punctuation::Less) => angle_depth += 1,
            TokenKind::Punctuation(Punctuation::Greater) if angle_depth > 0 => {
                angle_depth -= 1;
            }
            _ => {}
        }
    }
    active
}

fn signature_accepts(signature: &Signature, parameter: usize) -> bool {
    signature.parameters.get(parameter).is_some()
        || signature
            .parameters
            .last()
            .is_some_and(|parameter| parameter.is_rest)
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
    source: &'source str,
    declarations: Vec<Declaration>,
    signatures: Vec<Signature>,
}

impl<'source> IndexBuilder<'source> {
    fn visit_statements(&mut self, statements: &[Statement], scope: Span, namespace: Option<&str>) {
        for statement in statements {
            self.visit_statement(statement, scope, namespace);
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
                self.push(
                    &interface.name,
                    interface.span,
                    SymbolKind::Interface,
                    format!("interface {}", interface.name.name),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                );
                self.visit_type_parameters(&interface.type_parameters, interface.span);
                self.visit_interface_members(
                    &interface.name.name,
                    interface.span,
                    &interface.members,
                );
            }
            StatementKind::TypeAlias(type_alias) => {
                self.push(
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
                );
                self.visit_type_parameters(&type_alias.type_parameters, type_alias.span);
                self.visit_type(&type_alias.type_node, type_alias.span);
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
                    self.push(
                        &member.name,
                        member.span,
                        SymbolKind::EnumMember,
                        format!("{}.{}", enum_declaration.name.name, member.name.name),
                        enum_declaration.span,
                        false,
                        true,
                        Some(enum_declaration.name.name.clone()),
                        Some(enum_declaration.span),
                        None,
                    );
                    if let Some(initializer) = &member.initializer {
                        self.visit_expression(initializer, scope);
                    }
                }
            }
            StatementKind::Namespace(namespace_declaration) => {
                self.visit_namespace(namespace_declaration, scope, namespace);
            }
            StatementKind::Annotation(annotation) => {
                self.push(
                    &annotation.name,
                    annotation.span,
                    SymbolKind::Class,
                    format!("annotation {}", annotation.name.name),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    None,
                    None,
                );
                if let Some(constructor) = &annotation.constructor {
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
                }
            }
            StatementKind::Macro(macro_declaration) => {
                let detail =
                    self.signature_until(macro_declaration.span, macro_declaration.body.span);
                if let Some(index) = self.push(
                    &macro_declaration.name,
                    macro_declaration.span,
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
                    self.push(
                        &declaration.name,
                        declaration.span,
                        SymbolKind::Constant,
                        self.variable_detail(
                            "using",
                            &declaration.name,
                            declaration.type_node.as_ref(),
                        ),
                        scope,
                        true,
                        false,
                        namespace.map(str::to_owned),
                        None,
                        type_name(declaration.type_node.as_ref()),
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
                self.visit_for_each_binding(
                    &for_in_statement.binding,
                    for_in_statement.span,
                    namespace,
                );
                self.visit_expression(&for_in_statement.expression, scope);
                self.visit_statement(&for_in_statement.body, scope, namespace);
            }
            StatementKind::ForOf(for_of_statement) => {
                self.visit_for_each_binding(
                    &for_of_statement.binding,
                    for_of_statement.span,
                    namespace,
                );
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
                            self.bind_pattern(pattern, clause.body.span, namespace);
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
            if let Some(identifier) = declaration.pattern.as_identifier() {
                if let Some(declaration_index) = self.declarations.iter().rposition(|candidate| {
                    candidate.span == identifier.span && candidate.name == identifier.name
                }) {
                    self.declarations[declaration_index].detail =
                        self.variable_detail(keyword, identifier, declaration.type_node.as_ref());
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
        label: String,
        return_type: Option<&TypeNode>,
        parameters: &[Parameter],
    ) {
        self.signatures.push(Signature {
            declaration_index,
            name,
            container,
            member,
            is_constructor,
            label,
            return_type: return_type.map(|type_node| self.slice(type_node.span)),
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
                self.push(
                    identifier,
                    identifier.span,
                    kind,
                    format!("{} {}", kind.label(), identifier.name),
                    scope,
                    true,
                    false,
                    namespace.map(str::to_owned),
                    container_span,
                    type_name(type_node),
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
                        type_name(field.type_node.as_ref()),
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
                        None,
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
                        span: constructor.span,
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
                InterfaceMemberKind::Return(_) => {}
                InterfaceMemberKind::TypeAlias(type_alias) => {
                    self.push(
                        &type_alias.name,
                        type_alias.span,
                        SymbolKind::TypeAlias,
                        self.type_alias_detail(type_alias),
                        interface_span,
                        true,
                        false,
                        None,
                        Some(interface_span),
                        None,
                    );
                    self.visit_type_parameters(&type_alias.type_parameters, type_alias.span);
                    self.visit_type(&type_alias.type_node, type_alias.span);
                }
            }
        }
    }

    fn visit_type_parameters(&mut self, parameters: &[TypeParameter], scope: Span) {
        for parameter in parameters {
            self.push(
                &parameter.name,
                parameter.span,
                SymbolKind::TypeParameter,
                format!("type parameter {}", parameter.name.name),
                scope,
                true,
                false,
                None,
                None,
                None,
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
            TypeNodeKind::Tuple(elements) => {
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
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
        }
    }

    fn visit_expression(&mut self, expression: &Expression, scope: Span) {
        match &expression.kind {
            ExpressionKind::Identifier(_)
            | ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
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
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::Unary { operand: inner, .. }
            | ExpressionKind::Update { operand: inner, .. }
            | ExpressionKind::Await(inner) => self.visit_expression(inner, scope),
            ExpressionKind::Binary { left, right, .. } => {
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
            ExpressionKind::Assignment { target, value, .. } => {
                self.visit_expression(target, scope);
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
            }
            ExpressionKind::Member { object, .. } => self.visit_expression(object, scope),
            ExpressionKind::Index { object, index, .. } => {
                self.visit_expression(object, scope);
                self.visit_expression(index, scope);
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.visit_expression(argument, scope);
                }
            }
            ExpressionKind::Arrow(arrow) => self.visit_arrow(arrow, scope),
            ExpressionKind::Function(function) => {
                if let Some(name) = &function.name {
                    let detail = self.signature_until(function.span, function.body.span);
                    if let Some(index) = self.push(
                        name,
                        function.span,
                        SymbolKind::Function,
                        detail.clone(),
                        function.span,
                        true,
                        false,
                        None,
                        None,
                        None,
                    ) {
                        self.add_signature(
                            index,
                            name.name.clone(),
                            None,
                            false,
                            false,
                            detail,
                            function.return_type.as_ref(),
                            &function.parameters,
                        );
                    }
                }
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
            ExpressionKind::Import(import) => self.visit_expression(&import.argument, scope),
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                self.visit_expression(inner, scope);
                self.visit_type(type_node, scope);
            }
            ExpressionKind::Match(match_expression) => {
                self.visit_expression(&match_expression.subject, scope);
                for arm in &match_expression.arms {
                    self.bind_pattern(&arm.pattern, arm.span, None);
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
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.visit_expression(&interpolation.expression, scope);
                    }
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

    fn bind_pattern(&mut self, pattern: &Pattern, scope: Span, namespace: Option<&str>) {
        match &pattern.kind {
            PatternKind::Binding(identifier) => {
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
                    None,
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
                    self.bind_pattern(pattern, scope, namespace);
                }
            }
            PatternKind::Array(array) => {
                for pattern in &array.elements {
                    self.bind_pattern(pattern, scope, namespace);
                }
            }
            PatternKind::Enum { payload, .. } => {
                if let Some(payload) = payload {
                    for pattern in payload {
                        self.bind_pattern(pattern, scope, namespace);
                    }
                }
            }
            PatternKind::Rest(inner) => self.bind_pattern(inner, scope, namespace),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::SpecialConstant(_)
            | PatternKind::Type { binding: None, .. } => {}
        }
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
        });
        Some(index)
    }

    fn variable_detail(
        &self,
        keyword: &str,
        identifier: &Identifier,
        type_node: Option<&TypeNode>,
    ) -> String {
        match type_node {
            Some(type_node) => format!(
                "{keyword} {}: {}",
                identifier.name,
                self.slice(type_node.span)
            ),
            None => format!("{keyword} {}", identifier.name),
        }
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
        format!(
            "type {}{} = {}",
            type_alias.name.name,
            parameters,
            self.slice(type_alias.type_node.span)
        )
    }

    fn signature_until(&self, start: Span, body: Span) -> String {
        let end = body.start.max(start.start).min(self.source.len());
        let signature = self.source[start.start.min(end)..end].trim();
        if signature.is_empty() {
            "function".to_owned()
        } else {
            signature
                .trim_end_matches(['{', ';', ' ', '\r', '\n'])
                .to_owned()
        }
    }

    fn slice(&self, span: Span) -> String {
        self.source
            .get(span.start.min(self.source.len())..span.end.min(self.source.len()))
            .unwrap_or("")
            .trim()
            .to_owned()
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
    match &type_node?.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Qualified { name, .. } => Some(
            name.segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
        ),
        TypeNodeKind::Parenthesized(inner) => type_name(Some(inner)),
        TypeNodeKind::Readonly(inner) => type_name(Some(inner)),
        TypeNodeKind::Array(_) => Some("Array".to_owned()),
        TypeNodeKind::Tuple(_) => Some("Array".to_owned()),
        _ => None,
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
                        .and_then(|identifier| find_declaration(identifier, declarations));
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
            children: Vec::new(),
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
                .members
                .iter()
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
            kind: SymbolKind::Class,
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
            kind: SymbolKind::Function,
            span: macro_declaration.span,
            selection_span: macro_declaration.name.span,
            children: Vec::new(),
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
                    detail: format!("using {}", declaration.name.name),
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
                children: Vec::new(),
            },
            ClassMemberKind::Getter(accessor) => OutlineSymbol {
                name: member_name_text(&accessor.name, source),
                detail: format!("getter {}", member_name_text(&accessor.name, source)),
                kind: SymbolKind::Property,
                span: member.span,
                selection_span: accessor.name.span(),
                children: Vec::new(),
            },
            ClassMemberKind::Setter(accessor) => OutlineSymbol {
                name: member_name_text(&accessor.name, source),
                detail: format!("setter {}", member_name_text(&accessor.name, source)),
                kind: SymbolKind::Property,
                span: member.span,
                selection_span: accessor.name.span(),
                children: Vec::new(),
            },
            ClassMemberKind::Constructor(constructor) => OutlineSymbol {
                name: "constructor".to_owned(),
                detail: "constructor".to_owned(),
                kind: SymbolKind::Constructor,
                span: member.span,
                selection_span: constructor.span,
                children: Vec::new(),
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
                children: Vec::new(),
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
            InterfaceMemberKind::Return(_) => OutlineSymbol {
                name: "return".to_owned(),
                detail: "type calculation".to_owned(),
                kind: SymbolKind::TypeParameter,
                span: member.span,
                selection_span: member.span,
                children: Vec::new(),
            },
            InterfaceMemberKind::TypeAlias(type_alias) => OutlineSymbol {
                name: type_alias.name.name.clone(),
                detail: format!("type {}", type_alias.name.name),
                kind: SymbolKind::TypeAlias,
                span: member.span,
                selection_span: type_alias.name.span,
                children: Vec::new(),
            },
        })
        .collect()
}

fn signature_until(source: &str, start: Span, body: Span) -> String {
    let end = body.start.max(start.start).min(source.len());
    source
        .get(start.start.min(end)..end)
        .unwrap_or("")
        .trim()
        .trim_end_matches(['{', ';', ' ', '\r', '\n'])
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{parse_recovering, Analysis, ImportKind};
    use tsp::parse;

    #[test]
    fn indexes_imports_and_exports() {
        let source = r#"
import Default, { answer as value, type Shape } from "./models"
import * as Models from "./models"

export const local = value
export { value as renamed } from "./models"
export * from "./other"
export * as Other from "./other"
export default function create(): Number {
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

    #[test]
    fn returns_signature_help_for_functions_methods_and_constructors() {
        let source = r#"
function convert(value: String): Number { return 1 }
function convert(value: Number): String { return String(value) }
function format(value: String): String { return value }
function format(value: String, width: Number): String { return value }

class Box {
  constructor(value: Number) {}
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
    fn recovers_unclosed_calls_for_signature_help() {
        let source = "function greet(name: String, times?: Number): void {}\ngreet(";
        let offset = source.len();
        let (recovered, source_file) =
            parse_recovering(source, offset).expect("source should be recoverable");
        let analysis = Analysis::new(&recovered, &source_file);
        let help = analysis
            .signature_help(&recovered, offset)
            .expect("signature help should survive an unfinished call");
        assert_eq!(
            help.signatures[0].label,
            "function greet(name: String, times?: Number): void"
        );
        assert_eq!(help.active_parameter, 0);
    }
}
