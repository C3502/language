use super::common::*;

fn only_type(source: &str) -> TypeNode {
    let statement = only_statement(source);
    match statement.kind {
        StmtKind::TypeAlias(alias) => alias.ty,
        other => panic!("expected type alias, got {other:?}"),
    }
}

#[test]
fn parses_throw_statement() {
    let file = parse_ok("{ throw new ParseError(); }");
    let item = &file.items[0];
    let ModuleItem::Statement(statement) = item else {
        panic!("expected statement, got {item:?}");
    };
    let StmtKind::Block(block) = &statement.kind else {
        panic!("expected block, got {:?}", statement.kind);
    };
    let StmtKind::Throw(throw) = &block.statements[0].kind else {
        panic!("expected throw, got {:?}", block.statements[0].kind);
    };
    assert!(matches!(
        throw.value.kind,
        ExprKind::Call { is_new: true, .. }
    ));

    parse_err("throw;", "expected");
    parse_err("throw 1 2;", "expected");
}

#[test]
fn inline_function_types_are_rejected() {
    let message = "inline arrow function types are not supported; declare a function-signature interface instead (e.g. `interface Fn { (...): R }`)";
    for source in [
        "type F = () => Int;",
        "type F = (value: Int) => Int;",
        "type F = <T>(value: T) => T;",
        "type F = @Throws(ParseError) () => Int;",
        "type F = @Inject(Capability) (value: Int) => Int;",
    ] {
        let result = parse_err(source, message);
        assert_eq!(
            result
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.message == message)
                .count(),
            1,
            "expected one inline-arrow diagnostic for {source:?}"
        );
    }
}

#[test]
fn function_contract_annotations_belong_on_interface_declarations() {
    let file = parse_ok(
        r#"
        @Throws(ParseError)
        @Inject(Capability)
        interface Callback<T> {
          (value: Int): T
        }
        type Parenthesized = (Int | String)[];
        "#,
    );
    let ModuleItem::Statement(statement) = &file.items[0] else {
        panic!("expected interface statement, got {:?}", file.items[0]);
    };
    let StmtKind::Decl(declaration) = &statement.kind else {
        panic!("expected declaration, got {:?}", statement.kind);
    };
    let Declaration::Interface(interface) = &**declaration else {
        panic!("expected interface, got {declaration:?}");
    };
    assert_eq!(interface.annotations.len(), 2);
    assert!(matches!(
        interface.members.as_slice(),
        [InterfaceMember::CallSignature { .. }]
    ));
    let ty = only_type("type Parenthesized = (Int | String)[];");
    assert!(matches!(ty.kind, TypeKind::Array(_)));
}

#[test]
fn annotation_arguments_support_generic_and_qualified_types() {
    let file = parse_ok(
        r#"
        @Inject(Repository<User>) class C {}
        @Throws(MyError<Int>) function f() {}
        @Throws(Mod.ParseError, Other.Error) function g() {}
        @Platform(PlatformTarget.Windows) const x = 1;
        @Doc("tag") const y = 2;
        "#,
    );
    let ModuleItem::Statement(statement) = &file.items[0] else {
        panic!("expected statement, got {:?}", file.items[0]);
    };
    let StmtKind::Decl(declaration) = &statement.kind else {
        panic!("expected declaration, got {:?}", statement.kind);
    };
    let Declaration::Class(class) = &**declaration else {
        panic!("expected class, got {declaration:?}");
    };
    let args = class.annotations[0].arguments.as_ref().unwrap();
    assert_eq!(args.len(), 1);
    let AnnotationArg::Type(ty) = &args[0] else {
        panic!("expected type annotation argument, got {:?}", args[0]);
    };
    let TypeKind::Reference(reference) = &ty.kind else {
        panic!("expected type reference, got {ty:?}");
    };
    assert_eq!(reference.type_args.len(), 1);

    let ModuleItem::Statement(statement) = &file.items[1] else {
        panic!("expected statement, got {:?}", file.items[1]);
    };
    let StmtKind::Decl(declaration) = &statement.kind else {
        panic!("expected declaration, got {:?}", statement.kind);
    };
    let Declaration::Function(function) = &**declaration else {
        panic!("expected function, got {declaration:?}");
    };
    match &function.annotations[0].arguments.as_ref().unwrap()[0] {
        AnnotationArg::Type(ty) => match &ty.kind {
            TypeKind::Reference(reference) => assert_eq!(reference.type_args.len(), 1),
            other => panic!("expected reference type, got {other:?}"),
        },
        other => panic!("expected type argument, got {other:?}"),
    }

    // Qualified type names without type arguments stay plain expressions (member access)...
    let ModuleItem::Statement(statement) = &file.items[2] else {
        panic!("expected statement, got {:?}", file.items[2]);
    };
    let StmtKind::Decl(declaration) = &statement.kind else {
        panic!("expected declaration, got {:?}", statement.kind);
    };
    let Declaration::Function(function) = &**declaration else {
        panic!("expected function, got {declaration:?}");
    };
    let args = function.annotations[0].arguments.as_ref().unwrap();
    assert_eq!(args.len(), 2);
    assert!(
        matches!(&args[0], AnnotationArg::Expr(e) if matches!(e.kind, ExprKind::Member { .. }))
    );
    assert!(
        matches!(&args[1], AnnotationArg::Expr(e) if matches!(e.kind, ExprKind::Member { .. }))
    );

    // ...and ordinary expression / string annotation arguments keep working.
    let ModuleItem::Statement(statement) = &file.items[3] else {
        panic!("expected statement, got {:?}", file.items[3]);
    };
    let StmtKind::Variable(_) = &statement.kind else {
        panic!("expected variable statement, got {:?}", statement.kind);
    };
    let args = statement.annotations[0].arguments.as_ref().unwrap();
    assert!(
        matches!(&args[0], AnnotationArg::Expr(e) if matches!(e.kind, ExprKind::Member { .. }))
    );
    let ModuleItem::Statement(statement) = &file.items[4] else {
        panic!("expected statement, got {:?}", file.items[4]);
    };
    let StmtKind::Variable(_) = &statement.kind else {
        panic!("expected variable statement, got {:?}", statement.kind);
    };
    let args = statement.annotations[0].arguments.as_ref().unwrap();
    assert!(
        matches!(&args[0], AnnotationArg::Expr(e) if matches!(&e.kind, ExprKind::Literal(literal) if matches!(literal.kind, LiteralKind::String(_))))
    );
}

#[test]
fn throws_accepts_never_keyword_type_argument() {
    let file = parse_ok(
        r#"
        @Throws(never)
        function pure(): Int { return 1; }
        "#,
    );
    let ModuleItem::Statement(statement) = &file.items[0] else {
        panic!("expected statement, got {:?}", file.items[0]);
    };
    let StmtKind::Decl(declaration) = &statement.kind else {
        panic!("expected declaration, got {:?}", statement.kind);
    };
    let Declaration::Function(function) = &**declaration else {
        panic!("expected function, got {declaration:?}");
    };
    let args = function.annotations[0]
        .arguments
        .as_ref()
        .expect("throws arguments");
    assert_eq!(args.len(), 1);
    let AnnotationArg::Type(ty) = &args[0] else {
        panic!("expected type annotation argument, got {:?}", args[0]);
    };
    assert!(
        matches!(ty.kind, TypeKind::Keyword(KeywordType::Never)),
        "expected never keyword type, got {ty:?}"
    );
}

#[test]
fn annotation_arguments_preserve_spread_markers() {
    let file = parse_ok(r#"@needsTwo(...[1, 2]) function f(): Int { return 1; }"#);
    let ModuleItem::Statement(statement) = &file.items[0] else {
        panic!("expected statement, got {:?}", file.items[0]);
    };
    let StmtKind::Decl(declaration) = &statement.kind else {
        panic!("expected declaration, got {:?}", statement.kind);
    };
    let Declaration::Function(function) = &**declaration else {
        panic!("expected function, got {declaration:?}");
    };
    let args = function.annotations[0].arguments.as_ref().unwrap();
    assert_eq!(args.len(), 1);
    assert!(args[0].is_spread());
    assert!(matches!(args[0], AnnotationArg::Spread(_)));
    assert!(args[0].as_expr().is_some());
}
