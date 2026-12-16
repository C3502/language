use tsp::ast::*;
use tsp::parse;

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse:\n{source}\ndiagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

fn parse_error_contains(source: &str, expected: &str) {
    let diagnostics = parse(source).expect_err("expected source to fail parsing");
    let messages = diagnostics
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        messages.contains(expected),
        "expected an error containing `{expected}` for:\n{source}\nfound:\n{messages}"
    );
}

#[test]
fn parses_class_heritage_types_and_expressions() {
    let source_file = parse_ok(
        r#"
class Typed extends Base<Number> implements A, B {}
class Expression extends mixin(Base) {}
const First = class extends factory<Number>(Base) {}
const Second = class extends new Factory() {}
"#,
    );

    let StatementKind::Class(typed) = &source_file.statements[0].kind else {
        panic!("expected a class declaration");
    };
    assert!(matches!(
        typed.extends,
        Some(ClassHeritage::Type(TypeNode {
            kind: TypeNodeKind::Named { .. },
            ..
        }))
    ));

    let StatementKind::Class(expression) = &source_file.statements[1].kind else {
        panic!("expected a class declaration");
    };
    assert!(matches!(
        expression.extends,
        Some(ClassHeritage::Expression(Expression {
            kind: ExpressionKind::Call { .. },
            ..
        }))
    ));

    let StatementKind::Variable(first) = &source_file.statements[2].kind else {
        panic!("expected a class expression binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Class(first_class),
        ..
    }) = first.declarations[0].initializer.as_ref()
    else {
        panic!("expected a class expression");
    };
    assert!(matches!(
        first_class.extends,
        Some(ClassHeritage::Expression(Expression {
            kind: ExpressionKind::Call { .. },
            ..
        }))
    ));

    let StatementKind::Variable(second) = &source_file.statements[3].kind else {
        panic!("expected a class expression binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Class(second_class),
        ..
    }) = second.declarations[0].initializer.as_ref()
    else {
        panic!("expected a class expression");
    };
    assert!(matches!(
        second_class.extends,
        Some(ClassHeritage::Expression(Expression {
            kind: ExpressionKind::New { .. },
            ..
        }))
    ));
}

#[test]
fn rejects_removed_non_null_assertions() {
    for source in [
        "const field = maybe!.field",
        "const bare = maybe!",
        "maybe!.run()",
        "const value = maybe!++",
        "maybe! = 1",
    ] {
        parse_error_contains(source, "expected `;` or a line break, found `!`");
    }
}

#[test]
fn parses_sparse_array_literals_and_destructuring_assignments() {
    let source_file = parse_ok(
        r#"
const values = [1, , 2, ,]
const empty = [];
[first, , ...rest] = values
"#,
    );

    let StatementKind::Variable(values) = &source_file.statements[0].kind else {
        panic!("expected an array binding");
    };
    let Some(Expression {
        kind: ExpressionKind::ArrayLiteral(elements),
        ..
    }) = values.declarations[0].initializer.as_ref()
    else {
        panic!("expected an array literal");
    };
    assert_eq!(elements.len(), 4);
    assert!(matches!(elements[0], ArrayElement::Expression(_)));
    assert!(matches!(elements[1], ArrayElement::Hole));
    assert!(matches!(elements[2], ArrayElement::Expression(_)));
    assert!(matches!(elements[3], ArrayElement::Hole));

    let StatementKind::Variable(empty) = &source_file.statements[1].kind else {
        panic!("expected an empty array binding");
    };
    assert!(matches!(
        empty.declarations[0]
            .initializer
            .as_ref()
            .map(|expression| &expression.kind),
        Some(ExpressionKind::ArrayLiteral(elements)) if elements.is_empty()
    ));

    assert!(matches!(
        source_file.statements[2].kind,
        StatementKind::Expression(_)
    ));
}

#[test]
fn enforces_quote_categories_through_parentheses_suffixes_and_branches() {
    let source_file = parse_ok(
        r#"
const typeNode: TypeNode = (quote {
  Array<String>
})
const declaration: ClassDeclaration = quote {
  class Generated {}
} as ClassDeclaration
const branch: ClassDeclaration = choose ? quote {
  class Left {}
} : quote {
  class Right {}
}
const nested: Statement = quote {
  const inner = quote { 1 }
}
"#,
    );

    let categories = source_file
        .statements
        .iter()
        .filter_map(|statement| {
            let StatementKind::Variable(variable) = &statement.kind else {
                return None;
            };
            variable.declarations[0]
                .initializer
                .as_ref()
                .map(|initializer| &initializer.kind)
        })
        .collect::<Vec<_>>();

    let Some(ExpressionKind::Parenthesized(type_quote)) = categories.first() else {
        panic!("expected a parenthesized quote");
    };
    let ExpressionKind::Quote(type_quote) = &type_quote.kind else {
        panic!("expected a quote");
    };
    assert_eq!(type_quote.category, QuoteCategory::TypeNode);

    let Some(ExpressionKind::As {
        expression: declaration_quote,
        ..
    }) = categories.get(1)
    else {
        panic!("expected a cast quote");
    };
    assert!(matches!(
        declaration_quote.kind,
        ExpressionKind::Quote(QuoteExpression {
            category: QuoteCategory::ClassDeclaration,
            ..
        })
    ));

    parse_error_contains(
        "const value: ClassDeclaration = (quote { Array<String> })",
        "invalid quoted syntax",
    );
    parse_ok("const value: ClassDeclaration = quote { class ${\"User\"} {} }");
}

#[test]
fn allows_match_yield_inside_match_finally_but_not_delegated_yield() {
    parse_ok(
        r#"
function* valid(value: Number): Generator<Number> {
  yield match (value) {
    _ => {
      try {
        run()
      } finally {
        yield 1
      }
    },
  }
}
"#,
    );

    parse_error_contains(
        r#"
function* invalid(value: Number): Generator<Number> {
  yield match (value) {
    _ => {
      try {
        run()
      } finally {
        yield* values()
      }
    },
  }
}
"#,
        "`yield*` is not allowed in a match branch",
    );
}

#[test]
fn rejects_invalid_accessors_abstract_members_and_object_type_accessors() {
    for source in [
        "class C { *get value(): Number { return 1 } }",
        "class C { *set value(value: Number) {} }",
        "abstract class C { static abstract value: Number }",
        "abstract class C { private abstract run(): void }",
        "abstract class C { abstract async run(): Promise<void> }",
        "abstract class C { abstract *values(): Iterator<Number> }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected source to be rejected: {source}"
        );
    }

    for source in [
        "const value: { get current(value: Number): Number } = input",
        "const value: { set current() } = input",
        "const value: { set current(value?: Number) } = input",
        "const value: { set current(...value: Number[]) } = input",
        "const value: { set current(value: Number): void } = input",
        "const value: { readonly get current(): Number } = input",
    ] {
        assert!(
            parse(source).is_err(),
            "expected object type accessor to be rejected: {source}"
        );
    }

    parse_ok(
        r#"
abstract class C {
  protected abstract readonly value: Number
  protected abstract run(): void
  protected abstract get current(): Number
  protected abstract set current(value: Number)
}
"#,
    );
}

#[test]
fn validates_readonly_types_and_infer_contexts() {
    parse_ok(
        r#"
const array: readonly Number[] = values
const tuple: readonly [Number, String] = values
const conditional: T extends Array<infer V> ? V : never = value
type Select<T> {
  return match (T) {
    Array<infer V> => V,
    _ => never,
  }
}
"#,
    );

    for source in [
        "const value: readonly Number = input",
        "const value: infer T = input",
        "const value: _ = input",
        "const value: Array<infer T> = input",
    ] {
        assert!(
            parse(source).is_err(),
            "expected type form to be rejected: {source}"
        );
    }
}

#[test]
fn rejects_invalid_assignment_update_and_operator_forms() {
    for source in [
        "const value = 1 = 2",
        "const value = run() = 1",
        "const value = (1) = 2",
        "const value = (a + b) = 2",
        "const value = (a + b)++",
        "const value = [1] = values",
        "const value = ([a]) = values",
        "const value = [([a])] = values",
        "const value = [a, ...rest, b] = values",
        "const value = [...first, ...second] = values",
        "const value = [a] += values",
        "const value = object?.field = 1",
        "const value = (object?.field) = 1",
        "const value = object?.field.value = 1",
        "const value = object?.field[0] = 1",
        "const value = object?.method().value = 1",
        "const value = object?.field++",
        "const value = (object?.field)++",
        "const value = object?.field.value++",
        "const value = object?.method().value++",
        "const value = 1++",
        "const value = -left ** right",
        "async function run() { return await 2 ** 3 }",
        "const value = left ?? middle || right",
        "const value = left && middle ?? right",
    ] {
        assert!(
            parse(source).is_err(),
            "expected expression form to be rejected: {source}"
        );
    }

    parse_ok(
        r#"
const first = (-left) ** right
async function run() {
  const awaited = (await 2) ** 3
}
const second = (left ?? middle) || right;
const third = left ?? (middle || right);
(a) = 2;
((a)) = 2;
(object.field) = 2;
((object?.field).value) = 2;
(object?.field)[0] = 2;
[a, ...rest] = values;
[(a)] = values;
[...[a]] = [[1]];
"#,
    );
}

#[test]
fn rejects_for_each_declaration_initializers() {
    for source in [
        "for (let item = 1 of values) {}",
        "for (const item = 1 of values) {}",
        "for (let key = 1 in object) {}",
        "for (const key = 1 in object) {}",
    ] {
        parse_error_contains(source, "cannot have an initializer");
    }

    parse_ok("for (let index = 0; index < 1; index = index + 1) {}");
}

#[test]
fn rejects_removed_macro_phase_and_operator_annotations() {
    parse_ok(
        r#"
macro Syntax(declaration: ClassDeclaration): ClassDeclaration {
  return declaration
}

macro Typed(declaration: ClassDeclaration): ClassDeclaration {
  return declaration
}
"#,
    );

    for source in [
        "@Fixity class C {}",
        "@Operator(\"+\") class C { run(): void {} }",
        "@OperatorPosition(\"infix\") class C {}",
        "@OperatorFixity(Additive) interface Addition {}",
        "@OperatorReceiver(Left) interface Addition { add(value: Number): Number }",
        "@OperatorEvaluation(\"deferred\") interface Addition { add(value: Number): Number }",
        "@MacroPhase(MacroPhase.Syntax) macro M(declaration: ClassDeclaration): ClassDeclaration { return declaration }",
        "@MacroPhase(MacroPhase.Syntax) class C {}",
        "@MacroPhase(MacroPhase.Unknown) macro M(declaration: ClassDeclaration): ClassDeclaration { return declaration }",
        "@MacroPhase(\"syntax\") macro M(declaration: ClassDeclaration): ClassDeclaration { return declaration }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected annotation placement or argument to be rejected: {source}"
        );
    }
}

#[test]
fn validates_annotation_arity_and_rejects_annotation_expressions() {
    parse_ok(
        r#"
import { Repeatable } from "std"

@Repeatable
annotation Required {
  constructor(value: Number, optional?: String, ...rest: Boolean[]) {}
}

@Required(1)
class One {}

@Required(1, "value")
@Required(1, "value", true, false)
class Many {}
"#,
    );

    for source in [
        "annotation A {} @A(1) class C {}",
        "annotation A { constructor(value: Number) {} } @A() class C {}",
        "annotation A {} const value = @A",
        "annotation A {} const value = call(@A(1))",
    ] {
        assert!(
            parse(source).is_err(),
            "expected annotation use to be rejected: {source}"
        );
    }
}

#[test]
fn validates_type_parameter_tuple_and_parenthesized_parameter_order() {
    parse_ok(
        r#"
interface Box<T = Number, U = String> {}
const tuple: [first: Number, second?: String, ...rest: Boolean[]] = value
const callable: (first: Number, second?: String, ...rest: Boolean[]) => void = value
"#,
    );

    for source in [
        "interface Box<T = Number, U> {}",
        "function run<T = Number, U>(): void {}",
        "const value: [first?: Number, second: String] = input",
        "const value: [...items: Number[], last: String] = input",
        "const value: [...items?: Number[]] = input",
        "const value: [...first: Number[], ...second: String[]] = input",
        "const value: (first?: Number, second: String) => void = input",
        "const value: (...first: Number[], second: String) => void = input",
        "const value = match (input) { [...rest,] => rest, _ => [] }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected ordering or rest syntax to be rejected: {source}"
        );
    }
}

#[test]
fn parses_type_match_tail_expressions_and_preserves_semicolon_state() {
    let source_file = parse_ok(
        r#"
type Tail<T> {
  return match (T) {
    _ => {
      T
    },
  }
}

type Discarded<T> {
  return match (T) {
    _ => {
      T;
    },
  }
}
"#,
    );

    let tail_block = |index: usize| {
        let StatementKind::TypeAlias(alias) = &source_file.statements[index].kind else {
            panic!("expected a type computation declaration");
        };
        let block = alias
            .computation()
            .expect("expected a type computation block");
        let [TypeComputationStatement::Return(return_type)] = block.statements.as_slice() else {
            panic!("expected a type return");
        };
        let TypeNodeKind::Match(match_expression) = &return_type.type_node.kind else {
            panic!("expected a type match");
        };
        let TypeMatchArmBody::Block(block) = &match_expression.arms[0].body else {
            panic!("expected a type match block");
        };
        block
    };

    assert!(matches!(
        &tail_block(0).statements[0],
        TypeMatchBlockStatement::Expression {
            has_semicolon: false,
            ..
        }
    ));
    assert!(matches!(
        &tail_block(1).statements[0],
        TypeMatchBlockStatement::Expression {
            has_semicolon: true,
            ..
        }
    ));
}

#[test]
fn parses_interface_member_names_without_confusing_signatures() {
    for source in [
        "interface I { return: Number; new: Number }",
        "interface I { return<T>(value: T): T; new(value: Number): Box<Number> }",
        "interface I { return: Number, new: Number, run(): void }",
    ] {
        parse_ok(source);
    }
}

#[test]
fn rejects_lexical_declarations_as_unbraced_embedded_statements() {
    for source in [
        "if (ready) let value = 1",
        "if (ready) const value = 1",
        "if (ready) using resource = open()",
        "while (ready) let value = 1",
        "for (;;) const value = 1",
    ] {
        assert!(
            parse(source).is_err(),
            "expected lexical declaration body to be rejected: {source}"
        );
    }
}

#[test]
fn supports_macro_type_node_parameters_and_user_throws_shadowing() {
    parse_ok(
        r#"
macro KeepType(value: TypeNode): TypeNode {
  return value
}

@KeepType(Array<String>)
class Generated {}

macro KeepQualifiedType(value: Compiler.TypeNode): TypeNode {
  return value
}

@KeepQualifiedType(Box<Number>)
class Qualified {}

annotation Throws {
  constructor(value: Number) {}
}

@Throws(1)
class UserThrows {}
"#,
    );
}

#[test]
fn validates_module_export_and_declare_global_placement() {
    parse_ok(
        r#"
export { type default as DefaultType } from "./types"
export * as "namespace" from "./module"
declare global {
  interface Number {
    isEven(): Boolean { return this % 2 == 0 }
  }
}
"#,
    );

    for source in [
        "export default 1; export { value as default }",
        "export default 1; export * as default from \"./module\"",
        "function run(): void { import { value } from \"./module\" }",
        "if (ready) { export { value } }",
        "function run(): void { declare global { interface Number {} } }",
        "namespace N { declare global { interface Number {} } }",
        "declare global { export default 1 }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected module placement to be rejected: {source}"
        );
    }
}

#[test]
fn validates_import_bindings_and_inline_type_as_disambiguation() {
    parse_ok(
        r#"
import { default as DefaultValue, type as as as, type "content-type" as contentType } from "./module"
import type from "./value-module"
export { type as as as, type default, type "content-type" as contentType } from "./module"
"#,
    );

    for source in [
        "import { default } from \"./module\"",
        "import type { class } from \"./module\"",
        "import { value as static } from \"./module\"",
        "import static from \"./module\"",
        "import type DefaultValue, { NamedValue } from \"./module\"",
        "import type DefaultValue, * as Namespace from \"./module\"",
    ] {
        assert!(
            parse(source).is_err(),
            "expected invalid import binding to be rejected: {source}"
        );
    }
}

#[test]
fn parses_async_and_generator_interface_default_methods() {
    let source_file = parse_ok(
        r#"
interface AsyncValues {
  async load(): Promise<Number> {
    return await loadNumber()
  }

  *values(): Generator<Number> {
    yield 1
  }
}
"#,
    );

    let StatementKind::Interface(interface) = &source_file.statements[0].kind else {
        panic!("expected an interface");
    };
    let InterfaceMemberKind::Method(load) = &interface.members[0].kind else {
        panic!("expected an async method");
    };
    assert!(load.is_async);
    assert!(!load.is_generator);

    let InterfaceMemberKind::Method(values) = &interface.members[1].kind else {
        panic!("expected a generator method");
    };
    assert!(!values.is_async);
    assert!(values.is_generator);

    for source in [
        "interface I { async load(): Promise<Number> }",
        "interface I { *values(): Generator<Number> }",
        "interface I { async *values(): Generator<Number> }",
    ] {
        parse_error_contains(source, "interface method body");
    }
}

#[test]
fn validates_annotations_inside_expression_owned_bodies_and_nested_values() {
    for source in [
        r#"
const run = () => {
  @Platform("windows")
  function inner(): void {}
}
"#,
        r#"
@Target(AnnotationTarget.ClassDeclaration)
annotation ClassOnly {}
const Generated = class {
  @ClassOnly
  method(): void {}
}
"#,
        r#"
annotation Inner {
  constructor(value: Number) {}
}
annotation Outer {
  constructor(inner: Inner) {}
}
@Outer(@Inner())
class Invalid {}
"#,
        r#"
@MacroPhase(MacroPhase.Syntax)
import { value } from "./value"
"#,
        r#"
class C {
  @MacroPhase(MacroPhase.Syntax)
  constructor() {}
}
"#,
    ] {
        assert!(
            parse(source).is_err(),
            "expected annotation validation to reject: {source}"
        );
    }
}

#[test]
fn parses_adjacent_macro_type_arguments_and_imported_macro_type_syntax() {
    let source_file = parse_ok(
        r#"
macro Keep(declaration: ClassDeclaration, base: TypeNode, name: String): ClassDeclaration {
  return declaration
}

@Keep(Number, createName())
class Generated {}

import { Imported } from "./macros"
@Imported(Array<String>)
class ImportedGenerated {}
"#,
    );

    let StatementKind::Class(class) = &source_file.statements[1].kind else {
        panic!("expected a generated class");
    };
    assert!(matches!(
        class.annotations[0].arguments.as_slice(),
        [
            AnnotationArgument::Type(_),
            AnnotationArgument::Expression(_)
        ]
    ));

    let StatementKind::Class(class) = &source_file.statements[3].kind else {
        panic!("expected an imported generated class");
    };
    assert!(matches!(
        class.annotations[0].arguments.as_slice(),
        [AnnotationArgument::Type(_)]
    ));
}

#[test]
fn rejects_quote_spread_in_single_node_slots_and_preserves_match_tail_state() {
    parse_ok(
        r#"
const declaration: ClassDeclaration = quote {
  class Generated { ${...members} }
}
const call: CallExpression = quote {
  run(${...arguments})
}
"#,
    );
    parse_error_contains(
        r#"
const declaration: ClassDeclaration = quote {
  class Generated { value = ${...nodes} }
}
"#,
        "node list position",
    );

    let source_file = parse_ok(
        r#"
const result = match (value) {
  0 => { 1 },
  _ => { 2; },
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
    let MatchArmBody::Block(first) = &match_expression.arms[0].body else {
        panic!("expected a block arm");
    };
    let MatchArmBody::Block(second) = &match_expression.arms[1].body else {
        panic!("expected a block arm");
    };
    assert!(matches!(
        first.statements[0].kind,
        StatementKind::Expression(ExpressionStatement {
            has_semicolon: false,
            ..
        })
    ));
    assert!(matches!(
        second.statements[0].kind,
        StatementKind::Expression(ExpressionStatement {
            has_semicolon: true,
            ..
        })
    ));
}

#[test]
fn covers_retention_and_conditional_macro_enum_arguments() {
    parse_ok(
        r#"
import { Architecture, Evaluation, Platform } from "std"
import { ArchitectureTarget, EvaluationTarget, PlatformTarget, Retention, RetentionPolicy } from "std"

@Retention(RetentionPolicy.Source)
annotation SourceOnly {}

@Retention(RetentionPolicy.Binary)
annotation BinaryOnly {}

@Evaluation(EvaluationTarget.CompileTime, EvaluationTarget.Runtime)
@Platform(
  PlatformTarget.Windows,
  PlatformTarget.MacOS,
  PlatformTarget.Linux,
  PlatformTarget.Android,
  PlatformTarget.IOS,
  PlatformTarget.HarmonyOS,
  PlatformTarget.OpenHarmony,
  PlatformTarget.FreeBSD,
)
@Architecture(
  ArchitectureTarget.X64,
  ArchitectureTarget.ARM64,
  ArchitectureTarget.X86,
  ArchitectureTarget.ARM,
  ArchitectureTarget.RISCV64,
  ArchitectureTarget.WASM32,
  ArchitectureTarget.WASM64,
)
function portable(): void {}

@Platform(PlatformTarget.Windows)
@Platform(PlatformTarget.Linux)
function repeatedConditional(): void {}

@Platform(PlatformTarget.Windows)
import { openFile } from "./native/windows"
"#,
    );

    for source in [
        "@Marker import { value } from \"./module\"; annotation Marker {}",
        "import { Retention, RetentionPolicy } from \"std\"\n@Retention(RetentionPolicy.Source) class Invalid {}",
        "import { Retention, RetentionPolicy } from \"std\"\n@Retention(RetentionPolicy.Binary) interface Invalid {}",
    ] {
        assert!(
            parse(source).is_err(),
            "expected retention or import annotation placement to be rejected: {source}"
        );
    }

    parse_ok(
        r#"
import { AnnotationTarget, Target } from "std"

@Target(AnnotationTarget.FunctionDeclaration)
annotation FunctionOnly {}

@FunctionOnly
function allowed(): void {}
"#,
    );
}

#[test]
fn parses_trailing_closures_with_existing_arguments_and_respects_same_line_start() {
    let source_file = parse_ok(
        r#"
execute(1) { run() }
execute
{ run() }
"#,
    );

    let StatementKind::Expression(first) = &source_file.statements[0].kind else {
        panic!("expected an expression statement");
    };
    assert!(matches!(
        first.expression.kind,
        ExpressionKind::Call {
            trailing_closure: Some(_),
            ..
        }
    ));
    assert!(matches!(
        source_file.statements[1].kind,
        StatementKind::Expression(_)
    ));
    assert!(matches!(
        source_file.statements[2].kind,
        StatementKind::Block(_)
    ));
}
