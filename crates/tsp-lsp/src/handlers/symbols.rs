//! Document symbols outline.

use serde_json::{json, Value};
use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    BindingPattern, ClassMember, Declaration, EnumBody, InterfaceMember, ModuleItem, NamespaceItem,
    Statement, StmtKind, VariableKind,
};

use crate::handlers::uri_param;
use crate::position::LineIndex;
use crate::workspace::Workspace;

/// Handles `textDocument/documentSymbol`.
pub fn document_symbol(workspace: &mut Workspace, params: &Value) -> Value {
    if workspace.is_cancelled() {
        return json!([]);
    }
    let Some(uri) = uri_param(params) else {
        return json!([]);
    };
    let cancellation = workspace.cancellation_flag();
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return json!([]);
    };
    let cached_line_index = workspace.line_index_arc(uri);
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
    let index = cached_line_index.unwrap_or_else(|| std::sync::Arc::new(LineIndex::new(text)));
    let mut outline = Outline {
        symbols: Vec::new(),
        text,
        index: &index,
    };
    for item in &module.ast.items {
        if cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return json!([]);
        }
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

    fn unnamed_selection(&self, span: Span) -> Span {
        if span.len() > 1 {
            Span::new(span.source, span.start, span.start + 1)
        } else {
            span
        }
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
            Declaration::Effect(effect) => {
                let children = effect
                    .operations
                    .iter()
                    .map(|operation| {
                        self.symbol(&operation.name.name, 6, operation.span, operation.name.span)
                    })
                    .collect();
                self.push_with_children(
                    &effect.name.name,
                    11,
                    effect.span,
                    effect.name.span,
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
                Some(self.symbol("constructor", 9, *span, self.unnamed_selection(*span)))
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
            InterfaceMember::CallSignature { span, .. } => {
                Some(self.symbol("call", 6, *span, self.unnamed_selection(*span)))
            }
            InterfaceMember::ConstructSignature { span, .. } => {
                Some(self.symbol("new", 9, *span, self.unnamed_selection(*span)))
            }
        }
    }
}
