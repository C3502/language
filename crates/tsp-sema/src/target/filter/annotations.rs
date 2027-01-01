//! Annotation extraction, source spans, and execution-phase helpers.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    Annotation, ClassMember, Declaration, InterfaceMember, ModuleItem, NamespaceItem, Statement,
    StmtKind,
};

pub(super) fn module_item_annotations(item: &ModuleItem) -> &[Annotation] {
    match item {
        ModuleItem::Import(declaration) => &declaration.annotations,
        ModuleItem::Export(declaration) => &declaration.annotations,
        ModuleItem::ExportDefault(declaration) => &declaration.annotations,
        ModuleItem::Statement(statement) => statement_annotations(statement),
    }
}

pub(super) fn namespace_item_annotations(item: &NamespaceItem) -> &[Annotation] {
    match item {
        NamespaceItem::Import(declaration) => &declaration.annotations,
        NamespaceItem::Export(declaration) => &declaration.annotations,
        NamespaceItem::Statement(statement) => statement_annotations(statement),
    }
}

pub(super) fn statement_annotations(statement: &Statement) -> &[Annotation] {
    match &statement.kind {
        StmtKind::Decl(declaration) => match declaration.as_ref() {
            Declaration::DeclareGlobal(_) => &statement.annotations,
            other => declaration_annotations(other),
        },
        _ => &statement.annotations,
    }
}

pub(super) fn declaration_annotations(declaration: &Declaration) -> &[Annotation] {
    match declaration {
        Declaration::Class(declaration) => &declaration.annotations,
        Declaration::Interface(declaration) => &declaration.annotations,
        Declaration::Effect(declaration) => &declaration.annotations,
        Declaration::Enum(declaration) => &declaration.annotations,
        Declaration::TypeBlock(declaration) => &declaration.annotations,
        Declaration::Function(declaration) => &declaration.annotations,
        Declaration::Namespace(declaration) => &declaration.annotations,
        Declaration::Annotation(declaration) => &declaration.annotations,
        Declaration::Macro(declaration) => &declaration.annotations,
        Declaration::DeclareGlobal(_) => &[],
    }
}

pub(super) fn class_member_annotations(member: &ClassMember) -> Option<&[Annotation]> {
    match member {
        ClassMember::Field { annotations, .. }
        | ClassMember::Method { annotations, .. }
        | ClassMember::Getter { annotations, .. }
        | ClassMember::Setter { annotations, .. }
        | ClassMember::Constructor { annotations, .. } => Some(annotations),
        ClassMember::StaticBlock { .. } => None,
    }
}

pub(super) fn interface_member_annotations(member: &InterfaceMember) -> &[Annotation] {
    match member {
        InterfaceMember::Field { annotations, .. }
        | InterfaceMember::Method { annotations, .. }
        | InterfaceMember::Getter { annotations, .. }
        | InterfaceMember::Setter { annotations, .. }
        | InterfaceMember::CallSignature { annotations, .. }
        | InterfaceMember::ConstructSignature { annotations, .. } => annotations,
    }
}

pub(super) fn is_function_declaration(statement: &Statement) -> bool {
    matches!(
        &statement.kind,
        StmtKind::Decl(declaration) if matches!(declaration.as_ref(), Declaration::Function(_))
    )
}

pub(super) fn span_with_annotations(span: Span, annotations: &[Annotation]) -> Span {
    let start = annotations
        .iter()
        .map(|annotation| annotation.span.start)
        .fold(span.start, u32::min);
    let end = annotations
        .iter()
        .map(|annotation| annotation.span.end)
        .fold(span.end, u32::max);
    Span::new(span.source, start, end)
}

pub(super) fn module_item_span(item: &ModuleItem) -> Span {
    match item {
        ModuleItem::Import(declaration) => declaration.span,
        ModuleItem::Export(declaration) => declaration.span,
        ModuleItem::ExportDefault(declaration) => declaration.span,
        ModuleItem::Statement(statement) => statement.span,
    }
}

pub(super) fn module_item_all_phases(item: &ModuleItem, declaration_file: bool) -> bool {
    match item {
        // Imports and exports are structural: they participate in every phase.
        ModuleItem::Import(_) | ModuleItem::Export(_) | ModuleItem::ExportDefault(_) => true,
        // Unannotated declarations default to runtime-only execution.
        ModuleItem::Statement(_) => declaration_file,
    }
}

pub(super) fn namespace_item_span(item: &NamespaceItem) -> Span {
    match item {
        NamespaceItem::Import(declaration) => declaration.span,
        NamespaceItem::Export(declaration) => declaration.span,
        NamespaceItem::Statement(statement) => statement.span,
    }
}

pub(super) fn namespace_item_all_phases(item: &NamespaceItem, declaration_file: bool) -> bool {
    match item {
        NamespaceItem::Import(_) | NamespaceItem::Export(_) => true,
        NamespaceItem::Statement(_) => declaration_file,
    }
}

pub(super) fn statement_all_phases(statement: &Statement, declaration_file: bool) -> bool {
    declaration_file || !is_function_declaration(statement)
}

pub(super) fn class_member_span(member: &ClassMember) -> Span {
    match member {
        ClassMember::Field { span, .. }
        | ClassMember::Method { span, .. }
        | ClassMember::Getter { span, .. }
        | ClassMember::Setter { span, .. }
        | ClassMember::Constructor { span, .. }
        | ClassMember::StaticBlock { span, .. } => *span,
    }
}

pub(super) fn interface_member_span(member: &InterfaceMember) -> Span {
    match member {
        InterfaceMember::Field { span, .. }
        | InterfaceMember::Method { span, .. }
        | InterfaceMember::Getter { span, .. }
        | InterfaceMember::Setter { span, .. }
        | InterfaceMember::CallSignature { span, .. }
        | InterfaceMember::ConstructSignature { span, .. } => *span,
    }
}
