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
        NodeState::Host(HostState::SemanticType(data)) => Some(data.display()),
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
    let NodeState::Host(HostState::SemanticType(data)) = node.state else {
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
            Declaration::Class(class) if class.name.as_ref().is_some_and(|n| n.name == "Box") => {
                box_span = Some(class.span);
                field_span = class.members.first().map(|member| match member {
                    ClassMember::Field { span, .. } => *span,
                    _ => panic!("expected field"),
                });
            }
            Declaration::Class(class) if class.name.as_ref().is_some_and(|n| n.name == "Child") => {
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
    let bridged_qualified =
        crate::macro_ast::source_bridge::type_reference(qualified_reference, source, Some(module))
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
    let resolved_reference = call(&checker, "resolveDeclaration", &[bridged_qualified]).unwrap();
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
