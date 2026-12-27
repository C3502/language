//! Read-only `TypeChecker` queries over the expansion's semantic snapshot.

use std::sync::Arc;

use tsp_diagnostics::Span;
use tsp_sema::ty::{Type, TypeId};
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::{BindingPattern, Declaration, ModuleItem, StmtKind};

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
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
            Err(AstError::unsupported(operation))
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
        return Err(AstError::unsupported(TYPE_OF));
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
    if node.kind() != AstNodeKind::Identifier {
        return Err(AstError::unsupported(OPERATION));
    }
    let Some((module, span)) = provenance(&node) else {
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
    if Some(actual) != top_level_node_kind(symbol.kind) {
        // Returning the enclosing top-level item for a nested declaration
        // would be a semantically misleading definition.
        return Err(AstError::unsupported(OPERATION));
    }
    let item_span = declaration
        .ast_node()
        .and_then(|node| node.source_span())
        .ok_or_else(|| AstError::unsupported(OPERATION))?;
    let direct = declared_symbol(model, symbol.module, item_span, actual)?;
    if direct != Some(symbol.id) {
        return Err(AstError::unsupported(OPERATION));
    }
    Ok(declaration)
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
                        return Err(AstError::unsupported(TYPE_OF));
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

    if matches!(
        kind,
        AstNodeKind::ClassConstructorDeclaration
            | AstNodeKind::InterfaceCallSignature
            | AstNodeKind::InterfaceConstructSignature
            | AstNodeKind::ClassMember
            | AstNodeKind::InterfaceMember
            | AstNodeKind::Declaration
    ) {
        return Err(AstError::unsupported(TYPE_OF));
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

    if matches!(
        kind,
        AstNodeKind::VariableStatement | AstNodeKind::Parameter
    ) && candidates.len() > 1
    {
        // Destructuring can introduce several independent semantic types.
        // There is no single truthful Optional<Type> answer for the target.
        return Err(AstError::unsupported(TYPE_OF));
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
            | AstNodeKind::TypeStatement
            | AstNodeKind::VariableStatement
            | AstNodeKind::ClassMember
            | AstNodeKind::ClassFieldDeclaration
            | AstNodeKind::ClassMethodDeclaration
            | AstNodeKind::ClassGetterDeclaration
            | AstNodeKind::ClassSetterDeclaration
            | AstNodeKind::ClassConstructorDeclaration
            | AstNodeKind::InterfaceMember
            | AstNodeKind::InterfaceFieldDeclaration
            | AstNodeKind::InterfaceMethodDeclaration
            | AstNodeKind::InterfaceGetterDeclaration
            | AstNodeKind::InterfaceSetterDeclaration
            | AstNodeKind::Parameter
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macro_ast::AstNode;
    use tsp_sema::MemoryFs;
    use tsp_syntax::ast::{ClassMember, VariableStmt};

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
    fn unsupported_overload_shapes_trap_instead_of_returning_undefined() {
        let model = Arc::new(SemanticModel::analyze_file(
            "/type-checker-unsupported.tsp",
            "function value(): Int { return 1 }\n",
        ));
        let module = model.modules().entry;
        let loaded = model.modules().module(module);
        let return_type = loaded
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
                function.return_type.as_ref()
            })
            .expect("return type");
        let source = model.sources().get(return_type.span.source);
        let type_node = RuntimeValue::ast(AstNode::bridged_in_module(
            AstNodeKind::KeywordType,
            source.slice(return_type.span).to_owned(),
            return_type.span,
            source,
            Some(module),
        ));
        let checker = value(Arc::new(TypeCheckerSnapshot::new(
            Arc::clone(&model),
            module,
        )));
        assert_eq!(
            call(&checker, "typeOf", &[type_node]),
            Err(AstError::unsupported("TypeChecker.typeOf"))
        );

        let qualified = RuntimeValue::ast(AstNode::bridged(
            AstNodeKind::QualifiedName,
            "A.B".to_owned(),
            Span::new(return_type.span.source, 0, 3),
            source,
        ));
        assert_eq!(
            call(&checker, "resolveDeclaration", &[qualified]),
            Err(AstError::unsupported("TypeChecker.resolveDeclaration"))
        );
        let reference = RuntimeValue::ast(AstNode::bridged(
            AstNodeKind::TypeReference,
            "A".to_owned(),
            Span::new(return_type.span.source, 0, 1),
            source,
        ));
        assert_eq!(
            call(&checker, "resolveDeclaration", &[reference]),
            Err(AstError::unsupported("TypeChecker.resolveDeclaration"))
        );
        let annotation_target = RuntimeValue::ast(AstNode::bridged(
            AstNodeKind::FunctionDeclaration,
            "function value(): Int".to_owned(),
            Span::new(return_type.span.source, 0, 1),
            source,
        ));
        assert_eq!(
            call(&checker, "getAnnotations", &[annotation_target]),
            Err(AstError::unsupported("TypeChecker.getAnnotations"))
        );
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
    fn nested_declaration_resolution_traps_instead_of_returning_its_enclosing_node() {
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
        assert_eq!(
            call(&checker, "resolveDeclaration", &[identifier]),
            Err(AstError::unsupported("TypeChecker.resolveDeclaration"))
        );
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
