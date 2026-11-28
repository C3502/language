use tsp::ast::*;
use tsp::parse;

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

fn parse_error_messages(source: &str) -> Vec<String> {
    parse(source)
        .expect_err("expected source to fail parsing")
        .into_iter()
        .map(|diagnostic| diagnostic.to_string())
        .collect()
}

fn assert_parse_error_contains(source: &str, expected: &str) {
    let messages = parse_error_messages(source);
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {messages:?}"
    );
}

fn variable_import(source_file: &SourceFile, index: usize) -> &ImportExpression {
    let StatementKind::Variable(variable) = &source_file.statements[index].kind else {
        panic!("expected a variable statement at index {index}");
    };
    let Some(Expression {
        kind: ExpressionKind::Import(import),
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected a dynamic import at index {index}");
    };
    import.as_ref()
}

#[test]
fn parses_string_module_export_names_and_default_aliases() {
    let source_file = parse_ok(r#"import { "content-type" as ct } from "./headers""#);
    let StatementKind::Import(import) = &source_file.statements[0].kind else {
        panic!("expected an import declaration");
    };
    assert!(!import.is_type_only);
    assert!(import.default_import.is_none());
    assert_eq!(import.named_imports.len(), 1);
    let specifier = &import.named_imports[0];
    assert!(matches!(
        &specifier.imported,
        ModuleExportName::String(name) if name.value == "content-type"
    ));
    assert_eq!(
        specifier
            .local
            .as_ref()
            .map(|identifier| identifier.name.as_str()),
        Some("ct")
    );
    assert_eq!(import.source.value, "./headers");

    let source_file = parse_ok(r#"export { x as "content-type" } from "./headers""#);
    let StatementKind::Export(export) = &source_file.statements[0].kind else {
        panic!("expected an export declaration");
    };
    let ExportKind::Named {
        is_type_only: false,
        specifiers,
        source: Some(source),
    } = &export.kind
    else {
        panic!("expected a named re-export");
    };
    assert_eq!(source.value, "./headers");
    assert_eq!(specifiers.len(), 1);
    assert!(matches!(
        &specifiers[0].local,
        ModuleExportName::Identifier(identifier) if identifier.name == "x"
    ));
    assert!(matches!(
        &specifiers[0].exported,
        Some(ModuleExportName::String(name)) if name.value == "content-type"
    ));

    let source_file = parse_ok(r#"export { x as default } from "./x""#);
    let StatementKind::Export(export) = &source_file.statements[0].kind else {
        panic!("expected an export declaration");
    };
    let ExportKind::Named { specifiers, .. } = &export.kind else {
        panic!("expected a named re-export");
    };
    assert!(matches!(
        &specifiers[0].exported,
        Some(ModuleExportName::Identifier(identifier)) if identifier.name == "default"
    ));

    let source_file = parse_ok(r#"export * as default from "./x""#);
    let StatementKind::Export(export) = &source_file.statements[0].kind else {
        panic!("expected an export declaration");
    };
    assert!(matches!(
        &export.kind,
        ExportKind::All {
            is_type_only: false,
            namespace: Some(ModuleExportName::Identifier(namespace)),
            source,
        } if namespace.name == "default" && source.value == "./x"
    ));

    let source_file = parse_ok(r#"import type from "./x""#);
    let StatementKind::Import(import) = &source_file.statements[0].kind else {
        panic!("expected a default import");
    };
    assert!(!import.is_type_only);
    let default_import = import
        .default_import
        .as_ref()
        .expect("expected a default binding named type");
    assert_eq!(default_import.name, "type");
    assert!(import.named_imports.is_empty());
    assert!(import.namespace_import.is_none());
    assert_eq!(import.source.value, "./x");
}

#[test]
fn parses_throws_type_syntax_forms() {
    let source_file = parse_ok(
        r#"
@Throws(E)
@Throws(E[])
@Throws(() => E)
@Throws([E, F])
@Throws(-1)
@Throws(`E${Suffix}`)
@Throws(Namespace.Error)
@Throws(E, ...MoreErrors)
function risky<E extends Error>(): void {}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function declaration");
    };
    assert_eq!(function.annotations.len(), 8);
    for annotation in &function.annotations {
        assert_eq!(annotation.name.segments.len(), 1);
        assert_eq!(annotation.name.segments[0].name, "Throws");
    }

    assert!(matches!(
        function.annotations[0].arguments.as_slice(),
        [AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Named { name, .. },
            ..
        })] if name.name == "E"
    ));
    assert!(matches!(
        function.annotations[1].arguments.as_slice(),
        [AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Array(inner),
            ..
        })] if matches!(
            &inner.kind,
            TypeNodeKind::Named { name, .. } if name.name == "E"
        )
    ));
    assert!(matches!(
        function.annotations[2].arguments.as_slice(),
        [AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Function(function_type),
            ..
        })] if !function_type.is_construct
            && matches!(
                &function_type.type_node.kind,
                TypeNodeKind::Named { name, .. } if name.name == "E"
            )
    ));
    assert!(matches!(
        function.annotations[3].arguments.as_slice(),
        [AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Tuple(elements),
            ..
        })] if elements.len() == 2
            && matches!(
                &elements[0].kind,
                TypeNodeKind::Named { name, .. } if name.name == "E"
            )
            && matches!(
                &elements[1].kind,
                TypeNodeKind::Named { name, .. } if name.name == "F"
            )
    ));
    assert!(matches!(
        function.annotations[4].arguments.as_slice(),
        [AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Literal(TypeLiteral::Number(value)),
            ..
        })] if value == "-1"
    ));
    assert!(matches!(
        function.annotations[5].arguments.as_slice(),
        [AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::TemplateLiteral(template),
            ..
        })] if template.types.len() == 1
    ));
    assert!(matches!(
        function.annotations[6].arguments.as_slice(),
        [AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Qualified { name, .. },
            ..
        })] if name.segments.len() == 2
            && name.segments[0].name == "Namespace"
            && name.segments[1].name == "Error"
    ));
    assert!(matches!(
        function.annotations[7].arguments.as_slice(),
        [
            AnnotationArgument::Type(TypeNode {
                kind: TypeNodeKind::Named { name, .. },
                ..
            }),
            AnnotationArgument::Spread(SpreadElement { argument, .. }),
        ] if name.name == "E"
            && matches!(
                &argument.kind,
                ExpressionKind::Identifier(identifier) if identifier.name == "MoreErrors"
            )
    ));
}

#[test]
fn validates_dynamic_import_paths_at_compile_time() {
    let source_file = parse_ok(
        r#"
const literal = import("./models")
const singleQuoted = import('./models')
const template = import(`./models`)
const parenthesized = import(("./models"))
"#,
    );

    assert!(matches!(
        &variable_import(&source_file, 0).argument.kind,
        ExpressionKind::StringLiteral(source) if source.value == "./models"
    ));
    assert!(matches!(
        &variable_import(&source_file, 1).argument.kind,
        ExpressionKind::StringLiteral(source) if source.value == "./models"
    ));
    let ExpressionKind::Template(template) = &variable_import(&source_file, 2).argument.kind else {
        panic!("expected a template module path");
    };
    assert_eq!(template.quasis.len(), 1);
    assert!(template.expressions.is_empty());
    assert!(matches!(
        &variable_import(&source_file, 3).argument.kind,
        ExpressionKind::Parenthesized(inner)
            if matches!(
                &inner.kind,
                ExpressionKind::StringLiteral(source) if source.value == "./models"
            )
    ));

    for source in [
        "const value = import(path)",
        r#"const value = import("./" + name)"#,
        "const value = import(`./${name}`)",
        "const value = import(getPath())",
        r#"const value = import(condition ? "./a" : "./b")"#,
    ] {
        assert_parse_error_contains(
            source,
            "dynamic import requires a compile-time determinable module path",
        );
    }
}

#[test]
fn validates_quote_bodies_against_inferred_categories() {
    let source_file = parse_ok(
        r#"
const typeNode: TypeNode = quote {
  Array<String>
}
const declaration: ClassDeclaration = quote {
  class Generated {}
}
const expression: CallExpression = quote {
  run(1)
}
const statement: Statement = quote {
  return 1
}
const identifier: Identifier = quote {
  name
}
"#,
    );

    assert_eq!(source_file.statements.len(), 5);
    for (index, statement) in source_file.statements.iter().enumerate() {
        let StatementKind::Variable(variable) = &statement.kind else {
            panic!("expected a quote binding at index {index}");
        };
        assert!(matches!(
            variable.declarations[0]
                .initializer
                .as_ref()
                .map(|initializer| &initializer.kind),
            Some(ExpressionKind::Quote(_))
        ));
    }

    let StatementKind::Variable(type_binding) = &source_file.statements[0].kind else {
        panic!("expected a type quote binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(type_quote),
        ..
    }) = type_binding.declarations[0].initializer.as_ref()
    else {
        panic!("expected a type quote");
    };
    assert_eq!(type_quote.body.items.len(), 1);
    assert!(matches!(
        &type_quote.body.items[0],
        QuoteItem::Syntax(syntax) if syntax.text.contains("Array<String>")
    ));

    for (source, expected) in [
        (
            "const typeNode: TypeNode = quote { @Marker class Generated {} }",
            "invalid quoted syntax",
        ),
        (
            "const declaration: ClassDeclaration = quote { Array<String> }",
            "invalid quoted syntax",
        ),
        (
            "const identifier: Identifier = quote { 1 }",
            "invalid quoted syntax",
        ),
        (
            "const typeNode: TypeNode = quote { Array<String> class Generated {} }",
            "unexpected trailing token",
        ),
        (
            "const typeNode: TypeNode = quote {}",
            "invalid quoted syntax",
        ),
    ] {
        assert_parse_error_contains(source, expected);
    }
}

#[test]
fn parses_string_numeric_and_computed_class_and_interface_member_names() {
    let source_file = parse_ok(
        r#"
const fieldKey = "field"
const methodKey = "method"

class NamedMembers {
  "content-type": String = "json"
  7: Number = 7;
  [fieldKey]: String = "field"
  "method"(): void {}
  8(): void {}
  [methodKey](): void {}
}

interface NamedContract {
  "content-type": String
  7: Number;
  [fieldKey]: String
  "method"(): void
  8(): void
  [methodKey](): void
}
"#,
    );

    let StatementKind::Class(class) = &source_file.statements[2].kind else {
        panic!("expected a class declaration");
    };
    assert_eq!(class.members.len(), 6);
    assert!(matches!(
        &class.members[0].kind,
        ClassMemberKind::Field(ClassFieldDeclaration {
            name: MemberName::String(name),
            ..
        }) if name.value == "content-type"
    ));
    assert!(matches!(
        &class.members[1].kind,
        ClassMemberKind::Field(ClassFieldDeclaration {
            name: MemberName::Number { text, .. },
            ..
        }) if text == "7"
    ));
    assert!(matches!(
        &class.members[2].kind,
        ClassMemberKind::Field(ClassFieldDeclaration {
            name: MemberName::Computed(expression),
            ..
        }) if matches!(
            &expression.kind,
            ExpressionKind::Identifier(identifier) if identifier.name == "fieldKey"
        )
    ));
    assert!(matches!(
        &class.members[3].kind,
        ClassMemberKind::Method(ClassMethodDeclaration {
            name: MemberName::String(name),
            ..
        }) if name.value == "method"
    ));
    assert!(matches!(
        &class.members[4].kind,
        ClassMemberKind::Method(ClassMethodDeclaration {
            name: MemberName::Number { text, .. },
            ..
        }) if text == "8"
    ));
    assert!(matches!(
        &class.members[5].kind,
        ClassMemberKind::Method(ClassMethodDeclaration {
            name: MemberName::Computed(expression),
            ..
        }) if matches!(
            &expression.kind,
            ExpressionKind::Identifier(identifier) if identifier.name == "methodKey"
        )
    ));

    let StatementKind::Interface(interface) = &source_file.statements[3].kind else {
        panic!("expected an interface declaration");
    };
    assert_eq!(interface.members.len(), 6);
    assert!(matches!(
        &interface.members[0].kind,
        InterfaceMemberKind::Field(InterfaceFieldDeclaration {
            name: MemberName::String(name),
            ..
        }) if name.value == "content-type"
    ));
    assert!(matches!(
        &interface.members[1].kind,
        InterfaceMemberKind::Field(InterfaceFieldDeclaration {
            name: MemberName::Number { text, .. },
            ..
        }) if text == "7"
    ));
    assert!(matches!(
        &interface.members[2].kind,
        InterfaceMemberKind::Field(InterfaceFieldDeclaration {
            name: MemberName::Computed(expression),
            ..
        }) if matches!(
            &expression.kind,
            ExpressionKind::Identifier(identifier) if identifier.name == "fieldKey"
        )
    ));
    assert!(matches!(
        &interface.members[3].kind,
        InterfaceMemberKind::Method(InterfaceMethodDeclaration {
            name: MemberName::String(name),
            ..
        }) if name.value == "method"
    ));
    assert!(matches!(
        &interface.members[4].kind,
        InterfaceMemberKind::Method(InterfaceMethodDeclaration {
            name: MemberName::Number { text, .. },
            ..
        }) if text == "8"
    ));
    assert!(matches!(
        &interface.members[5].kind,
        InterfaceMemberKind::Method(InterfaceMethodDeclaration {
            name: MemberName::Computed(expression),
            ..
        }) if matches!(
            &expression.kind,
            ExpressionKind::Identifier(identifier) if identifier.name == "methodKey"
        )
    ));
}

#[test]
fn rejects_interface_accessor_implementations() {
    let source_file = parse_ok(
        r#"
interface Shape {
  get value(): Number
  set value(next: Number)
}
"#,
    );
    let StatementKind::Interface(interface) = &source_file.statements[0].kind else {
        panic!("expected an interface declaration");
    };
    assert!(matches!(
        interface.members[0].kind,
        InterfaceMemberKind::Getter(_)
    ));
    assert!(matches!(
        interface.members[1].kind,
        InterfaceMemberKind::Setter(_)
    ));

    for source in [
        "interface Broken { get value(): Number {} }",
        "interface Broken { set value(next: Number) {} }",
    ] {
        assert_parse_error_contains(
            source,
            "interface accessors cannot have a default implementation",
        );
    }
}

#[test]
fn rejects_static_abstract_and_readonly_constructors() {
    for source in [
        "class Broken { static constructor() {} }",
        "class Broken { abstract constructor() {} }",
        "class Broken { readonly constructor() {} }",
    ] {
        assert_parse_error_contains(
            source,
            "constructors cannot be static, abstract, or readonly",
        );
    }

    parse_ok("class Fine { public constructor() {} }");
}

#[test]
fn rejects_mixed_enum_forms() {
    for source in [
        "enum Broken { A, B(value: Number) }",
        "enum Broken { A = 0, B(value: Number) }",
        "enum Broken { A(), B }",
        "enum Broken { A(), B = 0 }",
    ] {
        assert_parse_error_contains(source, "cannot be mixed");
    }

    let source_file = parse_ok(
        r#"
enum Transparent { A, B }
enum Tagged { None(), Some(value: Number) }
enum Constant { A, B = 0, C = "value" }
"#,
    );
    let StatementKind::Enum(transparent) = &source_file.statements[0].kind else {
        panic!("expected a transparent enum");
    };
    assert!(transparent
        .members
        .iter()
        .all(|member| member.fields.is_none() && member.initializer.is_none()));

    let StatementKind::Enum(tagged) = &source_file.statements[1].kind else {
        panic!("expected a tagged enum");
    };
    assert!(matches!(
        &tagged.members[0].fields,
        Some(fields) if fields.is_empty()
    ));
    assert!(matches!(
        &tagged.members[1].fields,
        Some(fields) if fields.len() == 1
    ));

    let StatementKind::Enum(constant) = &source_file.statements[2].kind else {
        panic!("expected a constant enum");
    };
    assert!(constant.members[0].initializer.is_none());
    assert!(constant.members[1].initializer.is_some());
    assert!(constant.members[2].initializer.is_some());
}

#[test]
fn parses_generic_class_constructors_and_construction() {
    let source_file = parse_ok(
        r#"
class Box<Value> {
  constructor<Key extends Base = Base>(
    public value: Value,
    key?: Key,
  ) {}

  constructor<Key extends Base>(public value: Value, other: Key) {}
}

const box = new Box<Number>(1)
"#,
    );

    let StatementKind::Class(class) = &source_file.statements[0].kind else {
        panic!("expected a class declaration");
    };
    assert_eq!(class.type_parameters.len(), 1);
    assert_eq!(class.type_parameters[0].name.name, "Value");
    assert_eq!(class.members.len(), 2);

    let ClassMemberKind::Constructor(first) = &class.members[0].kind else {
        panic!("expected the first generic constructor");
    };
    assert_eq!(first.type_parameters.len(), 1);
    assert_eq!(first.type_parameters[0].name.name, "Key");
    assert!(matches!(
        first.type_parameters[0].constraint.as_ref().map(|node| &node.kind),
        Some(TypeNodeKind::Named { name, .. }) if name.name == "Base"
    ));
    assert!(matches!(
        first.type_parameters[0].default.as_ref().map(|node| &node.kind),
        Some(TypeNodeKind::Named { name, .. }) if name.name == "Base"
    ));
    assert_eq!(first.parameters.len(), 2);
    assert_eq!(
        first.parameters[0].modifiers.as_slice(),
        [ParameterModifier::Public]
    );
    assert!(first.parameters[1].optional);

    let ClassMemberKind::Constructor(second) = &class.members[1].kind else {
        panic!("expected the second generic constructor");
    };
    assert_eq!(second.type_parameters.len(), 1);
    assert_eq!(second.type_parameters[0].name.name, "Key");

    let StatementKind::Variable(box_binding) = &source_file.statements[1].kind else {
        panic!("expected a construction binding");
    };
    assert!(matches!(
        box_binding.declarations[0]
            .initializer
            .as_ref()
            .map(|initializer| &initializer.kind),
        Some(ExpressionKind::New {
            type_arguments,
            ..
        }) if matches!(
            type_arguments.as_slice(),
            [TypeNode {
                kind: TypeNodeKind::Named { name, .. },
                ..
            }] if name.name == "Number"
        )
    ));
}

#[test]
fn rejects_parenthesized_new_for_number_and_function() {
    for (source, expected) in [
        (
            "const value = new (Number)(1)",
            "`new Number` is not allowed",
        ),
        (
            "const value = new ((Number))(1)",
            "`new Number` is not allowed",
        ),
        (
            r#"const value = new (Function)("return 1")"#,
            "`new Function` dynamic function construction is removed",
        ),
        (
            r#"const value = new ((Function))("return 1")"#,
            "`new Function` dynamic function construction is removed",
        ),
    ] {
        assert_parse_error_contains(source, expected);
    }

    parse_ok(r#"const value = Number("1")"#);
}

#[test]
fn parses_shift_logical_nullish_and_bitwise_assignments() {
    let source_file = parse_ok(
        r#"
let target = 1
target <<= 2
target >>= 3
target >>>= 4
target &&= 5
target ||= 6
target ??= 7
target &= 8
target |= 9
target ^= 10
"#,
    );

    let expected = [
        AssignmentOperator::ShiftLeftAssign,
        AssignmentOperator::ShiftRightAssign,
        AssignmentOperator::UnsignedShiftRightAssign,
        AssignmentOperator::LogicalAndAssign,
        AssignmentOperator::LogicalOrAssign,
        AssignmentOperator::NullishAssign,
        AssignmentOperator::BitwiseAndAssign,
        AssignmentOperator::BitwiseOrAssign,
        AssignmentOperator::BitwiseXorAssign,
    ];

    for (index, expected_operator) in expected.into_iter().enumerate() {
        let StatementKind::Expression(statement) = &source_file.statements[index + 1].kind else {
            panic!("expected an assignment statement at index {}", index + 1);
        };
        let ExpressionKind::Assignment { operator, .. } = &statement.expression.kind else {
            panic!("expected an assignment expression at index {}", index + 1);
        };
        assert_eq!(*operator, expected_operator);
    }
}
