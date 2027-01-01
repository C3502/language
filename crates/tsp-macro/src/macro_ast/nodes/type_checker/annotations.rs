//! Syntax-AST annotation and class lookups for the type checker.

use tsp_diagnostics::Span;
use tsp_sema::ty::Type;
use tsp_sema::{ModuleId, SemanticModel, SymbolKind};
use tsp_syntax::ast::{
    Annotation, ClassDeclaration, ClassMember, Declaration, InterfaceMember, ModuleItem,
    NamespaceItem, Parameter,
};
use tsp_syntax::visit::{
    walk_class_member, walk_declaration, walk_interface_member, walk_module_item,
    walk_namespace_item, walk_param, Visitor,
};

use crate::macro_ast::source_bridge;
use crate::RuntimeValue;

pub(super) fn source_annotation_values(
    model: &SemanticModel,
    module: ModuleId,
    span: Span,
) -> Vec<RuntimeValue> {
    let Some(annotations) = annotations_for_span(model, module, span) else {
        return Vec::new();
    };
    bridge_annotation_values(model, module, &annotations)
}

fn bridge_annotation_values(
    model: &SemanticModel,
    module: ModuleId,
    annotations: &[Annotation],
) -> Vec<RuntimeValue> {
    if annotations.is_empty() {
        return Vec::new();
    }
    let source_id = annotations[0].span.source;
    let source = model.sources().get(source_id);
    source_bridge::annotations(annotations, 0, source, Some(module))
        .into_iter()
        .map(|annotation| annotation.value())
        .collect()
}

fn annotations_for_span(
    model: &SemanticModel,
    module: ModuleId,
    span: Span,
) -> Option<Vec<Annotation>> {
    let mut lookup = AnnotationLookup {
        span,
        annotations: None,
    };
    lookup.visit_source_file(&model.modules().module(module).ast);
    lookup.annotations
}

struct AnnotationLookup {
    span: Span,
    annotations: Option<Vec<Annotation>>,
}

impl<'a> Visitor<'a> for AnnotationLookup {
    fn visit_module_item(&mut self, node: &'a ModuleItem) {
        match node {
            ModuleItem::Import(item) if item.span == self.span => {
                self.annotations = Some(item.annotations.clone());
            }
            ModuleItem::Export(item) if item.span == self.span => {
                self.annotations = Some(item.annotations.clone());
            }
            ModuleItem::ExportDefault(item) if item.span == self.span => {
                self.annotations = Some(item.annotations.clone());
            }
            _ => {}
        }
        walk_module_item(self, node);
    }

    fn visit_namespace_item(&mut self, node: &'a NamespaceItem) {
        match node {
            NamespaceItem::Import(item) if item.span == self.span => {
                self.annotations = Some(item.annotations.clone());
            }
            NamespaceItem::Export(item) if item.span == self.span => {
                self.annotations = Some(item.annotations.clone());
            }
            _ => {}
        }
        walk_namespace_item(self, node);
    }

    fn visit_declaration(&mut self, node: &'a Declaration) {
        if let Some((node_span, annotations)) = declaration_annotations(node) {
            if node_span == self.span {
                self.annotations = Some(annotations.to_vec());
            }
        }
        walk_declaration(self, node);
    }

    fn visit_class_member(&mut self, node: &'a ClassMember) {
        if let Some((node_span, annotations)) = class_member_annotations(node) {
            if node_span == self.span {
                self.annotations = Some(annotations.to_vec());
            }
        }
        walk_class_member(self, node);
    }

    fn visit_interface_member(&mut self, node: &'a InterfaceMember) {
        if let Some((node_span, annotations)) = interface_member_annotations(node) {
            if node_span == self.span {
                self.annotations = Some(annotations.to_vec());
            }
        }
        walk_interface_member(self, node);
    }

    fn visit_param(&mut self, node: &'a Parameter) {
        if node.span == self.span {
            self.annotations = Some(node.annotations.clone());
        }
        walk_param(self, node);
    }
}

fn declaration_annotations(declaration: &Declaration) -> Option<(Span, &[Annotation])> {
    match declaration {
        Declaration::Class(item) => Some((item.span, &item.annotations)),
        Declaration::Interface(item) => Some((item.span, &item.annotations)),
        Declaration::Effect(item) => Some((item.span, &item.annotations)),
        Declaration::Enum(item) => Some((item.span, &item.annotations)),
        Declaration::TypeBlock(item) => Some((item.span, &item.annotations)),
        Declaration::Function(item) => Some((item.span, &item.annotations)),
        Declaration::Namespace(item) => Some((item.span, &item.annotations)),
        Declaration::Annotation(item) => Some((item.span, &item.annotations)),
        Declaration::Macro(item) => Some((item.span, &item.annotations)),
        Declaration::DeclareGlobal(item) => Some((item.span, &[])),
    }
}

fn class_member_annotations(member: &ClassMember) -> Option<(Span, &[Annotation])> {
    match member {
        ClassMember::Field {
            span, annotations, ..
        }
        | ClassMember::Method {
            span, annotations, ..
        }
        | ClassMember::Getter {
            span, annotations, ..
        }
        | ClassMember::Setter {
            span, annotations, ..
        }
        | ClassMember::Constructor {
            span, annotations, ..
        } => Some((*span, annotations)),
        ClassMember::StaticBlock { span, .. } => Some((*span, &[])),
    }
}

fn interface_member_annotations(member: &InterfaceMember) -> Option<(Span, &[Annotation])> {
    match member {
        InterfaceMember::Field {
            span, annotations, ..
        }
        | InterfaceMember::Method {
            span, annotations, ..
        }
        | InterfaceMember::Getter {
            span, annotations, ..
        }
        | InterfaceMember::Setter {
            span, annotations, ..
        }
        | InterfaceMember::CallSignature {
            span, annotations, ..
        }
        | InterfaceMember::ConstructSignature {
            span, annotations, ..
        } => Some((*span, annotations)),
    }
}

pub(super) fn inherited_class_annotations(
    model: &SemanticModel,
    module: ModuleId,
    span: Span,
) -> Vec<RuntimeValue> {
    let Some(declaration) = class_declaration_for_span(model, module, span) else {
        return Vec::new();
    };
    let Some(base_reference) = declaration.extends.as_ref() else {
        return Vec::new();
    };
    let Some(mut base_symbol) = model.symbol_at_exact_span(base_reference.name.span) else {
        return Vec::new();
    };
    let mut values = Vec::new();
    let mut visited = std::collections::HashSet::new();
    while visited.insert(base_symbol) {
        let symbol = model.symbols().symbol(base_symbol);
        let base_module = symbol.module;
        let Some(base_declaration) =
            class_declaration_for_span(model, base_module, symbol.decl_span)
        else {
            break;
        };
        let inherited: Vec<_> = base_declaration
            .annotations
            .iter()
            .filter(|annotation| annotation_is_inherited(model, annotation))
            .cloned()
            .collect();
        values.extend(bridge_annotation_values(model, base_module, &inherited));
        let Some(base_ty) = model
            .registry()
            .class(base_symbol)
            .and_then(|info| info.base_class)
        else {
            break;
        };
        let Type::Nominal { symbol, .. } = model.types().get(base_ty) else {
            break;
        };
        base_symbol = *symbol;
    }
    values
}

fn class_declaration_for_span(
    model: &SemanticModel,
    module: ModuleId,
    span: Span,
) -> Option<ClassDeclaration> {
    let mut lookup = ClassLookup { span, class: None };
    lookup.visit_source_file(&model.modules().module(module).ast);
    lookup.class
}

struct ClassLookup {
    span: Span,
    class: Option<ClassDeclaration>,
}

impl<'a> Visitor<'a> for ClassLookup {
    fn visit_declaration(&mut self, node: &'a Declaration) {
        if let Declaration::Class(class) = node {
            if class.span == self.span
                || class
                    .name
                    .as_ref()
                    .is_some_and(|name| name.span == self.span)
            {
                self.class = Some(class.clone());
            }
        }
        walk_declaration(self, node);
    }
}

fn annotation_is_inherited(model: &SemanticModel, annotation: &Annotation) -> bool {
    let Some(annotation_symbol) = model.symbol_at_exact_span(annotation.name.span) else {
        return false;
    };
    let symbol = model.symbols().symbol(annotation_symbol);
    if symbol.kind != SymbolKind::Annotation {
        return false;
    }
    let mut lookup = InheritedLookup {
        model,
        name_span: symbol.decl_span,
        inherited: false,
    };
    lookup.visit_source_file(&model.modules().module(symbol.module).ast);
    lookup.inherited
}

struct InheritedLookup<'a> {
    model: &'a SemanticModel,
    name_span: Span,
    inherited: bool,
}

impl<'a> Visitor<'a> for InheritedLookup<'a> {
    fn visit_declaration(&mut self, node: &'a Declaration) {
        if let Declaration::Annotation(annotation) = node {
            if annotation.name.span == self.name_span {
                self.inherited = annotation.annotations.iter().any(|meta| {
                    self.model
                        .symbol_at_exact_span(meta.name.span)
                        .is_some_and(|symbol| {
                            let symbol = self.model.symbols().symbol(symbol);
                            symbol.kind == SymbolKind::Annotation && symbol.name == "Inherited"
                        })
                });
            }
        }
        walk_declaration(self, node);
    }
}
