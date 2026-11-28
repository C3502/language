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
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn variable_type(source_file: &SourceFile, index: usize) -> &TypeNode {
    let StatementKind::Variable(variable) = &source_file.statements[index].kind else {
        panic!("expected a variable statement at index {index}");
    };
    variable.declarations[0]
        .type_node
        .as_ref()
        .expect("expected a type annotation")
}

#[test]
fn parses_confirmed_type_grammar() {
    let source_file = parse_ok(
        r#"
const base: Number = value
const text: String = value
const flag: Boolean = value
const optional: unknown = value
const impossible: never = value
const noValue: void = value
const nullValue: null = null
const undefinedValue: undefined = undefined
const bigintValue: BigInt = 1n
const literalText: "ok" = "ok"
const literalNumber: -42 = -42
const literalBigInt: -42n = -42n
const literalBoolean: true = true
const tuple: readonly [first: Number, second?: String, ...rest: Boolean[]] = value
const array: readonly Number[] = value
const generic: Namespace.Box<Number> = value
const conditional: T extends Promise<infer V> ? V : never = value
const callable: <T>(value: T, optional?: Number, ...rest: String[]) => Promise<T> = value
const constructable: new <T>(value: T) => Box<T> = value
const query: typeof Namespace.Model = value
const imported: typeof import("./models") = value
const object: {
  readonly name?: String
  "quoted-key": Number
  0: Boolean
  run<T>(value: T, optional?: Number, ...rest: String[]): T
  (value: Number): String
  new <T>(value: T): Box<T>
  get current(): Number
  set current(value: Number)
} = value
const mapped: { readonly [K in Keys]?: Value } = value
const mappedModifiers: { -readonly [K in Keys]-?: Value } = value
const mappedAdded: { +readonly [K in Keys]+?: Value } = value
const template: `item-${Number}-${"ok"}-${Namespace.Type}` = value
"#,
    );

    assert!(matches!(
        variable_type(&source_file, 10).kind,
        TypeNodeKind::Literal(TypeLiteral::Number(ref value)) if value == "-42"
    ));
    assert!(matches!(
        variable_type(&source_file, 11).kind,
        TypeNodeKind::Literal(TypeLiteral::BigInt(ref value)) if value == "-42n"
    ));
    assert!(matches!(
        variable_type(&source_file, 13).kind,
        TypeNodeKind::Readonly(ref inner) if matches!(inner.kind, TypeNodeKind::Tuple(_))
    ));
    assert!(matches!(
        variable_type(&source_file, 16).kind,
        TypeNodeKind::Conditional { .. }
    ));
    assert!(matches!(
        variable_type(&source_file, 17).kind,
        TypeNodeKind::Function(TypeFunction {
            is_construct: false,
            ..
        })
    ));
    assert!(matches!(
        variable_type(&source_file, 18).kind,
        TypeNodeKind::Function(TypeFunction {
            is_construct: true,
            ..
        })
    ));

    let TypeNodeKind::Object(object) = &variable_type(&source_file, 21).kind else {
        panic!("expected an object type");
    };
    assert_eq!(object.members.len(), 8);
    assert!(matches!(
        object.members[0].kind,
        TypeMemberKind::Property(TypePropertySignature {
            readonly: true,
            optional: true,
            ..
        })
    ));
    assert!(matches!(
        object.members[1].kind,
        TypeMemberKind::Property(TypePropertySignature {
            name: TypeMemberName::String(_),
            ..
        })
    ));
    assert!(matches!(
        object.members[2].kind,
        TypeMemberKind::Property(TypePropertySignature {
            name: TypeMemberName::Number { .. },
            ..
        })
    ));
    assert!(matches!(object.members[3].kind, TypeMemberKind::Method(_)));
    assert!(matches!(
        object.members[4].kind,
        TypeMemberKind::CallSignature(_)
    ));
    assert!(matches!(
        object.members[5].kind,
        TypeMemberKind::ConstructSignature(_)
    ));
    assert!(matches!(object.members[6].kind, TypeMemberKind::Getter(_)));
    assert!(matches!(object.members[7].kind, TypeMemberKind::Setter(_)));

    assert!(matches!(
        variable_type(&source_file, 22).kind,
        TypeNodeKind::Mapped(TypeMapped {
            readonly: TypeMappedModifier::Add,
            optional: TypeMappedModifier::Add,
            ..
        })
    ));
    assert!(matches!(
        variable_type(&source_file, 23).kind,
        TypeNodeKind::Mapped(TypeMapped {
            readonly: TypeMappedModifier::Remove,
            optional: TypeMappedModifier::Remove,
            ..
        })
    ));
    assert!(matches!(
        variable_type(&source_file, 25).kind,
        TypeNodeKind::TemplateLiteral(TemplateLiteralType { ref types, .. }) if types.len() == 3
    ));
}

#[test]
fn parses_annotation_type_syntax_arguments() {
    let source_file = parse_ok(
        r#"
@Throws(ParseError)
@Throws(A, B)
@Throws(Box<String>)
@Throws(Errors.Parse<Number>)
@Throws(Error[])
@Throws(() => Error)
@Throws([Error, TypeError])
@Throws(-1)
@Throws(`Error${Suffix}`)
@Throws(A, ...MoreErrors)
function guarded(value: Box<String>): void {}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function");
    };
    assert!(matches!(
        function.annotations[0].arguments[0],
        AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Named { .. },
            ..
        })
    ));
    assert_eq!(function.annotations[1].arguments.len(), 2);
    assert!(function.annotations[1]
        .arguments
        .iter()
        .all(|argument| matches!(argument, AnnotationArgument::Type(_))));
    assert!(matches!(
        function.annotations[2].arguments[0],
        AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Named { .. },
            ..
        })
    ));
    assert!(matches!(
        function.annotations[3].arguments[0],
        AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Qualified { .. },
            ..
        })
    ));
    assert!(matches!(
        function.annotations[4].arguments[0],
        AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Array(_),
            ..
        })
    ));
    assert!(matches!(
        function.annotations[5].arguments[0],
        AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Function(_),
            ..
        })
    ));
    assert!(matches!(
        function.annotations[6].arguments[0],
        AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Tuple(_),
            ..
        })
    ));
    assert!(matches!(
        function.annotations[7].arguments[0],
        AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::Literal(TypeLiteral::Number(_)),
            ..
        })
    ));
    assert!(matches!(
        function.annotations[8].arguments[0],
        AnnotationArgument::Type(TypeNode {
            kind: TypeNodeKind::TemplateLiteral(_),
            ..
        })
    ));
    assert!(matches!(
        function.annotations[9].arguments[1],
        AnnotationArgument::Spread(_)
    ));
}

#[test]
fn parses_assignment_update_and_equality_operators() {
    let source_file = parse_ok(
        r#"
let value = 1
value = 2
value += 3
value -= 4
value *= 5
value /= 6
value %= 7
value **= 8
value &&= 9
value ||= 10
value ??= 11
value &= 12
value |= 13
value ^= 14
value++
++value
value--
--value

const equal = left == right
const strictEqual = left === right
const notEqual = left != right
const strictNotEqual = left !== right
const bitwise = left | right
"#,
    );

    let expected = [
        AssignmentOperator::Assign,
        AssignmentOperator::AddAssign,
        AssignmentOperator::SubtractAssign,
        AssignmentOperator::MultiplyAssign,
        AssignmentOperator::DivideAssign,
        AssignmentOperator::RemainderAssign,
        AssignmentOperator::ExponentAssign,
        AssignmentOperator::LogicalAndAssign,
        AssignmentOperator::LogicalOrAssign,
        AssignmentOperator::NullishAssign,
        AssignmentOperator::BitwiseAndAssign,
        AssignmentOperator::BitwiseOrAssign,
        AssignmentOperator::BitwiseXorAssign,
    ];

    for (index, operator) in expected.into_iter().enumerate() {
        let StatementKind::Expression(statement) = &source_file.statements[index + 1].kind else {
            panic!("expected an assignment expression statement");
        };
        assert!(matches!(
            statement.expression.kind,
            ExpressionKind::Assignment {
                operator: found,
                ..
            } if found == operator
        ));
    }

    let expected_binary = [
        BinaryOperator::Equal,
        BinaryOperator::StrictEqual,
        BinaryOperator::NotEqual,
        BinaryOperator::StrictNotEqual,
        BinaryOperator::BitwiseOr,
    ];
    for (index, operator) in expected_binary.into_iter().enumerate() {
        let StatementKind::Variable(variable) = &source_file.statements[index + 18].kind else {
            panic!("expected a binary operator binding");
        };
        let Some(Expression {
            kind: ExpressionKind::Binary {
                operator: found, ..
            },
            ..
        }) = variable.declarations[0].initializer.as_ref()
        else {
            panic!("expected a binary expression");
        };
        assert_eq!(*found, operator);
    }
}

#[test]
fn parses_shift_and_bitwise_assignment_operators() {
    let source_file = parse_ok(
        r#"
const left = a << b
const right = a >> b
const unsigned = a >>> b
const precedence = a + b << c * d
let target = 1
target <<= 2
target >>= 3
target >>>= 4
target &= 5
target |= 6
target ^= 7
"#,
    );

    let expected_binary = [
        BinaryOperator::ShiftLeft,
        BinaryOperator::ShiftRight,
        BinaryOperator::UnsignedShiftRight,
        BinaryOperator::ShiftLeft,
    ];
    for (index, operator) in expected_binary.into_iter().enumerate() {
        let StatementKind::Variable(variable) = &source_file.statements[index].kind else {
            panic!("expected a shift binding");
        };
        let Some(Expression {
            kind: ExpressionKind::Binary {
                operator: found, ..
            },
            ..
        }) = variable.declarations[0].initializer.as_ref()
        else {
            panic!("expected a shift expression");
        };
        assert_eq!(*found, operator);
    }

    let expected_assignment = [
        AssignmentOperator::ShiftLeftAssign,
        AssignmentOperator::ShiftRightAssign,
        AssignmentOperator::UnsignedShiftRightAssign,
        AssignmentOperator::BitwiseAndAssign,
        AssignmentOperator::BitwiseOrAssign,
        AssignmentOperator::BitwiseXorAssign,
    ];
    for (index, operator) in expected_assignment.into_iter().enumerate() {
        let StatementKind::Expression(statement) = &source_file.statements[index + 5].kind else {
            panic!("expected a shift assignment");
        };
        assert!(matches!(
            statement.expression.kind,
            ExpressionKind::Assignment {
                operator: found,
                ..
            } if found == operator
        ));
    }
}

#[test]
fn parses_instanceof_with_a_type_target() {
    let source_file = parse_ok(
        r#"
const boxed = value instanceof Box<Number>
const named = value instanceof Namespace.Circle
const pattern = match (value) {
  _ if (value instanceof Box<Number>) => true,
  _ => false,
}
"#,
    );

    let StatementKind::Variable(boxed) = &source_file.statements[0].kind else {
        panic!("expected an instanceof binding");
    };
    assert!(matches!(
        boxed.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::InstanceOf {
            type_node: TypeNode {
                kind: TypeNodeKind::Named { .. },
                ..
            },
            ..
        })
    ));

    let StatementKind::Variable(named) = &source_file.statements[1].kind else {
        panic!("expected an instanceof binding");
    };
    assert!(matches!(
        named.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::InstanceOf {
            type_node: TypeNode {
                kind: TypeNodeKind::Qualified { .. },
                ..
            },
            ..
        })
    ));
}

#[test]
fn rejects_confirmed_removed_and_invalid_forms() {
    for source in [
        "const value: number = 1",
        "const value: string = \"value\"",
        "const value: boolean = true",
        "const value = new Number(1)",
        "const value = new String(\"value\")",
        "const value = new Boolean(true)",
        "type Alias = Number",
        "interface Alias = Number",
        "const value: any = input",
        "const value: keyof Type = input",
        "const value: A | B = input",
        "const value: A & B = input",
        "const value = { name: \"value\" }",
        "const { name } = value",
        "switch (value) {}",
        "with (value) {}",
        "delete value",
        "void value",
        "typeof value",
        "value as? Number",
        "value is Number",
        "declare module \"missing\" {}",
        "const value = value instanceof getType()",
    ] {
        assert!(
            parse(source).is_err(),
            "expected the source to be rejected: {source}"
        );
    }

    let messages = parse_error_messages("const value: number = 1");
    assert!(messages
        .iter()
        .any(|message| message.contains("lowercase type `number`")));
}

#[test]
fn parses_confirmed_class_interface_and_enum_declarations() {
    let source_file = parse_ok(
        r#"
@Marker
export abstract class Base<T> extends Parent<T> implements A<T>, B {
  @Marker
  public static readonly count?: Number = 0
  protected value: T

  @Marker
  constructor(@Marker public id: Number, private name: String) {}

  constructor(@Marker protected value: T) {
    this.value = value
  }

  @Marker
  abstract run(value: T): String

  @Marker
  async *values(): Generator<T> {
    yield this.value
  }

  @Marker
  get current(): T {
    return this.value
  }

  @Marker
  set current(@Marker value: T) {
    this.value = value
  }

  static create(@Marker value: T): Base<T> {
    return new Base<T>(value)
  }
}

const Anonymous = class {
  value: Number = 1
}
const Named = class Box<T> extends Base<T> implements A<T> {}
const Abstract = abstract class {
  abstract run(): void
}

interface ObjectContract {
  @Marker
  readonly value?: Number
  @Marker
  run(@Marker value: Number): String
  optional?(): void
  get current(): Number
  set current(value: Number)
  @Marker
  withDefault(value: Number): Number {
    return value
  }
}

interface Callable {
  @Throws(InputError)
  <T>(value: T): T
  @Throws(ParseError)
  (value: String): Number
}

interface Constructor<T> {
  new <P>(...args: P): T
  create(): T
}

interface Identity<T> {
  return T
  return never
}

@Transparent
interface Intersection<A, B> extends A, B {}

enum Transparent<T> { A, B }
enum Tagged<T> { Some(value: T), None() }
enum Constant { A, B = 0, C = "value" }
"#,
    );

    let StatementKind::Export(export) = &source_file.statements[0].kind else {
        panic!("expected an exported class");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    let StatementKind::Class(class) = &declaration.kind else {
        panic!("expected a class declaration");
    };
    assert!(class.is_abstract);
    assert_eq!(class.members.len(), 9);
    assert!(matches!(
        class.members[0].kind,
        ClassMemberKind::Field(ClassFieldDeclaration {
            modifiers: MemberModifiers {
                access: Some(AccessModifier::Public),
                is_static: true,
                is_readonly: true,
                ..
            },
            optional: true,
            ..
        })
    ));
    assert!(matches!(
        class.members[1].kind,
        ClassMemberKind::Field(ClassFieldDeclaration {
            modifiers: MemberModifiers {
                access: Some(AccessModifier::Protected),
                ..
            },
            ..
        })
    ));
    assert!(matches!(
        class.members[2].kind,
        ClassMemberKind::Constructor(_)
    ));
    assert!(matches!(
        class.members[3].kind,
        ClassMemberKind::Constructor(_)
    ));
    assert!(matches!(
        class.members[5].kind,
        ClassMemberKind::Method(ClassMethodDeclaration {
            is_async: true,
            is_generator: true,
            ..
        })
    ));
    assert!(matches!(class.members[6].kind, ClassMemberKind::Getter(_)));
    assert!(matches!(class.members[7].kind, ClassMemberKind::Setter(_)));

    assert!(matches!(
        source_file.statements[1].kind,
        StatementKind::Variable(_)
    ));
    assert!(matches!(
        source_file.statements[2].kind,
        StatementKind::Variable(_)
    ));
    assert!(matches!(
        source_file.statements[3].kind,
        StatementKind::Variable(_)
    ));
    assert!(matches!(
        source_file.statements[4].kind,
        StatementKind::Interface(_)
    ));
    assert!(matches!(
        source_file.statements[5].kind,
        StatementKind::Interface(_)
    ));
    assert!(matches!(
        source_file.statements[6].kind,
        StatementKind::Interface(_)
    ));
    assert!(matches!(
        source_file.statements[7].kind,
        StatementKind::Interface(_)
    ));
    assert!(matches!(
        source_file.statements[8].kind,
        StatementKind::Interface(_)
    ));
    assert!(matches!(
        source_file.statements[9].kind,
        StatementKind::Enum(_)
    ));
    assert!(matches!(
        source_file.statements[10].kind,
        StatementKind::Enum(_)
    ));
    assert!(matches!(
        source_file.statements[11].kind,
        StatementKind::Enum(_)
    ));
}

#[test]
fn parses_annotation_declarations_and_all_confirmed_targets() {
    let source_file = parse_ok(
        r#"
@Target(AnnotationTarget.ClassDeclaration)
@Target(AnnotationTarget.ClassMethodDeclaration)
@Retention(RetentionPolicy.Runtime)
@Repeatable
@Inherited
annotation Route {
  constructor(public readonly path: String = "/", ...rest: String[]) {}
}

enum MarkerTarget {
  ClassDeclaration,
  ClassMethodDeclaration,
}

@Route("/users", [1, 2], Result.Ok, @Header("content-type"))
@Marker
class User {
  @Marker
  value: Number
  @Marker
  method(@Marker value: Number): void {}
  @Marker
  get current(): Number { return this.value }
  @Marker
  set current(@Marker value: Number) {}
  @Marker
  constructor(@Marker public id: Number) {}
}

@Marker
interface Contract {
  @Marker
  value: Number
  @Marker
  method(@Marker value: Number): void
  @Marker
  callback(@Marker value: Number): void
  @Marker
  get current(): Number
  @Marker
  set current(@Marker value: Number)
}

@Marker
enum Marked { A, B }

@Marker
function process(@Marker value: Number): void {}

function useMacroContextCall(): Context {
  return useMacroContext()
}
"#,
    );

    let StatementKind::Annotation(annotation) = &source_file.statements[0].kind else {
        panic!("expected an annotation declaration");
    };
    let constructor = annotation
        .constructor
        .as_ref()
        .expect("expected an annotation constructor");
    assert_eq!(constructor.parameters.len(), 2);
    assert!(!constructor.parameters[0].optional);
    assert_eq!(constructor.parameters[0].modifiers.len(), 2);
    assert!(constructor.parameters[1].is_rest);

    assert_eq!(annotation.annotations.len(), 5);

    let StatementKind::Class(class) = &source_file.statements[2].kind else {
        panic!("expected an annotated class");
    };
    assert_eq!(class.annotations.len(), 2);
    assert_eq!(class.members.len(), 5);
    assert!(class
        .members
        .iter()
        .all(|member| !member.annotations.is_empty()));

    let StatementKind::Interface(interface) = &source_file.statements[3].kind else {
        panic!("expected an annotated interface");
    };
    assert_eq!(interface.members.len(), 5);
    assert!(interface
        .members
        .iter()
        .all(|member| !member.annotations.is_empty()));

    let StatementKind::Enum(enum_declaration) = &source_file.statements[4].kind else {
        panic!("expected an annotated enum");
    };
    assert_eq!(enum_declaration.annotations.len(), 1);

    let StatementKind::Function(function) = &source_file.statements[5].kind else {
        panic!("expected an annotated function");
    };
    assert_eq!(function.annotations.len(), 1);
    assert_eq!(function.parameters[0].annotations.len(), 1);

    let StatementKind::Function(context) = &source_file.statements[6].kind else {
        panic!("expected a macro context helper");
    };
    let StatementKind::Return(return_statement) = &context.body.statements[0].kind else {
        panic!("expected a return statement");
    };
    assert!(matches!(
        return_statement
            .argument
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Call { callee, .. })
            if matches!(callee.kind, ExpressionKind::Identifier(ref name) if name.name == "useMacroContext")
    ));
}

#[test]
fn rejects_annotations_that_are_not_confirmed_as_targets() {
    for source in [
        "enum E { @Marker A }",
        "const value = 1\n@Marker value",
        "generic<@Marker T>()",
        "class C {\n  @Transparent\n  method(): void {}\n}",
        "interface I {\n  @Transparent\n  method(): void\n}",
        "function f(@Transparent value: Number): void {}",
        "const f = (@Marker value: Number) => value",
        "function f(public value: Number): void {}",
        "interface I { new (public value: Number): I }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected the annotation target or parameter property to be rejected: {source}"
        );
    }
}

#[test]
fn rejects_inline_function_types_anywhere_inside_an_interface() {
    for source in [
        "interface I { value: () => void }",
        "interface I { value: Array<() => void> }",
        "interface I<T extends (() => void)> {}",
        "interface I { run(callback: () => void): void }",
        "interface I { run(callback: Named): () => void }",
        "interface I { run(): Array<() => void> }",
        "interface I { run(): void { const callback: () => void = value } }",
        "interface I { run(): void { function nested(): () => void {} } }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected the inline function type to be rejected: {source}"
        );
    }

    parse_ok(
        r#"
interface Callback {
  (): void
}
interface I {
  run(callback: Callback): Named
}
"#,
    );
}

#[test]
fn parses_confirmed_function_statement_and_control_flow_grammar() {
    let source_file = parse_ok(
        r#"
function convert(value: String): Number {
  return Number(value)
}
function convert(value: Number): String {
  return String(value)
}

function destructure(
  [first, second]: [Number, Number],
  value: Number = 1,
  optional?: Number,
  ...rest: Number[]
): Number {
  return first + second + value + rest.length
}

async function load(): Promise<Number> {
  const result = await fetchValue()
  return result
}

function* values(): Generator<Number> {
  yield 1
  yield* [2, 3]
  yield match (input) {
    1 => 2,
    _ => 3,
  }
}

async function* asyncValues(): Generator<Number> {
  const result = await load()
  yield result
}

const single = value => value
const typed = (value: Number, optional?: Number, ...rest: String[]): Number => {
  return value + rest.length
}
const destructured = ([first, second], value: Number = 1) => first
const asyncIdentity = async <T>(value: T): Promise<T> => value
const generator = function* () {
  yield* values()
}

async function controlFlow(): Promise<void> {
  if (ready) {
    run()
  } else if (fallback) {
    recover()
  } else {
    stop()
  }

  while (ready) {
    continue
  }
  do {
    run()
  } while (ready)

  for (let index = 0; index < 10; index++) {
    if (index === 5) break
  }
  for (;;) {}
  for (const [first, second] of values()) {
    use(first, second)
  }
  for (key in object) {
    use(key)
  }
  for await (const value of values()) {
    use(value)
  }

  try {
    execute()
  } catch (error: IOError) {
    handle(error)
  } catch ((error: ParseError) || (error: TypeError)) if (recoverable) {
    handle(error)
  } catch {
    cleanup()
  } finally {
    finalize()
  }

  using resource = open()
  await using asyncResource = openAsync()
  throw Error("failure")
  return
}

;
"#,
    );

    let StatementKind::Function(first) = &source_file.statements[0].kind else {
        panic!("expected a function declaration");
    };
    assert_eq!(first.name.name, "convert");
    let StatementKind::Function(destructure) = &source_file.statements[2].kind else {
        panic!("expected a destructuring function");
    };
    assert_eq!(destructure.parameters.len(), 4);
    assert!(destructure.parameters[3].is_rest);
    assert!(matches!(
        destructure.parameters[0].pattern,
        BindingPattern::Array(_)
    ));

    let StatementKind::Function(generator) = &source_file.statements[4].kind else {
        panic!("expected a generator declaration");
    };
    assert!(generator.is_generator);
    let StatementKind::Function(async_values) = &source_file.statements[5].kind else {
        panic!("expected an async generator declaration");
    };
    assert!(async_values.is_async);
    assert!(async_values.is_generator);

    let StatementKind::Variable(async_identity) = &source_file.statements[9].kind else {
        panic!("expected an async arrow binding");
    };
    assert!(matches!(
        async_identity.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Arrow(arrow)) if arrow.is_async && !arrow.type_parameters.is_empty()
    ));

    let StatementKind::Function(control) = &source_file
        .statements
        .iter()
        .find(|statement| {
            matches!(
                &statement.kind,
                StatementKind::Function(function) if function.name.name == "controlFlow"
            )
        })
        .expect("expected the control-flow function")
        .kind
    else {
        panic!("expected a control-flow function");
    };
    assert!(control.body.statements.iter().any(|statement| matches!(
        statement.kind,
        StatementKind::ForOf(ForOfStatement { is_await: true, .. })
    )));
    assert!(control.body.statements.iter().any(|statement| matches!(
        statement.kind,
        StatementKind::Try(TryStatement {
            ref catch_clauses,
            finally_body: Some(_),
            ..
        }) if catch_clauses.len() == 3
    )));
    assert!(matches!(
        source_file
            .statements
            .last()
            .map(|statement| &statement.kind),
        Some(StatementKind::Empty)
    ));
}

#[test]
fn parses_confirmed_module_and_namespace_grammar() {
    for source in [
        "import Default from \"./default\"",
        "import { A, type B } from \"./named\"",
        "import { A as LocalA, type B as LocalB } from \"./named\"",
        "import * as Namespace from \"./namespace\"",
        "import Default, { Named } from \"./mixed\"",
        "import Default, * as Namespace from \"./mixed\"",
        "import type { TypeOnly } from \"./types\"",
        "import type DefaultType from \"./types\"",
        "import type * as Types from \"./types\"",
        "import \"./side-effect\"",
        "@Platform(PlatformTarget.Windows)\nimport { open } from \"./native/windows\"",
        "export { A, type B }",
        "export { A as Aliased, type B as C } from \"./source\"",
        "export * from \"./source\"",
        "export * as Namespace from \"./source\"",
        "export type * from \"./types\"",
        "export type * as Types from \"./types\"",
        "export type { A } from \"./types\"",
        "export const value = 1",
        "export let value: Number",
        "export function run(): void {}",
        "export async function* stream(): Generator<Number> {}",
        "export class Service {}",
        "export abstract class Base {}",
        "export interface Contract {}",
        "export enum Choice { A, B }",
        "export namespace Geometry { export class Circle {} }",
        "export annotation Marker {}",
        "export macro Wrap(declaration: ClassDeclaration): ClassDeclaration { return declaration }",
        "export default function load(): void {}",
        "export default async function* () {}",
        "export default class Loader {}",
        "export default class {}",
        "export default abstract class {}",
        "export default 1 + 2",
    ] {
        parse_ok(source);
    }

    let source_file = parse_ok(
        r#"
import { type TypeOnly, Value } from "./inline-types"
export { Value, type TypeOnly }

export namespace Network {
  export namespace Http {
    export interface Request {}
  }
}
namespace Network.Http {
  export class Client {}
}
namespace Network.Http.Client {
  export const timeout = 5000
}

namespace Merged {
  export const first = 1
}
namespace Merged {
  export const second = 2
}

declare global {
  interface Number {
    isEven(): Boolean {
      return this % 2 == 0
    }
  }
}

const loaded = import("./dynamic")
import("./dynamic")
const typeOnly: typeof import("./types") = value
"#,
    );

    let StatementKind::Import(import) = &source_file.statements[0].kind else {
        panic!("expected an inline type-only import");
    };
    assert!(import.named_imports[0].is_type_only);
    assert!(!import.named_imports[1].is_type_only);

    let StatementKind::Export(export) = &source_file.statements[1].kind else {
        panic!("expected an inline type-only export");
    };
    assert!(matches!(
        export.kind,
        ExportKind::Named {
            ref specifiers,
            ..
        } if specifiers[1].is_type_only
    ));

    assert!(matches!(
        source_file.statements[2].kind,
        StatementKind::Export(_)
    ));
    assert!(matches!(
        source_file.statements[3].kind,
        StatementKind::Namespace(_)
    ));
    assert!(matches!(
        source_file.statements[4].kind,
        StatementKind::Namespace(_)
    ));
    assert!(matches!(
        source_file.statements[5].kind,
        StatementKind::Namespace(_)
    ));
    assert!(matches!(
        source_file.statements[7].kind,
        StatementKind::DeclareGlobal(_)
    ));
    assert!(matches!(
        source_file.statements[9].kind,
        StatementKind::Expression(ExpressionStatement {
            expression: Expression {
                kind: ExpressionKind::Import(_),
                ..
            },
            ..
        })
    ));
}

#[test]
fn parses_confirmed_pattern_grammar() {
    let source_file = parse_ok(
        r#"
const result = match (input) {
  0 => "zero",
  -1 => "negative",
  1n => "bigint",
  "text" => "string",
  true => "boolean",
  null => "null",
  undefined => "undefined",
  NaN => "nan",
  Infinity => "infinity",
  -Infinity => "negative infinity",
  (value: Number) if (value > 0) => value,
  ((value: Number) || (value: String)) => value,
  [first, second, ...rest] => first,
  Result.Ok(value) => value,
  Result.None() => 0,
  binding => binding,
  _ => { yield fallback },
}

try {
  execute()
} catch (error: IOError) {
  handle(error)
} catch ((error: ParseError) || (error: TypeError)) if (recoverable) {
  handle(error)
} catch (fallback) {
  handle(fallback)
} catch {
  cleanup()
}
"#,
    );

    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a match binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Match(match_expression),
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected a match expression");
    };
    assert_eq!(match_expression.arms.len(), 17);
    assert!(matches!(
        match_expression.arms[8].pattern.kind,
        PatternKind::SpecialConstant(_)
    ));
    assert!(matches!(
        match_expression.arms[9].pattern.kind,
        PatternKind::SpecialConstant(_)
    ));
    assert!(matches!(
        match_expression.arms[10].pattern.kind,
        PatternKind::Type { .. }
    ));
    assert!(matches!(
        match_expression.arms[11].pattern.kind,
        PatternKind::Or(_)
    ));
    assert!(matches!(
        match_expression.arms[12].pattern.kind,
        PatternKind::Array(_)
    ));
    assert!(matches!(
        match_expression.arms[13].pattern.kind,
        PatternKind::Enum { .. }
    ));
    assert!(matches!(
        match_expression.arms[15].pattern.kind,
        PatternKind::Binding(_)
    ));
    assert!(matches!(
        match_expression.arms[16].pattern.kind,
        PatternKind::Wildcard
    ));

    let StatementKind::Try(try_statement) = &source_file.statements[1].kind else {
        panic!("expected a try statement");
    };
    assert_eq!(try_statement.catch_clauses.len(), 4);
    assert!(try_statement.catch_clauses[3].parameter.is_none());
}

#[test]
fn rejects_confirmed_invalid_pattern_forms() {
    for source in [
        "const result = match (input) { { value } => value, _ => 0 }",
        "const result = match (input) { value: Number => value, _ => 0 }",
        "const result = match (input) { value if condition => value, _ => 0 }",
        "const result = match (input) { 200 || 201 => 0, _ => 0 }",
        "const result = match (input) { [first, ...rest, last] => first, _ => 0 }",
        "try {} catch (200) {}",
        "try {} catch ([value]) {}",
        "try {} catch (Result.Ok(value)) {}",
        "try {} catch (_) {}",
        "try {} catch () {}",
        "try {} catch {} catch (fallback) {}",
    ] {
        assert!(
            parse(source).is_err(),
            "expected the invalid pattern form to be rejected: {source}"
        );
    }
}

#[test]
fn parses_confirmed_macro_quote_and_annotation_value_grammar() {
    let source_file = parse_ok(
        r#"
import {
  ClassDeclaration,
  TypeNode,
  createClassDeclaration,
  createIdentifier,
} from "@std/compiler"

enum EvaluationTarget { CompileTime = "compile-time", Runtime = "runtime" }
enum PlatformTarget { Windows = "windows", Linux = "linux" }
enum ArchitectureTarget { X64 = "x64", ARM64 = "arm64" }

@Evaluation(EvaluationTarget.CompileTime)
@Platform(PlatformTarget.Windows)
@Architecture(ArchitectureTarget.X64)
export macro Serializable<T extends Declaration>(
  declaration: T,
  options: MacroOptions = defaultOptions(),
  ...rest: TypeNode[]
): ClassDeclaration {
  const context = useMacroContext()
  const type: TypeNode = quote {
    Array<String>
  }
  const name = createIdentifier("User")
  const declarationNode: ClassDeclaration = quote {
    class ${name} {}
  }
  const generated: ClassDeclaration = quote {
    class Generated {
      ${...declarationNode.members}
    }
  }
  return createClassDeclaration(declaration, type, generated, context)
}

@Values(Number("1"), "text", 1n, null, undefined, true, [1, 2], Result.Ok, @Nested("value"))
function configured(): void {}
"#,
    );

    let StatementKind::Export(export) = &source_file.statements[4].kind else {
        panic!("expected an exported macro");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected a macro declaration");
    };
    let StatementKind::Macro(macro_declaration) = &declaration.kind else {
        panic!("expected a macro");
    };
    assert_eq!(macro_declaration.type_parameters.len(), 1);
    assert_eq!(macro_declaration.parameters.len(), 3);
    assert!(macro_declaration.parameters[2].is_rest);
    assert_eq!(macro_declaration.annotations.len(), 3);

    let Some(Statement {
        kind: StatementKind::Variable(type_node),
        ..
    }) = macro_declaration.body.statements.get(1)
    else {
        panic!("expected the category-annotated quote binding");
    };
    assert!(matches!(
        type_node.declarations[0].type_node.as_ref().map(|node| &node.kind),
        Some(TypeNodeKind::Named { name, .. }) if name.name == "TypeNode"
    ));
    assert!(matches!(
        type_node.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Quote(quote))
            if matches!(quote.body.items.first(), Some(QuoteItem::Syntax(_)))
    ));

    let Some(Statement {
        kind: StatementKind::Variable(declaration_node),
        ..
    }) = macro_declaration.body.statements.get(3)
    else {
        panic!("expected the declaration quote binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(declaration_quote),
        ..
    }) = declaration_node.declarations[0].initializer.as_ref()
    else {
        panic!("expected a class declaration quote");
    };
    assert!(declaration_quote.body.items.iter().any(
        |item| matches!(item, QuoteItem::Interpolation(interpolation) if !interpolation.is_spread)
    ));

    let Some(Statement {
        kind: StatementKind::Variable(generated),
        ..
    }) = macro_declaration.body.statements.get(4)
    else {
        panic!("expected the generated declaration quote");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(generated_quote),
        ..
    }) = generated.declarations[0].initializer.as_ref()
    else {
        panic!("expected a generated quote");
    };
    assert!(generated_quote.body.items.iter().any(
        |item| matches!(item, QuoteItem::Interpolation(interpolation) if interpolation.is_spread)
    ));

    let StatementKind::Function(configured) = &source_file.statements[5].kind else {
        panic!("expected an annotated function");
    };
    assert_eq!(configured.annotations[0].arguments.len(), 9);
    assert!(matches!(
        configured.annotations[0].arguments[7],
        AnnotationArgument::Expression(Expression {
            kind: ExpressionKind::Member { .. },
            ..
        })
    ));
    assert!(matches!(
        configured.annotations[0].arguments[8],
        AnnotationArgument::Expression(Expression {
            kind: ExpressionKind::Annotation(_),
            ..
        })
    ));

    assert!(parse("const type: TypeNode = quote<TypeNode> { Array<String> }").is_err());
}

#[test]
fn parses_automatic_semicolon_insertion_boundaries() {
    let source_file = parse_ok(
        r#"
const first = 1
const second = 2;

function returnBoundary(): Number {
  return
  1
}

function expressionBoundary(value: Number): Number {
  let current = value
  current
  ++current
  current.
    toString()
  return current
}

function* yieldBoundary(): Generator<Number> {
  yield
  1
}

const asyncValue = async
const singleAsyncArrow = async
value => value
"#,
    );

    let StatementKind::Function(return_boundary) = &source_file.statements[2].kind else {
        panic!("expected the return-boundary function");
    };
    let StatementKind::Return(return_statement) = &return_boundary.body.statements[0].kind else {
        panic!("expected a return statement");
    };
    assert!(return_statement.argument.is_none());
    assert!(matches!(
        return_boundary.body.statements[1].kind,
        StatementKind::Expression(_)
    ));

    let StatementKind::Function(expression_boundary) = &source_file.statements[3].kind else {
        panic!("expected the expression-boundary function");
    };
    assert_eq!(expression_boundary.body.statements.len(), 5);
    assert!(matches!(
        expression_boundary.body.statements[1].kind,
        StatementKind::Expression(_)
    ));
    assert!(matches!(
        expression_boundary.body.statements[2].kind,
        StatementKind::Expression(ExpressionStatement {
            expression: Expression {
                kind: ExpressionKind::Update { prefix: true, .. },
                ..
            },
            ..
        })
    ));

    let StatementKind::Function(yield_boundary) = &source_file.statements[4].kind else {
        panic!("expected the yield-boundary generator");
    };
    let StatementKind::Expression(yield_expression) = &yield_boundary.body.statements[0].kind
    else {
        panic!("expected a yield expression statement");
    };
    assert!(matches!(
        yield_expression.expression.kind,
        ExpressionKind::Yield(YieldExpression {
            delegate: false,
            argument: None,
            ..
        })
    ));

    let StatementKind::Variable(async_value) = &source_file.statements[5].kind else {
        panic!("expected a contextual async identifier");
    };
    assert!(matches!(
        async_value.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Identifier(identifier)) if identifier.name == "async"
    ));
    let StatementKind::Variable(single_async_arrow) = &source_file.statements[6].kind else {
        panic!("expected a contextual async identifier before a single-parameter arrow");
    };
    assert!(matches!(
        single_async_arrow.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Identifier(identifier)) if identifier.name == "async"
    ));
    let StatementKind::Expression(single_arrow) = &source_file.statements[7].kind else {
        panic!("expected a newline-separated single-parameter arrow expression");
    };
    assert!(matches!(
        single_arrow.expression.kind,
        ExpressionKind::Arrow(ref arrow) if !arrow.is_async
    ));

    assert!(parse("const invalid = async\n(value: Number) => value").is_err());
    assert!(parse("function broken(): void { throw\nError(\"boom\") }").is_err());
    assert!(parse("function* broken(): void { yield\n* values() }").is_err());
}

#[test]
fn parses_type_level_match_blocks_and_comparisons() {
    let source_file = parse_ok(
        r#"
interface Select<T, Keys> {
  return match (T) {
    Array<infer V> => {
      yield V
      return never
    },
    (Candidate) if (Candidate == T) => Candidate,
    Other if (Other instanceof T) => {
      yield T
      return Other
    },
    _ => {
      return never
    },
  }
}

interface Conditional<A, B> {
  return A extends B ? A : never
}
"#,
    );

    let StatementKind::Interface(select) = &source_file.statements[0].kind else {
        panic!("expected a type calculation interface");
    };
    let InterfaceMemberKind::Return(return_type) = &select.members[0].kind else {
        panic!("expected a type return");
    };
    let TypeNodeKind::Match(match_expression) = &return_type.type_node.kind else {
        panic!("expected a type match");
    };
    assert_eq!(match_expression.arms.len(), 4);
    assert!(matches!(
        match_expression.arms[0].body,
        TypeMatchArmBody::Block(TypeMatchBlock { ref statements, .. })
            if statements.len() == 2
    ));
    assert!(matches!(
        match_expression.arms[1]
            .guard
            .as_ref()
            .map(|guard| &guard.kind),
        Some(TypeNodeKind::Comparison {
            operator: TypeComparisonOperator::Equal,
            ..
        })
    ));
    assert!(matches!(
        match_expression.arms[2]
            .guard
            .as_ref()
            .map(|guard| &guard.kind),
        Some(TypeNodeKind::Comparison {
            operator: TypeComparisonOperator::InstanceOf,
            ..
        })
    ));

    let StatementKind::Interface(conditional) = &source_file.statements[1].kind else {
        panic!("expected a conditional type interface");
    };
    let InterfaceMemberKind::Return(return_type) = &conditional.members[0].kind else {
        panic!("expected a type return");
    };
    assert!(matches!(
        return_type.type_node.kind,
        TypeNodeKind::Conditional { .. }
    ));
}

#[test]
fn exposes_implicit_return_and_trailing_closure_semicolon_state() {
    let source_file = parse_ok(
        r#"
const implicit = () => {
  value
}
const discarded = () => {
  value;
}
execute {
  value
}
execute {
  value;
}
"#,
    );

    let StatementKind::Variable(implicit) = &source_file.statements[0].kind else {
        panic!("expected an implicit-return arrow");
    };
    let Some(Expression {
        kind: ExpressionKind::Arrow(implicit_arrow),
        ..
    }) = implicit.declarations[0].initializer.as_ref()
    else {
        panic!("expected an arrow expression");
    };
    let ArrowFunctionBody::Block(implicit_block) = &implicit_arrow.body else {
        panic!("expected a block body");
    };
    let StatementKind::Expression(implicit_tail) = &implicit_block.statements[0].kind else {
        panic!("expected a tail expression");
    };
    assert!(!implicit_tail.has_semicolon);

    let StatementKind::Variable(discarded) = &source_file.statements[1].kind else {
        panic!("expected a discarded-return arrow");
    };
    let Some(Expression {
        kind: ExpressionKind::Arrow(discarded_arrow),
        ..
    }) = discarded.declarations[0].initializer.as_ref()
    else {
        panic!("expected an arrow expression");
    };
    let ArrowFunctionBody::Block(discarded_block) = &discarded_arrow.body else {
        panic!("expected a block body");
    };
    let StatementKind::Expression(discarded_tail) = &discarded_block.statements[0].kind else {
        panic!("expected a tail expression");
    };
    assert!(discarded_tail.has_semicolon);

    let StatementKind::Expression(implicit_call) = &source_file.statements[2].kind else {
        panic!("expected a trailing-closure call");
    };
    let ExpressionKind::Call {
        trailing_closure: Some(implicit_closure),
        ..
    } = &implicit_call.expression.kind
    else {
        panic!("expected a trailing closure");
    };
    assert!(!implicit_closure.is_async);
    let ArrowFunctionBody::Block(implicit_closure_body) = &implicit_closure.body else {
        panic!("expected a block body");
    };
    let StatementKind::Expression(implicit_closure_tail) =
        &implicit_closure_body.statements[0].kind
    else {
        panic!("expected a closure tail expression");
    };
    assert!(!implicit_closure_tail.has_semicolon);

    let StatementKind::Expression(discarded_call) = &source_file.statements[3].kind else {
        panic!("expected a trailing-closure call");
    };
    let ExpressionKind::Call {
        trailing_closure: Some(discarded_closure),
        ..
    } = &discarded_call.expression.kind
    else {
        panic!("expected a trailing closure");
    };
    let ArrowFunctionBody::Block(discarded_closure_body) = &discarded_closure.body else {
        panic!("expected a block body");
    };
    let StatementKind::Expression(discarded_closure_tail) =
        &discarded_closure_body.statements[0].kind
    else {
        panic!("expected a closure tail expression");
    };
    assert!(discarded_closure_tail.has_semicolon);
}

#[test]
fn parses_confirmed_ast_interface_and_factory_declarations() {
    let source_file = parse_ok(
        r#"
export interface Declaration {}

export interface ClassDeclaration extends Declaration {
  name: TypeNode
}

export function createClassDeclaration(
  name: TypeNode,
  ...members: TypeNode[]
): ClassDeclaration {
  return internalCreateClassDeclaration(name, ...members)
}

const type: TypeNode = quote {
  Array<String>
}

const name = createIdentifier("User")
const declaration: ClassDeclaration = quote {
  class ${name} {}
}
"#,
    );

    assert_eq!(source_file.statements.len(), 6);
    assert!(matches!(
        source_file.statements[0].kind,
        StatementKind::Export(_)
    ));
    assert!(matches!(
        source_file.statements[1].kind,
        StatementKind::Export(_)
    ));
    assert!(matches!(
        source_file.statements[2].kind,
        StatementKind::Export(_)
    ));
    let StatementKind::Variable(type_node) = &source_file.statements[3].kind else {
        panic!("expected the type quote");
    };
    assert!(matches!(
        type_node.declarations[0].type_node.as_ref().map(|node| &node.kind),
        Some(TypeNodeKind::Named { name, .. }) if name.name == "TypeNode"
    ));
    let StatementKind::Variable(declaration) = &source_file.statements[5].kind else {
        panic!("expected the class declaration quote");
    };
    assert!(matches!(
        declaration.declarations[0].type_node.as_ref().map(|node| &node.kind),
        Some(TypeNodeKind::Named { name, .. }) if name.name == "ClassDeclaration"
    ));
}

#[test]
fn rejects_removed_object_literal_forms_prototype_syntax_and_using_destructuring() {
    for source in [
        "const value = {}",
        "const value = { name }",
        "const value = { name: \"value\" }",
        "const value = { [key]: 1 }",
        "const value = { ...source }",
        "const value = { method() {} }",
        "const value = { get name() {} }",
        "@Throws(ParseError | IOError) function f(): void {}",
        "@Throws(new ParseError()) function f(): void {}",
        "using [value] = source",
        "await using { value } = source",
        "class C { #value = 1 }",
        "function f() { const { value } = input }",
        "function f([{ value }]: [Value]) {}",
        "public class C {}",
        "private function f(): void {}",
        "function f(): void { new Function(\"return 1\") }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected the removed or invalid form to be rejected: {source}"
        );
    }
}

#[test]
fn parses_all_confirmed_operator_annotations_and_rejects_old_operator_syntax() {
    let source_file = parse_ok(
        r#"
@Fixity
export interface Additive {
  associativity: "left"
}

@Fixity
export interface Multiplicative {
  associativity: "left"
  higherThan: [Additive]
}

@OperatorPosition("infix")
@OperatorFixity(Multiplicative)
export interface Multiplication<Operand = this, Output = this> {
  @Operator("*")
  @OperatorReceiver(Left)
  @OperatorEvaluation("deferred")
  multiply(operand: Operand): Output
}
"#,
    );

    let StatementKind::Export(export) = &source_file.statements[0].kind else {
        panic!("expected the additive fixity interface");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported additive fixity interface");
    };
    let StatementKind::Interface(additive) = &declaration.kind else {
        panic!("expected the additive interface");
    };
    assert_eq!(additive.annotations[0].name.segments[0].name, "Fixity");

    let StatementKind::Export(export) = &source_file.statements[1].kind else {
        panic!("expected the multiplicative fixity interface");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported multiplicative fixity interface");
    };
    let StatementKind::Interface(multiplicative) = &declaration.kind else {
        panic!("expected the multiplicative interface");
    };
    assert_eq!(
        multiplicative.annotations[0].name.segments[0].name,
        "Fixity"
    );

    let StatementKind::Export(export) = &source_file.statements[2].kind else {
        panic!("expected the multiplication interface");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported multiplication interface");
    };
    let StatementKind::Interface(multiplication) = &declaration.kind else {
        panic!("expected the multiplication interface");
    };
    assert_eq!(multiplication.annotations.len(), 2);
    let annotations = &multiplication.members[0].annotations;
    assert_eq!(annotations.len(), 3);
    assert_eq!(annotations[0].name.segments[0].name, "Operator");
    assert_eq!(annotations[1].name.segments[0].name, "OperatorReceiver");
    assert_eq!(annotations[2].name.segments[0].name, "OperatorEvaluation");

    for source in [
        "fixity Additive {}",
        "interface I { operator +(other: I): I }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected old operator syntax to be rejected: {source}"
        );
    }
}

#[test]
fn parses_generic_class_constructors() {
    let source_file = parse_ok(
        r#"
class Box {
  constructor<T>(public value: T) {}
  constructor<T, U>(value: T, other: U) {}
}
"#,
    );

    let StatementKind::Class(class) = &source_file.statements[0].kind else {
        panic!("expected a class");
    };
    let ClassMemberKind::Constructor(first) = &class.members[0].kind else {
        panic!("expected a generic constructor");
    };
    assert_eq!(first.type_parameters.len(), 1);
    let ClassMemberKind::Constructor(second) = &class.members[1].kind else {
        panic!("expected a generic constructor");
    };
    assert_eq!(second.type_parameters.len(), 2);
}

#[test]
fn rejects_generator_yield_context_violations() {
    let messages = parse_error_messages("function* broken(): void { yield* }");
    assert!(messages
        .iter()
        .any(|message| message.contains("requires a delegation operand")));

    for source in [
        "function* broken(): void { try {} finally { yield 1 } }",
        "function* broken(): void { try {} finally { yield* [1] } }",
        "function* outer(): void { function inner(value = yield 1): void {} }",
        "function* outer(): void { class Inner { method(value = yield 1): void {} } }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected the generator yield context violation to be rejected: {source}"
        );
    }

    parse_ok(
        r#"
function* valid(): void {
  try {
    yield 1
  } finally {
    match (value) {
      _ => {
        yield 2
      },
    }
  }
}
"#,
    );
}
