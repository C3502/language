//! Read-only `TypeChecker` queries over the expansion's semantic snapshot.

use std::sync::Arc;

use tsp_diagnostics::Span;
use tsp_sema::ty::{Type, TypeId};
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::{
    Annotation, BindingPattern, ClassDeclaration, ClassMember, Declaration, InterfaceMember,
    ModuleItem, NamespaceItem, StmtKind,
};

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::annotation::AnnotationChild;
use super::{semantic_type, source_file};
use crate::eval::host::{SourceFileSnapshot, TypeCheckerSnapshot};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TypeCheckerData {
    snapshot: Arc<TypeCheckerSnapshot>,
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    ..NodeOperations::UNSUPPORTED
};

pub(in crate::macro_ast) fn value(snapshot: Arc<TypeCheckerSnapshot>) -> RuntimeValue {
    RuntimeValue::ast(AstNode::new(
        AstNodeKind::TypeChecker,
        NodeState::TypeChecker(TypeCheckerData { snapshot }),
    ))
}

fn invoke(
    node: &mut AstNode,
    _receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let NodeState::TypeChecker(data) = &node.state else {
        return Err(node.invalid(member, "not a type checker"));
    };
    let snapshot = Arc::clone(&data.snapshot);
    match member {
        "typeOf" => {
            check_arity(&operation, args, 1, 1)?;
            type_of(snapshot, &args[0])
        }
        "resolveDeclaration" => {
            check_arity(&operation, args, 1, 1)?;
            resolve_declaration(&snapshot, &args[0])
        }
        "getImportedSourceFile" => {
            check_arity(&operation, args, 1, 2)?;
            get_imported_source_file(&snapshot, args)
        }
        "getAnnotations" => {
            check_arity(&operation, args, 1, 1)?;
            get_annotations(&snapshot, &args[0])
        }
        _ => Err(node.unsupported(member)),
    }
}

const TYPE_OF: &str = "TypeChecker.typeOf";

fn type_of(snapshot: Arc<TypeCheckerSnapshot>, operand: &RuntimeValue) -> ValueResult {
    let Some(node) = operand.ast_node() else {
        return Err(AstError::invalid(TYPE_OF, "expected an AST node"));
    };
    let kind = node.kind();
    if is_type_node_kind(kind) {
        let Some((module, span)) = provenance(&node) else {
            return Ok(RuntimeValue::Undefined);
        };
        let model = snapshot.model();
        validate_module_span(model, module, span, TYPE_OF)?;
        let ty = model.type_of_type_span(module, span);
        return Ok(match ty {
            Some(ty) if ty != TypeId::UNKNOWN => semantic_result(&snapshot, model, Some(ty)),
            _ => RuntimeValue::Undefined,
        });
    }
    let is_expression = is_expression_kind(kind);
    if !is_expression && !is_type_target_kind(kind) {
        return Err(AstError::unsupported(TYPE_OF));
    }
    let Some((module, span)) = provenance(&node) else {
        // Isolated or synthesized nodes are not mounted in the semantic model.
        return Ok(RuntimeValue::Undefined);
    };
    let model = snapshot.model();
    validate_module_span(model, module, span, TYPE_OF)?;
    if is_expression {
        let ty = model.type_of_expr_span(module, span);
        return Ok(semantic_result(&snapshot, model, ty));
    }
    let symbol = declared_symbol(model, module, span, kind)?;
    let Some(symbol) = symbol else {
        return Ok(RuntimeValue::Undefined);
    };
    Ok(semantic_result(
        &snapshot,
        model,
        target_type(model, symbol),
    ))
}

fn semantic_result(
    snapshot: &Arc<TypeCheckerSnapshot>,
    model: &SemanticModel,
    ty: Option<TypeId>,
) -> RuntimeValue {
    let Some(ty) = ty else {
        return RuntimeValue::Undefined;
    };
    if model.types().find(&Type::Error) == Some(ty) {
        return RuntimeValue::Undefined;
    }
    semantic_type::value(Arc::clone(snapshot), ty)
}

fn resolve_declaration(snapshot: &TypeCheckerSnapshot, operand: &RuntimeValue) -> ValueResult {
    const OPERATION: &str = "TypeChecker.resolveDeclaration";
    let Some(node) = operand.ast_node() else {
        return Err(AstError::invalid(OPERATION, "expected an AST node"));
    };
    let resolution_span = match node.kind() {
        AstNodeKind::Identifier | AstNodeKind::QualifiedName | AstNodeKind::TypeReference => {
            declaration_resolution_span(&node)
        }
        _ => {
            return Err(AstError::unsupported(OPERATION));
        }
    };
    let Some(span) = resolution_span else {
        return Ok(RuntimeValue::Undefined);
    };
    let Some((module, _)) = provenance(&node) else {
        return Ok(RuntimeValue::Undefined);
    };
    let model = snapshot.model();
    validate_module_span(model, module, span, OPERATION)?;
    let Some(symbol) = model.symbol_at_exact_span(span) else {
        return Ok(RuntimeValue::Undefined);
    };
    let symbol = model.symbols().symbol(symbol);
    let declaration_span = symbol.decl_span;
    let declaration_snapshot = module_source_snapshot(snapshot, symbol.module);
    let declaration = source_file::item_value_for_span(&declaration_snapshot, declaration_span)
        .ok_or_else(|| AstError::unsupported(OPERATION))?;
    let actual = declaration
        .ast_node()
        .map(|node| node.kind())
        .ok_or_else(|| AstError::unsupported(OPERATION))?;
    let declaration_span = declaration
        .ast_node()
        .and_then(|node| node.source_span())
        .ok_or_else(|| AstError::unsupported(OPERATION))?;
    if model
        .modules()
        .module(symbol.module)
        .ast
        .items
        .iter()
        .any(|item| item_span(item) == declaration_span)
    {
        if Some(actual) != top_level_node_kind(symbol.kind) {
            // Returning the enclosing top-level item for a nested declaration
            // would be a semantically misleading definition.
            return Err(AstError::unsupported(OPERATION));
        }
        let direct = declared_symbol(model, symbol.module, declaration_span, actual)?;
        if direct != Some(symbol.id) {
            return Err(AstError::unsupported(OPERATION));
        }
    }
    Ok(declaration)
}

/// Selects the identifier whose semantic resolution represents a reference.
///
/// The semantic table records every segment of a qualified name, but an
/// intermediate `A.B` node does not have its own whole-span entry. Resolving
/// the rightmost identifier supports both complete and partial paths without
/// treating an unresolved enclosing span as `undefined`.
fn declaration_resolution_span(node: &AstNode) -> Option<Span> {
    match &node.state {
        NodeState::QualifiedName(data) => data.right_source_span(),
        NodeState::TypeNode(super::type_node::TypeNodeData::Reference { target, .. }) => target
            .value()
            .ast_node()
            .and_then(|node| match &node.state {
                NodeState::QualifiedName(data) => data.right_source_span(),
                _ => node.source_span(),
            }),
        _ => node.source_span(),
    }
}

fn get_imported_source_file(snapshot: &TypeCheckerSnapshot, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TypeChecker.getImportedSourceFile";
    let RuntimeValue::String(specifier) = &args[0] else {
        return Err(AstError::invalid(
            OPERATION,
            "expected String module specifier",
        ));
    };
    let origin = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => snapshot.module(),
        Some(value) => {
            let Some(node) = value.ast_node() else {
                return Err(AstError::invalid(
                    OPERATION,
                    "expected ReadonlySourceFile or undefined",
                ));
            };
            let NodeState::SourceFile(source) = node.state else {
                return Err(AstError::invalid(
                    OPERATION,
                    "expected ReadonlySourceFile or undefined",
                ));
            };
            let origin = source.module().ok_or_else(|| {
                AstError::invalid(OPERATION, "source file has no semantic provenance")
            })?;
            validate_source_snapshot(snapshot.model(), origin, source.snapshot(), OPERATION)?
        }
    };
    let model = snapshot.model();
    validate_module(model, origin, OPERATION)?;
    let Some(module) = model.modules().resolve_specifier(origin, specifier) else {
        return Ok(RuntimeValue::Undefined);
    };
    Ok(source_file::value(module_source_snapshot(snapshot, module)))
}

const GET_ANNOTATIONS: &str = "TypeChecker.getAnnotations";

fn get_annotations(snapshot: &TypeCheckerSnapshot, operand: &RuntimeValue) -> ValueResult {
    let Some(node) = operand.ast_node() else {
        return Err(AstError::invalid(GET_ANNOTATIONS, "expected an AST node"));
    };
    let kind = node.kind();
    if !is_annotation_target_kind(kind) {
        return Err(AstError::unsupported(GET_ANNOTATIONS));
    }

    let state_values = state_annotations(&node);
    if let Some(values) = state_values {
        if kind == AstNodeKind::ClassDeclaration && provenance(&node).is_some() {
            let (module, span) = provenance(&node).expect("checked provenance");
            let model = snapshot.model();
            validate_module_span(model, module, span, GET_ANNOTATIONS)?;
            let mut values = values;
            values.extend(inherited_class_annotations(model, module, span));
            return Ok(RuntimeValue::array(values));
        }
        return Ok(RuntimeValue::array(values));
    }

    let Some((module, span)) = provenance(&node) else {
        return Ok(RuntimeValue::array(Vec::new()));
    };
    let model = snapshot.model();
    validate_module_span(model, module, span, GET_ANNOTATIONS)?;
    let mut values = source_annotation_values(model, module, span);
    if kind == AstNodeKind::ClassDeclaration {
        values.extend(inherited_class_annotations(model, module, span));
    }
    Ok(RuntimeValue::array(values))
}

fn is_annotation_target_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::Declaration
            | AstNodeKind::ClassDeclaration
            | AstNodeKind::InterfaceDeclaration
            | AstNodeKind::EnumDeclaration
            | AstNodeKind::TypeDeclaration
            | AstNodeKind::FunctionDeclaration
            | AstNodeKind::NamespaceDeclaration
            | AstNodeKind::AnnotationDeclaration
            | AstNodeKind::MacroDeclaration
            | AstNodeKind::DeclareGlobalDeclaration
            | AstNodeKind::ImportDeclaration
            | AstNodeKind::ExportDeclaration
            | AstNodeKind::ExportDefaultDeclaration
            | AstNodeKind::ClassMember
            | AstNodeKind::ClassFieldDeclaration
            | AstNodeKind::ClassMethodDeclaration
            | AstNodeKind::ClassGetterDeclaration
            | AstNodeKind::ClassSetterDeclaration
            | AstNodeKind::ClassConstructorDeclaration
            | AstNodeKind::StaticBlockDeclaration
            | AstNodeKind::InterfaceMember
            | AstNodeKind::InterfaceFieldDeclaration
            | AstNodeKind::InterfaceMethodDeclaration
            | AstNodeKind::InterfaceGetterDeclaration
            | AstNodeKind::InterfaceSetterDeclaration
            | AstNodeKind::InterfaceCallSignature
            | AstNodeKind::InterfaceConstructSignature
            | AstNodeKind::Parameter
    )
}

fn state_annotations(node: &AstNode) -> Option<Vec<RuntimeValue>> {
    let values: &[AnnotationChild] = match &node.state {
        NodeState::ClassDeclaration(data) => data.annotations(),
        NodeState::InterfaceDeclaration(data) => data.annotations(),
        NodeState::EnumDeclaration(data) => data.annotations(),
        NodeState::FunctionDeclaration(data) => data.annotations(),
        NodeState::AnnotationDeclaration(data) => data.annotations(),
        NodeState::ImportDeclaration(data) => data.annotations(),
        NodeState::ClassMember(data) => data.annotations(),
        NodeState::InterfaceMember(data) => data.annotations(),
        NodeState::Parameter(data) => data.annotations(),
        _ => return None,
    };
    Some(values.iter().map(AnnotationChild::value).collect())
}

fn source_annotation_values(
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
    super::super::source_bridge::annotations(annotations, 0, source, Some(module))
        .into_iter()
        .map(|annotation| annotation.value())
        .collect()
}

fn annotations_for_span(
    model: &SemanticModel,
    module: ModuleId,
    span: Span,
) -> Option<Vec<Annotation>> {
    let ast = &model.modules().module(module).ast;
    for item in &ast.items {
        match item {
            ModuleItem::Import(declaration) if declaration.span == span => {
                return Some(declaration.annotations.clone());
            }
            ModuleItem::Export(declaration) if declaration.span == span => {
                return Some(declaration.annotations.clone());
            }
            ModuleItem::ExportDefault(declaration) if declaration.span == span => {
                return Some(declaration.annotations.clone());
            }
            ModuleItem::Statement(statement) => {
                if let StmtKind::Decl(declaration) = &statement.kind {
                    if let Some(annotations) = declaration_annotations(declaration, span) {
                        return Some(annotations);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn declaration_annotations(declaration: &Declaration, span: Span) -> Option<Vec<Annotation>> {
    let (own_span, own_annotations): (Span, Option<&[Annotation]>) = match declaration {
        Declaration::Class(declaration) => (declaration.span, Some(&declaration.annotations)),
        Declaration::Interface(declaration) => (declaration.span, Some(&declaration.annotations)),
        Declaration::Enum(declaration) => (declaration.span, Some(&declaration.annotations)),
        Declaration::TypeBlock(declaration) => (declaration.span, Some(&declaration.annotations)),
        Declaration::Function(declaration) => (declaration.span, Some(&declaration.annotations)),
        Declaration::Namespace(declaration) => (declaration.span, Some(&declaration.annotations)),
        Declaration::Annotation(declaration) => (declaration.span, Some(&declaration.annotations)),
        Declaration::Macro(declaration) => (declaration.span, Some(&declaration.annotations)),
        Declaration::DeclareGlobal(declaration) => (declaration.span, None),
    };
    if own_span == span {
        return Some(own_annotations.map_or_else(Vec::new, ToOwned::to_owned));
    }
    if !span_contains(own_span, span) {
        return None;
    }
    match declaration {
        Declaration::Class(declaration) => declaration
            .members
            .iter()
            .find_map(|member| class_member_annotations(member, span)),
        Declaration::Interface(declaration) => declaration
            .members
            .iter()
            .find_map(|member| interface_member_annotations(member, span)),
        Declaration::Enum(declaration) => {
            let tsp_syntax::ast::EnumBody::Tagged(members) = &declaration.body else {
                return None;
            };
            members.iter().find_map(|member| {
                member
                    .params
                    .iter()
                    .find_map(|parameter| parameter_annotations(parameter, span))
            })
        }
        Declaration::Function(declaration) => declaration
            .params
            .iter()
            .find_map(|parameter| parameter_annotations(parameter, span)),
        Declaration::Macro(declaration) => declaration
            .params
            .iter()
            .find_map(|parameter| parameter_annotations(parameter, span)),
        Declaration::Annotation(declaration) => declaration
            .constructor_params
            .iter()
            .flatten()
            .find_map(|parameter| parameter_annotations(parameter, span)),
        Declaration::Namespace(declaration) => {
            declaration.items.iter().find_map(|item| match item {
                NamespaceItem::Statement(statement) => {
                    let StmtKind::Decl(child) = &statement.kind else {
                        return None;
                    };
                    declaration_annotations(child, span)
                }
                NamespaceItem::Import(declaration) if declaration.span == span => {
                    Some(declaration.annotations.clone())
                }
                NamespaceItem::Export(declaration) if declaration.span == span => {
                    Some(declaration.annotations.clone())
                }
                _ => None,
            })
        }
        Declaration::TypeBlock(_) | Declaration::DeclareGlobal(_) => None,
    }
}

fn class_member_annotations(member: &ClassMember, span: Span) -> Option<Vec<Annotation>> {
    let (member_span, annotations, parameters): (
        _,
        &[Annotation],
        Vec<&tsp_syntax::ast::Parameter>,
    ) = match member {
        ClassMember::Field {
            span, annotations, ..
        } => (*span, annotations, Vec::new()),
        ClassMember::Method {
            span,
            annotations,
            params,
            ..
        } => (*span, annotations, params.iter().collect()),
        ClassMember::Getter {
            span, annotations, ..
        } => (*span, annotations, Vec::new()),
        ClassMember::Setter {
            span,
            annotations,
            param,
            ..
        } => (*span, annotations, vec![param.as_ref()]),
        ClassMember::Constructor {
            span,
            annotations,
            params,
            ..
        } => (*span, annotations, params.iter().collect()),
        ClassMember::StaticBlock { span, .. } => (*span, &[], Vec::new()),
    };
    if member_span == span {
        return Some(annotations.to_vec());
    }
    parameters
        .into_iter()
        .find_map(|parameter| parameter_annotations(parameter, span))
}

fn interface_member_annotations(member: &InterfaceMember, span: Span) -> Option<Vec<Annotation>> {
    let (member_span, annotations, parameters): (
        _,
        &[Annotation],
        Vec<&tsp_syntax::ast::Parameter>,
    ) = match member {
        InterfaceMember::Field {
            span, annotations, ..
        } => (*span, annotations, Vec::new()),
        InterfaceMember::Method {
            span,
            annotations,
            params,
            ..
        } => (*span, annotations, params.iter().collect()),
        InterfaceMember::Getter {
            span, annotations, ..
        } => (*span, annotations, Vec::new()),
        InterfaceMember::Setter {
            span,
            annotations,
            param,
            ..
        } => (*span, annotations, vec![param.as_ref()]),
        InterfaceMember::CallSignature {
            span,
            annotations,
            params,
            ..
        }
        | InterfaceMember::ConstructSignature {
            span,
            annotations,
            params,
            ..
        } => (*span, annotations, params.iter().collect()),
    };
    if member_span == span {
        return Some(annotations.to_vec());
    }
    parameters
        .into_iter()
        .find_map(|parameter| parameter_annotations(parameter, span))
}

fn parameter_annotations(
    parameter: &tsp_syntax::ast::Parameter,
    span: Span,
) -> Option<Vec<Annotation>> {
    (parameter.span == span).then(|| parameter.annotations.clone())
}

fn inherited_class_annotations(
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
    let ast = &model.modules().module(module).ast;
    ast.items.iter().find_map(|item| {
        let ModuleItem::Statement(statement) = item else {
            return None;
        };
        let StmtKind::Decl(declaration) = &statement.kind else {
            return None;
        };
        class_declaration_in(declaration, span)
    })
}

fn class_declaration_in(declaration: &Declaration, span: Span) -> Option<ClassDeclaration> {
    match declaration {
        Declaration::Class(class)
            if class.span == span || class.name.as_ref().is_some_and(|name| name.span == span) =>
        {
            Some(class.clone())
        }
        Declaration::Namespace(namespace) => namespace.items.iter().find_map(|item| {
            let NamespaceItem::Statement(statement) = item else {
                return None;
            };
            let StmtKind::Decl(child) = &statement.kind else {
                return None;
            };
            class_declaration_in(child, span)
        }),
        _ => None,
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
    let ast = &model.modules().module(symbol.module).ast;
    ast.items.iter().any(|item| {
        let ModuleItem::Statement(statement) = item else {
            return false;
        };
        let StmtKind::Decl(declaration) = &statement.kind else {
            return false;
        };
        annotation_declaration_marked_inherited(model, declaration, symbol.decl_span)
    })
}

fn annotation_declaration_marked_inherited(
    model: &SemanticModel,
    declaration: &Declaration,
    name_span: Span,
) -> bool {
    match declaration {
        Declaration::Annotation(annotation) if annotation.name.span == name_span => {
            annotation.annotations.iter().any(|meta| {
                model
                    .symbol_at_exact_span(meta.name.span)
                    .is_some_and(|symbol| {
                        let symbol = model.symbols().symbol(symbol);
                        symbol.kind == SymbolKind::Annotation && symbol.name == "Inherited"
                    })
            })
        }
        Declaration::Namespace(namespace) => namespace.items.iter().any(|item| {
            let NamespaceItem::Statement(statement) = item else {
                return false;
            };
            let StmtKind::Decl(child) = &statement.kind else {
                return false;
            };
            annotation_declaration_marked_inherited(model, child, name_span)
        }),
        _ => false,
    }
}

fn provenance(node: &AstNode) -> Option<(ModuleId, Span)> {
    Some((node.source_module()?, node.source_span()?))
}

fn validate_module_span(
    model: &SemanticModel,
    module: ModuleId,
    span: Span,
    operation: &str,
) -> Result<(), AstError> {
    validate_module(model, module, operation)?;
    (model.modules().module(module).source_id == span.source)
        .then_some(())
        .ok_or_else(|| {
            AstError::invalid(operation, "node provenance does not match semantic model")
        })
}

fn validate_module(
    model: &SemanticModel,
    module: ModuleId,
    operation: &str,
) -> Result<(), AstError> {
    model
        .modules()
        .modules
        .get(module.0 as usize)
        .map(|_| ())
        .ok_or_else(|| {
            AstError::invalid(operation, "module provenance is not in this semantic model")
        })
}

fn validate_source_snapshot(
    model: &SemanticModel,
    module: ModuleId,
    source: &SourceFileSnapshot,
    operation: &str,
) -> Result<ModuleId, AstError> {
    validate_module(model, module, operation)?;
    let loaded = model.modules().module(module);
    if loaded.source_id != source.source().id() || !source.shares_syntax_with(&loaded.ast) {
        return Err(AstError::invalid(
            operation,
            "source file does not belong to this semantic model",
        ));
    }
    Ok(module)
}

fn module_source_snapshot(
    snapshot: &TypeCheckerSnapshot,
    module: ModuleId,
) -> Arc<SourceFileSnapshot> {
    let model = snapshot.model();
    let loaded = model.modules().module(module);
    Arc::new(
        SourceFileSnapshot::new(
            model.sources().get(loaded.source_id).clone(),
            loaded.ast.clone(),
        )
        .with_module(module),
    )
}

fn declared_symbol(
    model: &SemanticModel,
    module: ModuleId,
    span: Span,
    kind: AstNodeKind,
) -> Result<Option<SymbolId>, AstError> {
    if matches!(
        kind,
        AstNodeKind::ImportDeclaration
            | AstNodeKind::ExportDeclaration
            | AstNodeKind::ExportDefaultDeclaration
            | AstNodeKind::ClassConstructorDeclaration
            | AstNodeKind::StaticBlockDeclaration
            | AstNodeKind::InterfaceCallSignature
            | AstNodeKind::InterfaceConstructSignature
            | AstNodeKind::ClassMember
            | AstNodeKind::InterfaceMember
            | AstNodeKind::Declaration
    ) {
        // These declared targets either introduce no value/type of their own
        // (imports, exports, constructors, and signatures) or are abstract
        // unions rather than a runtime representation. `Optional<Type>` has a
        // truthful answer for them: no type.
        return Ok(None);
    }

    let loaded = model.modules().module(module);
    let item = loaded.ast.items.iter().find(|item| item_span(item) == span);
    if let Some(item) = item {
        let name_span = match (kind, item) {
            (
                AstNodeKind::FunctionDeclaration,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Decl(declaration),
                    ..
                }),
            ) => match declaration.as_ref() {
                Declaration::Function(declaration) => {
                    declaration.name.as_ref().map(|name| name.span)
                }
                _ => {
                    return Err(AstError::invalid(
                        TYPE_OF,
                        "node kind does not match its source declaration",
                    ))
                }
            },
            (
                AstNodeKind::ClassDeclaration,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Decl(declaration),
                    ..
                }),
            ) => match declaration.as_ref() {
                Declaration::Class(declaration) => declaration.name.as_ref().map(|name| name.span),
                _ => {
                    return Err(AstError::invalid(
                        TYPE_OF,
                        "node kind does not match its source declaration",
                    ))
                }
            },
            (
                AstNodeKind::InterfaceDeclaration,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Decl(declaration),
                    ..
                }),
            ) => match declaration.as_ref() {
                Declaration::Interface(declaration) => Some(declaration.name.span),
                _ => {
                    return Err(AstError::invalid(
                        TYPE_OF,
                        "node kind does not match its source declaration",
                    ))
                }
            },
            (
                AstNodeKind::EnumDeclaration,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Decl(declaration),
                    ..
                }),
            ) => match declaration.as_ref() {
                Declaration::Enum(declaration) => Some(declaration.name.span),
                _ => {
                    return Err(AstError::invalid(
                        TYPE_OF,
                        "node kind does not match its source declaration",
                    ))
                }
            },
            (
                AstNodeKind::TypeDeclaration,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Decl(declaration),
                    ..
                }),
            ) => match declaration.as_ref() {
                Declaration::TypeBlock(declaration) => Some(declaration.name.span),
                _ => {
                    return Err(AstError::invalid(
                        TYPE_OF,
                        "node kind does not match its source declaration",
                    ))
                }
            },
            (
                AstNodeKind::NamespaceDeclaration,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Decl(declaration),
                    ..
                }),
            ) => match declaration.as_ref() {
                Declaration::Namespace(declaration) => Some(declaration.name.span),
                _ => {
                    return Err(AstError::invalid(
                        TYPE_OF,
                        "node kind does not match its source declaration",
                    ))
                }
            },
            (
                AstNodeKind::AnnotationDeclaration,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Decl(declaration),
                    ..
                }),
            ) => match declaration.as_ref() {
                Declaration::Annotation(declaration) => Some(declaration.name.span),
                _ => {
                    return Err(AstError::invalid(
                        TYPE_OF,
                        "node kind does not match its source declaration",
                    ))
                }
            },
            (
                AstNodeKind::MacroDeclaration,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Decl(declaration),
                    ..
                }),
            ) => match declaration.as_ref() {
                Declaration::Macro(declaration) => Some(declaration.name.span),
                _ => {
                    return Err(AstError::invalid(
                        TYPE_OF,
                        "node kind does not match its source declaration",
                    ))
                }
            },
            (
                AstNodeKind::TypeStatement,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::TypeAlias(declaration),
                    ..
                }),
            ) => Some(declaration.name.span),
            (
                AstNodeKind::VariableStatement,
                ModuleItem::Statement(tsp_syntax::ast::Statement {
                    kind: StmtKind::Variable(declaration),
                    ..
                }),
            ) => {
                let mut names = Vec::new();
                collect_binding_names(&declaration.pattern, &mut names);
                match names.as_slice() {
                    [] => return Ok(None),
                    [span] => Some(*span),
                    _ => {
                        // Destructuring has no single semantic type. Its
                        // declared target still has the optional answer.
                        return Ok(None);
                    }
                }
            }
            (AstNodeKind::DeclareGlobalDeclaration, ModuleItem::Statement(_)) => return Ok(None),
            _ => return Err(AstError::unsupported(TYPE_OF)),
        };
        let Some(name_span) = name_span else {
            return Ok(None);
        };
        return Ok(model.symbol_at_exact_span(name_span));
    }

    if kind == AstNodeKind::DeclareGlobalDeclaration {
        return Ok(None);
    }

    let mut candidates = model
        .symbols()
        .iter_symbols()
        .filter(|symbol| {
            symbol.module == module
                && span_contains(span, symbol.decl_span)
                && target_symbol_matches(kind, symbol.kind)
        })
        .map(|symbol| symbol.id)
        .collect::<Vec<_>>();
    candidates.sort_by_key(|&symbol| {
        let declaration = model.symbols().symbol(symbol);
        (declaration.decl_span.start, declaration.decl_span.end)
    });

    if kind == AstNodeKind::VariableStatement && candidates.len() > 1 {
        // Destructuring can introduce several independent semantic types.
        // There is no single truthful Optional<Type> answer for the target.
        return Ok(None);
    }
    Ok(candidates.first().copied())
}

fn target_symbol_matches(target: AstNodeKind, symbol: SymbolKind) -> bool {
    match target {
        AstNodeKind::ClassDeclaration => symbol == SymbolKind::Class,
        AstNodeKind::InterfaceDeclaration => symbol == SymbolKind::Interface,
        AstNodeKind::EnumDeclaration => symbol == SymbolKind::Enum,
        AstNodeKind::TypeDeclaration | AstNodeKind::TypeStatement => {
            matches!(symbol, SymbolKind::TypeAlias | SymbolKind::TypeBlock)
        }
        AstNodeKind::FunctionDeclaration
        | AstNodeKind::ClassMethodDeclaration
        | AstNodeKind::ClassGetterDeclaration
        | AstNodeKind::ClassSetterDeclaration
        | AstNodeKind::InterfaceMethodDeclaration
        | AstNodeKind::InterfaceGetterDeclaration
        | AstNodeKind::InterfaceSetterDeclaration => symbol == SymbolKind::Function,
        AstNodeKind::NamespaceDeclaration => symbol == SymbolKind::Namespace,
        AstNodeKind::AnnotationDeclaration => symbol == SymbolKind::Annotation,
        AstNodeKind::MacroDeclaration => symbol == SymbolKind::Macro,
        AstNodeKind::VariableStatement
        | AstNodeKind::ClassFieldDeclaration
        | AstNodeKind::InterfaceFieldDeclaration => {
            matches!(symbol, SymbolKind::Variable(_))
        }
        AstNodeKind::Parameter => symbol == SymbolKind::Parameter,
        _ => false,
    }
}

fn span_contains(outer: Span, inner: Span) -> bool {
    outer.source == inner.source && outer.start <= inner.start && inner.end <= outer.end
}

fn top_level_node_kind(kind: SymbolKind) -> Option<AstNodeKind> {
    match kind {
        SymbolKind::Class => Some(AstNodeKind::ClassDeclaration),
        SymbolKind::Interface => Some(AstNodeKind::InterfaceDeclaration),
        SymbolKind::Enum => Some(AstNodeKind::EnumDeclaration),
        SymbolKind::TypeAlias => Some(AstNodeKind::TypeStatement),
        SymbolKind::TypeBlock => Some(AstNodeKind::TypeDeclaration),
        SymbolKind::Function => Some(AstNodeKind::FunctionDeclaration),
        SymbolKind::Variable(_) => Some(AstNodeKind::VariableStatement),
        SymbolKind::Namespace => Some(AstNodeKind::NamespaceDeclaration),
        SymbolKind::Annotation => Some(AstNodeKind::AnnotationDeclaration),
        SymbolKind::Macro => Some(AstNodeKind::MacroDeclaration),
        SymbolKind::EnumMember | SymbolKind::Parameter | SymbolKind::TypeParameter => None,
    }
}

fn collect_binding_names(pattern: &BindingPattern, names: &mut Vec<Span>) {
    match pattern {
        BindingPattern::Ident { span, .. } => names.push(*span),
        BindingPattern::Array { elements, rest, .. } => {
            for element in elements.iter().flatten() {
                collect_binding_names(element, names);
            }
            if let Some(rest) = rest {
                collect_binding_names(rest, names);
            }
        }
    }
}

fn target_type(model: &SemanticModel, symbol: SymbolId) -> Option<TypeId> {
    let declaration = model.symbols().symbol(symbol);
    if matches!(declaration.kind, SymbolKind::Class | SymbolKind::Enum) {
        let args = model
            .registry()
            .type_params(symbol)
            .unwrap_or(&[])
            .iter()
            .map(|param| {
                param.default.or_else(|| {
                    model.types().find(&Type::TypeParam {
                        symbol: param.symbol,
                        name: param.name.clone(),
                    })
                })
            })
            .collect::<Option<Vec<_>>>()?;
        return model.types().find(&Type::Nominal { symbol, args });
    }
    match declaration.kind {
        SymbolKind::Namespace | SymbolKind::Annotation | SymbolKind::Macro => None,
        _ => model.type_of_symbol(symbol),
    }
}

fn item_span(item: &ModuleItem) -> Span {
    match item {
        ModuleItem::Import(declaration) => declaration.span,
        ModuleItem::Export(declaration) => declaration.span,
        ModuleItem::ExportDefault(declaration) => declaration.span,
        ModuleItem::Statement(statement) => statement.span,
    }
}

fn is_expression_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::Expression
            | AstNodeKind::Literal
            | AstNodeKind::IntLiteral
            | AstNodeKind::StringLiteral
            | AstNodeKind::BooleanLiteral
            | AstNodeKind::FloatLiteral
            | AstNodeKind::RegExpLiteral
            | AstNodeKind::NullLiteral
            | AstNodeKind::UndefinedLiteral
            | AstNodeKind::ArrayLiteral
            | AstNodeKind::TemplateLiteral
            | AstNodeKind::SpreadExpression
            | AstNodeKind::ThisExpression
            | AstNodeKind::SuperExpression
            | AstNodeKind::ParenthesizedExpression
            | AstNodeKind::UnaryExpression
            | AstNodeKind::UpdateExpression
            | AstNodeKind::BinaryExpression
            | AstNodeKind::AssignmentExpression
            | AstNodeKind::ConditionalExpression
            | AstNodeKind::InstanceOfExpression
            | AstNodeKind::AsExpression
            | AstNodeKind::Identifier
            | AstNodeKind::MemberExpression
            | AstNodeKind::IndexExpression
            | AstNodeKind::CallExpression
            | AstNodeKind::ArrowFunctionExpression
            | AstNodeKind::GeneratorFunctionExpression
            | AstNodeKind::MatchExpression
            | AstNodeKind::AwaitExpression
            | AstNodeKind::YieldExpression
            | AstNodeKind::ImportExpression
            | AstNodeKind::QuoteExpression
    )
}

fn is_type_node_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::TypeNode
            | AstNodeKind::TypeReference
            | AstNodeKind::UnionType
            | AstNodeKind::IntersectionType
            | AstNodeKind::ArrayType
            | AstNodeKind::TupleType
            | AstNodeKind::LiteralType
            | AstNodeKind::KeywordType
            | AstNodeKind::TypeQuery
            | AstNodeKind::IndexedAccessType
            | AstNodeKind::InferType
            | AstNodeKind::TypeMatch
            | AstNodeKind::ConditionalType
            | AstNodeKind::ParenthesizedType
    )
}

fn is_type_target_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::Declaration
            | AstNodeKind::ClassDeclaration
            | AstNodeKind::InterfaceDeclaration
            | AstNodeKind::EnumDeclaration
            | AstNodeKind::TypeDeclaration
            | AstNodeKind::FunctionDeclaration
            | AstNodeKind::NamespaceDeclaration
            | AstNodeKind::AnnotationDeclaration
            | AstNodeKind::MacroDeclaration
            | AstNodeKind::DeclareGlobalDeclaration
            | AstNodeKind::ImportDeclaration
            | AstNodeKind::ExportDeclaration
            | AstNodeKind::ExportDefaultDeclaration
            | AstNodeKind::TypeStatement
            | AstNodeKind::VariableStatement
            | AstNodeKind::ClassMember
            | AstNodeKind::ClassFieldDeclaration
            | AstNodeKind::ClassMethodDeclaration
            | AstNodeKind::ClassGetterDeclaration
            | AstNodeKind::ClassSetterDeclaration
            | AstNodeKind::ClassConstructorDeclaration
            | AstNodeKind::StaticBlockDeclaration
            | AstNodeKind::InterfaceMember
            | AstNodeKind::InterfaceFieldDeclaration
            | AstNodeKind::InterfaceMethodDeclaration
            | AstNodeKind::InterfaceGetterDeclaration
            | AstNodeKind::InterfaceSetterDeclaration
            | AstNodeKind::InterfaceCallSignature
            | AstNodeKind::InterfaceConstructSignature
            | AstNodeKind::Parameter
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macro_ast::AstNode;
    use tsp_sema::MemoryFs;
    use tsp_syntax::ast::{ClassMember, TypeKind, VariableStmt};

    fn call(
        checker: &RuntimeValue,
        member: &str,
        args: &[RuntimeValue],
    ) -> Result<RuntimeValue, AstError> {
        let handle = checker.ast_handle().unwrap();
        let result = handle.borrow_mut().call(checker, member, args);
        result
    }

    fn displayed_type(value: RuntimeValue) -> Option<String> {
        let node = value.ast_node()?;
        match node.state {
            NodeState::SemanticType(data) => Some(data.display()),
            _ => None,
        }
    }

    #[test]
    fn expression_query_uses_the_exact_expression_span() {
        let model = Arc::new(SemanticModel::analyze_file(
            "/type-checker-expression.tsp",
            "const value: Int = 1 + 2\n",
        ));
        let module = model.modules().entry;
        let loaded = model.modules().module(module);
        let expression = loaded
            .ast
            .items
            .iter()
            .find_map(|item| {
                let ModuleItem::Statement(statement) = item else {
                    return None;
                };
                let StmtKind::Variable(VariableStmt { default, .. }) = &statement.kind else {
                    return None;
                };
                default
                    .as_ref()
                    .map(|expression| (statement.span, expression))
            })
            .map(|(_, expression)| expression)
            .expect("binary expression");
        let source = model.sources().get(expression.span.source);
        let operand = RuntimeValue::ast(AstNode::bridged_in_module(
            AstNodeKind::BinaryExpression,
            source.slice(expression.span).to_owned(),
            expression.span,
            source,
            Some(module),
        ));
        let checker = value(Arc::new(TypeCheckerSnapshot::new(
            Arc::clone(&model),
            module,
        )));
        let inferred = call(&checker, "typeOf", &[operand]).unwrap();
        let node = inferred.ast_node().unwrap();
        let NodeState::SemanticType(data) = node.state else {
            panic!("typeOf did not return a semantic Type");
        };
        assert_eq!(data.display(), "Int");
    }

    #[test]
    fn type_node_qualified_name_reference_and_annotation_overloads_are_backed() {
        let source_text = r#"import { Inherited } from "std"
annotation Keep {}
@Inherited
annotation Propagate {}
@Keep
@Propagate
class Box {
  @Keep
  value: Int = 1
}
class Child extends Box {}
namespace N {
  export class Inner {}
}
function accepts(@Keep value: Box): Box { return value }
function takes(value: N.Inner): N.Inner { return value }
"#;
        let model = Arc::new(SemanticModel::analyze_file(
            "/type-checker-overloads.tsp",
            source_text,
        ));
        assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
        let module = model.modules().entry;
        let loaded = model.modules().module(module);
        let source = model.sources().get(loaded.source_id);

        let mut box_span = None;
        let mut child_span = None;
        let mut field_span = None;
        let mut parameter_span = None;
        let mut box_return = None;
        let mut qualified_return = None;
        let mut function_span = None;
        for item in &loaded.ast.items {
            let ModuleItem::Statement(statement) = item else {
                continue;
            };
            let StmtKind::Decl(declaration) = &statement.kind else {
                continue;
            };
            match declaration.as_ref() {
                Declaration::Class(class)
                    if class.name.as_ref().is_some_and(|n| n.name == "Box") =>
                {
                    box_span = Some(class.span);
                    field_span = class.members.first().map(|member| match member {
                        ClassMember::Field { span, .. } => *span,
                        _ => panic!("expected field"),
                    });
                }
                Declaration::Class(class)
                    if class.name.as_ref().is_some_and(|n| n.name == "Child") =>
                {
                    child_span = Some(class.span);
                }
                Declaration::Function(function)
                    if function.name.as_ref().is_some_and(|n| n.name == "accepts") =>
                {
                    function_span = Some(function.span);
                    parameter_span = function.params.first().map(|parameter| parameter.span);
                    box_return = function.return_type.as_ref();
                }
                Declaration::Function(function)
                    if function.name.as_ref().is_some_and(|n| n.name == "takes") =>
                {
                    qualified_return = function.return_type.as_ref();
                }
                _ => {}
            }
        }
        let checker = value(Arc::new(TypeCheckerSnapshot::new(
            Arc::clone(&model),
            module,
        )));

        let box_return = box_return.expect("Box return type");
        let TypeKind::Reference(box_reference) = &box_return.kind else {
            panic!("expected reference type");
        };
        let bridged_reference =
            crate::macro_ast::source_bridge::type_reference(box_reference, source, Some(module))
                .value();
        let box_type = call(&checker, "typeOf", std::slice::from_ref(&bridged_reference)).unwrap();
        assert!(displayed_type(box_type)
            .as_deref()
            .is_some_and(|ty| ty.contains("Box")));
        let resolved = call(&checker, "resolveDeclaration", &[bridged_reference]).unwrap();
        assert_eq!(
            resolved.ast_node().map(|node| node.kind()),
            Some(AstNodeKind::ClassDeclaration)
        );
        assert_eq!(
            resolved.ast_node().and_then(|node| node.source_span()),
            box_span
        );

        let qualified_return = qualified_return.expect("N.Inner return type");
        let TypeKind::Reference(qualified_reference) = &qualified_return.kind else {
            panic!("expected qualified reference type");
        };
        let bridged_qualified = crate::macro_ast::source_bridge::type_reference(
            qualified_reference,
            source,
            Some(module),
        )
        .value();
        let qualified = call(&bridged_qualified, "getTarget", &[]).unwrap();
        assert_eq!(
            qualified.ast_node().map(|node| node.kind()),
            Some(AstNodeKind::QualifiedName)
        );
        let resolved_qualified = call(&checker, "resolveDeclaration", &[qualified]).unwrap();
        assert_eq!(
            resolved_qualified.ast_node().map(|node| node.kind()),
            Some(AstNodeKind::ClassDeclaration)
        );
        let resolved_reference =
            call(&checker, "resolveDeclaration", &[bridged_qualified]).unwrap();
        assert_eq!(
            resolved_reference.ast_node().map(|node| node.kind()),
            Some(AstNodeKind::ClassDeclaration)
        );

        let bridged = |kind, span| {
            RuntimeValue::ast(AstNode::bridged_in_module(
                kind,
                source.slice(span).to_owned(),
                span,
                source,
                Some(module),
            ))
        };
        let annotations = call(
            &checker,
            "getAnnotations",
            &[bridged(AstNodeKind::ClassDeclaration, box_span.unwrap())],
        )
        .unwrap();
        let rendered: Vec<String> = annotations
            .as_sequence()
            .expect("annotation array")
            .borrow()
            .iter()
            .map(|annotation| annotation.ast_node().unwrap().render())
            .collect();
        assert_eq!(rendered, ["@Keep", "@Propagate"]);
        let inherited = call(
            &checker,
            "getAnnotations",
            &[bridged(
                AstNodeKind::ClassDeclaration,
                child_span.expect("child class span"),
            )],
        )
        .unwrap();
        let inherited: Vec<String> = inherited
            .as_sequence()
            .expect("inherited annotation array")
            .borrow()
            .iter()
            .map(|annotation| annotation.ast_node().unwrap().render())
            .collect();
        assert_eq!(inherited, ["@Propagate"]);
        assert_eq!(
            call(
                &checker,
                "getAnnotations",
                &[bridged(
                    AstNodeKind::ClassFieldDeclaration,
                    field_span.unwrap()
                )]
            )
            .unwrap()
            .as_sequence()
            .unwrap()
            .borrow()
            .len(),
            1
        );
        assert_eq!(
            call(
                &checker,
                "getAnnotations",
                &[bridged(AstNodeKind::Parameter, parameter_span.unwrap())]
            )
            .unwrap()
            .as_sequence()
            .unwrap()
            .borrow()
            .len(),
            1
        );
        assert!(call(
            &checker,
            "getAnnotations",
            &[bridged(
                AstNodeKind::FunctionDeclaration,
                function_span.unwrap()
            )]
        )
        .unwrap()
        .as_sequence()
        .unwrap()
        .borrow()
        .is_empty());

        let synthetic_type = RuntimeValue::ast(AstNode::bridged(
            AstNodeKind::KeywordType,
            "Int".into(),
            Span::new(source.id(), 0, 3),
            source,
        ));
        assert_eq!(
            call(&checker, "typeOf", &[synthetic_type]),
            Ok(RuntimeValue::Undefined)
        );
        let synthetic_name = RuntimeValue::ast(AstNode::bridged(
            AstNodeKind::QualifiedName,
            "A.B".into(),
            Span::new(source.id(), 0, 3),
            source,
        ));
        assert_eq!(
            call(&checker, "resolveDeclaration", &[synthetic_name]),
            Ok(RuntimeValue::Undefined)
        );
        assert_eq!(
            call(
                &checker,
                "resolveDeclaration",
                &[bridged(
                    AstNodeKind::IntLiteral,
                    Span::new(source.id(), 0, 1)
                )]
            ),
            Err(AstError::unsupported("TypeChecker.resolveDeclaration"))
        );
        assert_eq!(
            call(
                &checker,
                "getAnnotations",
                &[bridged(
                    AstNodeKind::IntLiteral,
                    Span::new(source.id(), 0, 1)
                )]
            ),
            Err(AstError::unsupported("TypeChecker.getAnnotations"))
        );
    }

    #[test]
    fn runtime_annotations_are_returned_without_inventing_inherited_ones() {
        let mut factory = crate::macro_ast::AstFactoryContext::default();
        let model_name = RuntimeValue::ast(AstNode::new(
            AstNodeKind::Identifier,
            NodeState::Identifier("model".into()),
        ));
        let annotation = factory
            .create("Annotation", std::slice::from_ref(&model_name))
            .unwrap();
        let class_name = RuntimeValue::ast(AstNode::new(
            AstNodeKind::Identifier,
            NodeState::Identifier("Box".into()),
        ));
        let class = factory
            .create(
                "ClassDeclaration",
                &[
                    class_name,
                    RuntimeValue::array(Vec::new()),
                    RuntimeValue::array(Vec::new()),
                    RuntimeValue::array(vec![annotation.clone()]),
                ],
            )
            .unwrap();
        let checker = value(Arc::new(TypeCheckerSnapshot::new(
            Arc::new(SemanticModel::analyze_file("/runtime-annotations.tsp", "")),
            ModuleId(0),
        )));
        let result = call(&checker, "getAnnotations", &[class]).unwrap();
        let sequence = result.as_sequence().unwrap();
        let sequence = sequence.borrow();
        assert_eq!(sequence.len(), 1);
        let actual = sequence[0].ast_handle().unwrap();
        let expected = annotation.ast_handle().unwrap();
        assert!(std::rc::Rc::ptr_eq(&actual, &expected));
    }

    #[test]
    fn declaration_member_parameter_and_no_value_types_stay_semantic() {
        let model = Arc::new(SemanticModel::analyze_file(
            "/type-checker-targets.tsp",
            "namespace Empty {}\nclass Box { value: Int = 1 }\nfunction accepts(parameter: String): String { return parameter }\n",
        ));
        assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
        let module = model.modules().entry;
        let source = model
            .sources()
            .get(model.modules().module(module).source_id);
        let mut class_span = None;
        let mut field_span = None;
        let mut parameter_span = None;
        let mut namespace_span = None;
        for item in &model.modules().module(module).ast.items {
            let ModuleItem::Statement(statement) = item else {
                continue;
            };
            if let StmtKind::Decl(declaration) = &statement.kind {
                match declaration.as_ref() {
                    Declaration::Class(class) => {
                        class_span = Some(class.span);
                        field_span = class.members.iter().find_map(|member| match member {
                            ClassMember::Field { span, .. } => Some(*span),
                            _ => None,
                        });
                    }
                    Declaration::Function(function) => {
                        parameter_span = function.params.first().map(|parameter| parameter.span);
                    }
                    Declaration::Namespace(namespace) => namespace_span = Some(namespace.span),
                    _ => {}
                }
            }
        }
        let bridged = |kind, span| {
            RuntimeValue::ast(AstNode::bridged_in_module(
                kind,
                source.slice(span).to_owned(),
                span,
                source,
                Some(module),
            ))
        };
        let checker = value(Arc::new(TypeCheckerSnapshot::new(
            Arc::clone(&model),
            module,
        )));
        let class_type = call(
            &checker,
            "typeOf",
            &[bridged(AstNodeKind::ClassDeclaration, class_span.unwrap())],
        )
        .unwrap();
        assert!(displayed_type(class_type)
            .as_deref()
            .is_some_and(|ty| ty.contains("Box")));
        let field_type = call(
            &checker,
            "typeOf",
            &[bridged(
                AstNodeKind::ClassFieldDeclaration,
                field_span.unwrap(),
            )],
        )
        .unwrap();
        assert_eq!(displayed_type(field_type).as_deref(), Some("Int"));
        let parameter_type = call(
            &checker,
            "typeOf",
            &[bridged(AstNodeKind::Parameter, parameter_span.unwrap())],
        )
        .unwrap();
        assert_eq!(displayed_type(parameter_type).as_deref(), Some("String"));
        assert_eq!(
            call(
                &checker,
                "typeOf",
                &[bridged(
                    AstNodeKind::NamespaceDeclaration,
                    namespace_span.unwrap()
                )]
            ),
            Ok(RuntimeValue::Undefined)
        );
        let isolated = RuntimeValue::ast(AstNode::bridged(
            AstNodeKind::IntLiteral,
            "1".to_owned(),
            field_span.unwrap(),
            source,
        ));
        assert_eq!(
            call(&checker, "typeOf", &[isolated]),
            Ok(RuntimeValue::Undefined)
        );
    }

    #[test]
    fn nested_declaration_resolution_returns_the_parameter_node() {
        let model = Arc::new(SemanticModel::analyze_file(
            "/type-checker-resolution.tsp",
            "function outer(value: Int): Int { return value }\n",
        ));
        let module = model.modules().entry;
        let source = model
            .sources()
            .get(model.modules().module(module).source_id);
        let parameter_span = model
            .modules()
            .module(module)
            .ast
            .items
            .iter()
            .find_map(|item| {
                let ModuleItem::Statement(statement) = item else {
                    return None;
                };
                let StmtKind::Decl(declaration) = &statement.kind else {
                    return None;
                };
                let Declaration::Function(function) = declaration.as_ref() else {
                    return None;
                };
                function.params.first().map(|parameter| {
                    let mut names = Vec::new();
                    collect_binding_names(&parameter.pattern, &mut names);
                    names[0]
                })
            })
            .unwrap();
        let identifier = RuntimeValue::ast(AstNode::bridged_in_module(
            AstNodeKind::Identifier,
            "value".to_owned(),
            parameter_span,
            source,
            Some(module),
        ));
        let checker = value(Arc::new(TypeCheckerSnapshot::new(model, module)));
        let resolved = call(&checker, "resolveDeclaration", &[identifier]).unwrap();
        let node = resolved.ast_node().unwrap();
        assert_eq!(node.kind(), AstNodeKind::Parameter);
        assert!(node.source_span().is_some_and(|span| {
            span.source == parameter_span.source
                && span.start <= parameter_span.start
                && parameter_span.end <= span.end
        }));
    }

    #[test]
    fn resolve_declaration_follows_an_import_to_its_original_module_node() {
        let files = MemoryFs::new()
            .with("/dep.tsp", "export function imported(): Int { return 1 }\n")
            .with(
                "/main.tsp",
                "import { imported } from \"./dep\"\nfunction main(): Int { return imported() }\n",
            );
        let model = Arc::new(SemanticModel::analyze_project("/main.tsp", &files));
        assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
        let module = model.modules().entry;
        let main_source = model.modules().module(module).source_id;
        let (&span, &target) = model
            .analysis()
            .span_refs
            .iter()
            .find(|(&span, &target)| {
                span.source == main_source
                    && model.symbols().symbol(target).module != module
                    && model.sources().get(span.source).slice(span) == "imported"
            })
            .expect("cross-module identifier reference");
        let source = model.sources().get(span.source);
        let identifier = RuntimeValue::ast(AstNode::bridged_in_module(
            AstNodeKind::Identifier,
            "imported".to_owned(),
            span,
            source,
            Some(module),
        ));
        let checker = value(Arc::new(TypeCheckerSnapshot::new(
            Arc::clone(&model),
            module,
        )));
        let resolved = call(&checker, "resolveDeclaration", &[identifier]).unwrap();
        let node = resolved.ast_node().unwrap();
        assert_eq!(node.kind(), AstNodeKind::FunctionDeclaration);
        assert_eq!(
            node.source_span().unwrap().source,
            model
                .modules()
                .module(model.symbols().symbol(target).module)
                .source_id
        );
    }
}
