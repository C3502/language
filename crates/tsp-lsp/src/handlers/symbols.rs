//! Document symbols outline and delta-encoded semantic tokens.

use serde_json::{json, Value};
use tsp_diagnostics::{SourceId, Span};
use tsp_sema::{SemanticModel, SymbolKind};
use tsp_syntax::ast::{
    BindingPattern, ClassMember, Declaration, EnumBody, InterfaceMember, ModuleItem, NamespaceItem,
    Statement, StmtKind, VariableKind,
};
use tsp_syntax::{lex, TokenKind};

use crate::handlers::uri_param;
use crate::position::LineIndex;
use crate::workspace::Workspace;

/// Semantic token legend indices; must match the server capabilities.
pub const TOKEN_TYPES: &[&str] = &[
    "keyword",
    "type",
    "class",
    "interface",
    "enum",
    "function",
    "variable",
    "parameter",
    "property",
    "number",
    "string",
    "operator",
];

const KEYWORD: u32 = 0;
const TYPE: u32 = 1;
const CLASS: u32 = 2;
const INTERFACE: u32 = 3;
const ENUM: u32 = 4;
const FUNCTION: u32 = 5;
const VARIABLE: u32 = 6;
const PARAMETER: u32 = 7;
const PROPERTY: u32 = 8;
const NUMBER: u32 = 9;
const STRING: u32 = 10;
const OPERATOR: u32 = 11;

/// Handles `textDocument/documentSymbol`.
pub fn document_symbol(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return json!([]);
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return json!([]);
    };
    let Some(model) = workspace.analysis(uri) else {
        return json!([]);
    };
    let Some(module) = model.modules().iter().find(|module| module.path == path) else {
        return json!([]);
    };
    let Some(source) = model.sources().try_get(module.source_id) else {
        return json!([]);
    };
    let text = source.text();
    let index = LineIndex::new(text);
    let mut outline = Outline {
        symbols: Vec::new(),
        text,
        index: &index,
    };
    for item in &module.ast.items {
        outline.module_item(item);
    }
    Value::Array(outline.symbols)
}

/// Builder that keeps the source text and line index next to the symbols.
struct Outline<'a> {
    symbols: Vec<Value>,
    text: &'a str,
    index: &'a LineIndex,
}

impl Outline<'_> {
    fn symbol(&self, name: &str, kind: u32, span: Span, selection: Span) -> Value {
        json!({
            "name": name,
            "kind": kind,
            "range": self.index.span_range(self.text, span).to_json(),
            "selectionRange": self.index.span_range(self.text, selection).to_json(),
        })
    }

    fn push(&mut self, name: &str, kind: u32, span: Span, selection: Span) {
        self.symbols.push(self.symbol(name, kind, span, selection));
    }

    fn push_with_children(
        &mut self,
        name: &str,
        kind: u32,
        span: Span,
        selection: Span,
        children: Vec<Value>,
    ) {
        let mut value = self.symbol(name, kind, span, selection);
        if !children.is_empty() {
            value["children"] = Value::Array(children);
        }
        self.symbols.push(value);
    }

    fn module_item(&mut self, item: &ModuleItem) {
        match item {
            ModuleItem::Statement(statement) => self.statement(statement),
            ModuleItem::ExportDefault(declaration) => {
                self.push("default", 13, declaration.span, declaration.span);
            }
            ModuleItem::Import(_) | ModuleItem::Export(_) => {}
        }
    }

    fn statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StmtKind::Decl(declaration) => self.declaration(declaration),
            StmtKind::Variable(variable) => {
                self.binding(&variable.pattern, variable.kind);
            }
            StmtKind::TypeAlias(alias) => {
                self.push(&alias.name.name, 26, alias.span, alias.name.span);
            }
            _ => {}
        }
    }

    fn binding(&mut self, pattern: &BindingPattern, kind: VariableKind) {
        match pattern {
            BindingPattern::Ident { name, span, .. } => {
                let symbol_kind = if matches!(kind, VariableKind::Const) {
                    14
                } else {
                    13
                };
                self.push(&name.name, symbol_kind, *span, name.span);
            }
            BindingPattern::Array { elements, rest, .. } => {
                for element in elements.iter().flatten() {
                    self.binding(element, kind);
                }
                if let Some(rest) = rest {
                    self.binding(rest, kind);
                }
            }
        }
    }

    fn declaration(&mut self, declaration: &Declaration) {
        match declaration {
            Declaration::Class(class) => {
                let Some(name) = &class.name else {
                    return;
                };
                let children = class
                    .members
                    .iter()
                    .filter_map(|member| self.class_member(member))
                    .collect();
                self.push_with_children(&name.name, 5, class.span, name.span, children);
            }
            Declaration::Interface(interface) => {
                let children = interface
                    .members
                    .iter()
                    .filter_map(|member| self.interface_member(member))
                    .collect();
                self.push_with_children(
                    &interface.name.name,
                    11,
                    interface.span,
                    interface.name.span,
                    children,
                );
            }
            Declaration::Enum(enumeration) => {
                let children = match &enumeration.body {
                    EnumBody::Constant(members) => members
                        .iter()
                        .map(|member| {
                            self.symbol(&member.name.name, 22, member.span, member.name.span)
                        })
                        .collect(),
                    EnumBody::Tagged(members) => members
                        .iter()
                        .map(|member| {
                            self.symbol(&member.name.name, 22, member.span, member.name.span)
                        })
                        .collect(),
                };
                self.push_with_children(
                    &enumeration.name.name,
                    10,
                    enumeration.span,
                    enumeration.name.span,
                    children,
                );
            }
            Declaration::TypeBlock(type_declaration) => {
                self.push(
                    &type_declaration.name.name,
                    26,
                    type_declaration.span,
                    type_declaration.name.span,
                );
            }
            Declaration::Function(function) => {
                let Some(name) = &function.name else {
                    return;
                };
                self.push(&name.name, 12, function.span, name.span);
            }
            Declaration::Namespace(namespace) => {
                let mut nested = Outline {
                    symbols: Vec::new(),
                    text: self.text,
                    index: self.index,
                };
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        nested.statement(statement);
                    }
                }
                let children = nested.symbols;
                let selection = namespace
                    .name
                    .parts
                    .last()
                    .map_or(namespace.name.span, |part| part.span);
                let name = namespace
                    .name
                    .parts
                    .iter()
                    .map(|part| part.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                self.push_with_children(&name, 3, namespace.span, selection, children);
            }
            Declaration::Annotation(annotation) => {
                self.push(
                    &annotation.name.name,
                    12,
                    annotation.span,
                    annotation.name.span,
                );
            }
            Declaration::Macro(mac) => {
                self.push(&mac.name.name, 12, mac.span, mac.name.span);
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.statement(statement);
                }
            }
        }
    }

    fn class_member(&self, member: &ClassMember) -> Option<Value> {
        match member {
            ClassMember::Field { name, span, .. } => {
                Some(self.symbol(&name.name, 8, *span, name.span))
            }
            ClassMember::Method { name, span, .. }
            | ClassMember::Getter { name, span, .. }
            | ClassMember::Setter { name, span, .. } => {
                Some(self.symbol(&name.name, 6, *span, name.span))
            }
            ClassMember::Constructor { span, .. } => {
                Some(self.symbol("constructor", 9, *span, *span))
            }
            ClassMember::StaticBlock { .. } => None,
        }
    }

    fn interface_member(&self, member: &InterfaceMember) -> Option<Value> {
        match member {
            InterfaceMember::Field { name, span, .. } => {
                Some(self.symbol(&name.name, 8, *span, name.span))
            }
            InterfaceMember::Method { name, span, .. }
            | InterfaceMember::Getter { name, span, .. }
            | InterfaceMember::Setter { name, span, .. } => {
                Some(self.symbol(&name.name, 6, *span, name.span))
            }
            InterfaceMember::CallSignature { .. } | InterfaceMember::ConstructSignature { .. } => {
                None
            }
        }
    }
}

/// Handles `textDocument/semanticTokens/full`.
pub fn semantic_tokens_full(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return json!({ "data": [] });
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return json!({ "data": [] });
    };
    let Some(text) = workspace.text(uri).map(str::to_string) else {
        return json!({ "data": [] });
    };
    let Some(model) = workspace.analysis(uri) else {
        return json!({ "data": [] });
    };
    let Some(module) = model.modules().iter().find(|module| module.path == path) else {
        return json!({ "data": [] });
    };
    let source_id = module.source_id;
    let index = LineIndex::new(&text);
    let lexed = lex(source_id, &text);

    let mut data = Vec::new();
    let mut prev_line = 0u32;
    let mut prev_start = 0u32;
    let mut prev_kind = None;
    for token in &lexed.tokens {
        let kind = token.kind;
        if kind == TokenKind::Eof {
            break;
        }
        if let Some(token_type) =
            classify_token(kind, prev_kind, model, source_id, token.span.start)
        {
            let start = index.position(&text, token.span.start);
            let end = index.position(&text, token.span.end);
            if start.line == end.line && end.character > start.character {
                let delta_line = start.line - prev_line;
                let delta_start = if delta_line == 0 {
                    start.character - prev_start
                } else {
                    start.character
                };
                data.extend([
                    delta_line,
                    delta_start,
                    end.character - start.character,
                    token_type,
                    0,
                ]);
                prev_line = start.line;
                prev_start = start.character;
            }
        }
        prev_kind = Some(kind);
    }
    json!({ "data": data })
}

fn classify_token(
    kind: TokenKind,
    prev: Option<TokenKind>,
    model: &SemanticModel,
    source_id: SourceId,
    start: u32,
) -> Option<u32> {
    match kind {
        TokenKind::Keyword(_) => Some(KEYWORD),
        TokenKind::IntLiteral | TokenKind::FloatLiteral => Some(NUMBER),
        TokenKind::StringLiteral
        | TokenKind::RegExpLiteral
        | TokenKind::TemplateNoSub
        | TokenKind::TemplateHead
        | TokenKind::TemplateMiddle
        | TokenKind::TemplateTail => Some(STRING),
        TokenKind::Ident => {
            if matches!(prev, Some(TokenKind::Dot | TokenKind::QuestionDot)) {
                return Some(PROPERTY);
            }
            if let Some(symbol_id) = model.symbol_at(source_id, start) {
                let symbol = model.symbols().symbol(symbol_id);
                return Some(symbol_token_type(symbol.kind));
            }
            Some(VARIABLE)
        }
        other if is_operator(other) => Some(OPERATOR),
        _ => None,
    }
}

fn symbol_token_type(kind: SymbolKind) -> u32 {
    match kind {
        SymbolKind::Class => CLASS,
        SymbolKind::Interface => INTERFACE,
        SymbolKind::Enum => ENUM,
        SymbolKind::Function => FUNCTION,
        SymbolKind::Variable(_) => VARIABLE,
        SymbolKind::Parameter => PARAMETER,
        SymbolKind::EnumMember => PROPERTY,
        SymbolKind::TypeAlias
        | SymbolKind::TypeBlock
        | SymbolKind::TypeParameter
        | SymbolKind::Namespace => TYPE,
        SymbolKind::Annotation | SymbolKind::Macro => FUNCTION,
    }
}

fn is_operator(kind: TokenKind) -> bool {
    matches!(
        kind,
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
            | TokenKind::Equal
            | TokenKind::StrictEqual
            | TokenKind::NotEqual
            | TokenKind::StrictNotEqual
            | TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::LessLess
            | TokenKind::LessLessAssign
            | TokenKind::Greater
            | TokenKind::GreaterEqual
            | TokenKind::GreaterGreater
            | TokenKind::GreaterGreaterAssign
            | TokenKind::GreaterGreaterGreater
            | TokenKind::GreaterGreaterGreaterAssign
            | TokenKind::AmpAmp
            | TokenKind::PipePipe
            | TokenKind::QuestionQuestion
            | TokenKind::Amp
            | TokenKind::Pipe
            | TokenKind::Caret
            | TokenKind::Tilde
            | TokenKind::Bang
            | TokenKind::PlusPlus
            | TokenKind::MinusMinus
            | TokenKind::Arrow
    )
}
