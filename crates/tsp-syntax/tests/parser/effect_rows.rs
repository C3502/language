use super::common::*;

fn only_type(source: &str) -> TypeNode {
    let statement = only_statement(source);
    match statement.kind {
        StmtKind::TypeAlias(alias) => alias.ty,
        other => panic!("expected type alias, got {other:?}"),
    }
}

fn alias_reference(source: &str) -> TypeReference {
    match only_type(source).kind {
        TypeKind::Reference(reference) => reference,
        other => panic!("expected type reference, got {other:?}"),
    }
}

fn first_function(file: &SourceFile) -> &FunctionDeclaration {
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(declaration),
            ..
        }) => match declaration.as_ref() {
            Declaration::Function(function) => function,
            other => panic!("expected function declaration, got {other:?}"),
        },
        other => panic!("expected function declaration, got {other:?}"),
    }
}

fn type_names(nodes: &[TypeNode]) -> Vec<&str> {
    nodes
        .iter()
        .map(|node| match &node.kind {
            TypeKind::Reference(reference) => reference.name.parts.last().unwrap().name.as_str(),
            other => panic!("expected type reference, got {other:?}"),
        })
        .collect()
}

#[test]
fn parses_effect_row_type_parameters() {
    let file = parse_ok("interface Box<T with E> {}");
    let ModuleItem::Statement(Statement {
        kind: StmtKind::Decl(declaration),
        ..
    }) = &file.items[0]
    else {
        panic!("expected declaration");
    };
    let Declaration::Interface(interface) = declaration.as_ref() else {
        panic!("expected interface");
    };
    assert_eq!(interface.type_params.len(), 2);
    assert!(!interface.type_params[0].is_effect_row);
    assert_eq!(interface.type_params[0].name.name, "T");
    assert!(interface.type_params[1].is_effect_row);
    assert_eq!(interface.type_params[1].name.name, "E");
    assert!(interface.type_params[1].constraint.is_none());
    assert!(interface.type_params[1].default.is_none());

    let params = |source: &str| -> Vec<(String, bool)> {
        let file = parse_ok(source);
        let ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(declaration),
            ..
        }) = &file.items[0]
        else {
            panic!("expected declaration");
        };
        let Declaration::Interface(interface) = declaration.as_ref() else {
            panic!("expected interface");
        };
        interface
            .type_params
            .iter()
            .map(|param| (param.name.name.clone(), param.is_effect_row))
            .collect()
    };

    assert_eq!(
        params("interface A<T, U with E> {}"),
        vec![
            ("T".to_string(), false),
            ("U".to_string(), false),
            ("E".to_string(), true),
        ]
    );
    assert_eq!(
        params("interface A<T with E1, E2> {}"),
        vec![
            ("T".to_string(), false),
            ("E1".to_string(), true),
            ("E2".to_string(), true),
        ]
    );
    assert_eq!(
        params("interface A<with E> {}"),
        vec![("E".to_string(), true)]
    );
}

#[test]
fn rejects_data_type_parameters_after_with() {
    parse_err("interface A<T with E, U extends Base> {}", "");
    parse_err("interface A<T with E extends Other> {}", "");
    parse_err(
        "interface A<T with> {}",
        "expected an effect-row identifier",
    );
}

#[test]
fn parses_effect_row_type_arguments() {
    let reference = alias_reference("type B = Box<Int with Policy, ParseError>;");
    assert_eq!(type_names(&reference.type_args), vec!["Int"]);
    assert_eq!(
        type_names(&reference.effect_args),
        vec!["Policy", "ParseError"]
    );

    let reference = alias_reference("type B = Box<Int, String with Policy>;");
    assert_eq!(type_names(&reference.type_args), vec!["Int", "String"]);
    assert_eq!(type_names(&reference.effect_args), vec!["Policy"]);

    let reference = alias_reference("type B = Runnable<with Policy>;");
    assert!(reference.type_args.is_empty());
    assert_eq!(type_names(&reference.effect_args), vec!["Policy"]);

    let reference = alias_reference("type B = Box<Int>;");
    assert_eq!(type_names(&reference.type_args), vec!["Int"]);
    assert!(reference.effect_args.is_empty());

    let ty = only_type("type A = Action<T with E>[];");
    let TypeKind::Array(element) = ty.kind else {
        panic!("expected array type");
    };
    let TypeKind::Reference(reference) = element.kind else {
        panic!("expected reference element");
    };
    assert_eq!(type_names(&reference.type_args), vec!["T"]);
    assert_eq!(type_names(&reference.effect_args), vec!["E"]);
}

#[test]
fn parses_effect_row_call_type_arguments() {
    let expr = only_expr("run<Int with Policy>(value);");
    let ExprKind::Call {
        type_args,
        effect_args,
        ..
    } = expr.kind
    else {
        panic!("expected call expression");
    };
    assert_eq!(type_names(&type_args), vec!["Int"]);
    assert_eq!(type_names(&effect_args), vec!["Policy"]);

    let expr = only_expr("new LazyBox<Int with Policy, ParseError>(fn);");
    let ExprKind::Call {
        is_new,
        type_args,
        effect_args,
        ..
    } = expr.kind
    else {
        panic!("expected call expression");
    };
    assert!(is_new);
    assert_eq!(type_names(&type_args), vec!["Int"]);
    assert_eq!(type_names(&effect_args), vec!["Policy", "ParseError"]);
}

#[test]
fn parses_trailing_with_effect_clauses() {
    let file = parse_ok("function run<T with E>(box: Box<T with E>): T with E { throw E }");
    let function = first_function(&file);
    assert_eq!(type_names(&function.with_effects), vec!["E"]);
    assert_eq!(function.type_params.len(), 2);
    assert!(function.type_params[1].is_effect_row);

    let file =
        parse_ok("function runAll<T with E>(items: T[]): T[] with E, Logger { return items }");
    let function = first_function(&file);
    assert_eq!(type_names(&function.with_effects), vec!["E", "Logger"]);

    let file = parse_ok(
        r#"
        class LazyBox<T with E> {
          run(): T with E { throw E }
          runAll(): T[] with E, Logger { throw E }
        }
        "#,
    );
    let ModuleItem::Statement(Statement {
        kind: StmtKind::Decl(declaration),
        ..
    }) = &file.items[0]
    else {
        panic!("expected declaration");
    };
    let Declaration::Class(class) = declaration.as_ref() else {
        panic!("expected class");
    };
    let effects: Vec<Vec<&str>> = class
        .members
        .iter()
        .filter_map(|member| match member {
            ClassMember::Method { with_effects, .. } => Some(type_names(with_effects)),
            _ => None,
        })
        .collect();
    assert_eq!(effects, vec![vec!["E"], vec!["E", "Logger"]]);

    let file = parse_ok(
        r#"
        interface Box<T with E> {
          run(): T with E
          (): T with E
          runAll(): T[] with E, Logger
        }
        "#,
    );
    let ModuleItem::Statement(Statement {
        kind: StmtKind::Decl(declaration),
        ..
    }) = &file.items[0]
    else {
        panic!("expected declaration");
    };
    let Declaration::Interface(interface) = declaration.as_ref() else {
        panic!("expected interface");
    };
    let mut effects = Vec::new();
    for member in &interface.members {
        match member {
            InterfaceMember::Method { with_effects, .. }
            | InterfaceMember::CallSignature { with_effects, .. } => {
                effects.push(type_names(with_effects))
            }
            _ => {}
        }
    }
    assert_eq!(effects, vec![vec!["E"], vec!["E"], vec!["E", "Logger"]]);

    let StmtKind::Variable(variable) = only_statement("const fn = (): Int with Policy => 1;").kind
    else {
        panic!("expected variable statement");
    };
    let Some(default) = variable.default else {
        panic!("expected initializer");
    };
    let ExprKind::ArrowFunction(arrow) = default.kind else {
        panic!("expected arrow function");
    };
    assert_eq!(type_names(&arrow.with_effects), vec!["Policy"]);
}

#[test]
fn contextual_with_does_not_break_member_access() {
    let expr = only_expr("obj.with;");
    let ExprKind::Member { property, .. } = expr.kind else {
        panic!("expected member access");
    };
    assert_eq!(property.name, "with");

    let expr = only_expr("obj.with(x);");
    let ExprKind::Call { callee, .. } = expr.kind else {
        panic!("expected call expression");
    };
    let ExprKind::Member { property, .. } = callee.kind else {
        panic!("expected member callee");
    };
    assert_eq!(property.name, "with");

    let expr = only_expr("with;");
    let ExprKind::Ident(ident) = expr.kind else {
        panic!("expected identifier expression");
    };
    assert_eq!(ident.name, "with");

    let statement = only_statement("const with = 1;");
    let StmtKind::Variable(variable) = statement.kind else {
        panic!("expected variable statement");
    };
    let BindingPattern::Ident { name, .. } = variable.pattern else {
        panic!("expected identifier pattern");
    };
    assert_eq!(name.name, "with");
}
