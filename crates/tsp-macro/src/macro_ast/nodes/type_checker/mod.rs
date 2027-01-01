//! Read-only `TypeChecker` queries over the expansion's semantic snapshot.

use std::sync::Arc;

use tsp_diagnostics::Span;
use tsp_sema::ty::{Type, TypeId};
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::{BindingPattern, Declaration, ModuleItem, StmtKind};

use super::super::core::{HostState, NodeState};
use super::super::{
    check_arity, AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::annotation::AnnotationChild;

mod annotations;
use super::{semantic_type, source_file};
use crate::eval::host::{SourceFileSnapshot, TypeCheckerSnapshot};
use annotations::{inherited_class_annotations, source_annotation_values};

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
        NodeState::Host(HostState::TypeChecker(TypeCheckerData { snapshot })),
    ))
}

fn invoke(
    node: &mut AstNode,
    _receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let NodeState::Host(HostState::TypeChecker(data)) = &node.state else {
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
            | AstNodeKind::EffectDeclaration
            | AstNodeKind::EffectOperation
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
        NodeState::EffectDeclaration(data) => data.annotations(),
        NodeState::EffectOperation(data) => data.annotations(),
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
        SymbolKind::Effect => Some(AstNodeKind::EffectDeclaration),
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
            | AstNodeKind::EffectDeclaration
            | AstNodeKind::EffectOperation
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
mod tests;
