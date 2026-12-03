use tsp::ast::*;
use tsp::{check, parse};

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

fn assert_diagnostic_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.diagnostic.code.as_deref() == Some(expected) }),
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

fn parse_error_contains(source: &str, expected: &str) {
    let messages = parse(source)
        .expect_err("expected source to fail parsing")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        messages.contains(expected),
        "expected an error containing {expected:?} for:\n{source}\ngot {messages}"
    );
}

#[test]
fn parses_templates_dynamic_imports_and_checked_casts() {
    let source_file = parse_ok(
        r#"
const message = `Hello ${name} and ${count + 1}`
const module = import("./models")
const value = input as Number
const nested = input as Namespace.Type<Number>
"#,
    );

    let StatementKind::Variable(template) = &source_file.statements[0].kind else {
        panic!("expected a template binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Template(template),
        ..
    }) = template.declarations[0].initializer.as_ref()
    else {
        panic!("expected a template literal");
    };
    assert_eq!(template.quasis.len(), 3);
    assert_eq!(template.expressions.len(), 2);

    let StatementKind::Variable(dynamic_import) = &source_file.statements[1].kind else {
        panic!("expected a dynamic import binding");
    };
    assert!(matches!(
        dynamic_import.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Import(_))
    ));

    let StatementKind::Variable(cast) = &source_file.statements[2].kind else {
        panic!("expected a cast binding");
    };
    assert!(matches!(
        cast.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::As { .. })
    ));
}

#[test]
fn parses_dynamic_imports_in_statement_position() {
    let source_file = parse_ok(
        r#"
import("./models")
if (ready) import("./runtime")
"#,
    );

    let StatementKind::Expression(import) = &source_file.statements[0].kind else {
        panic!("expected a dynamic import expression statement");
    };
    assert!(matches!(import.expression.kind, ExpressionKind::Import(_)));

    let StatementKind::If(branch) = &source_file.statements[1].kind else {
        panic!("expected an if statement");
    };
    assert!(matches!(
        branch.then_branch.kind,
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
fn parses_quote_interpolation_and_factory_calls() {
    let source_file = parse_ok(
        r#"
const type: TypeNode = quote {
  Array<String>
}

const name = createIdentifier("User")
const declaration: ClassDeclaration = quote {
  class ${name} {}
}

const generated = quote {
  class Generated {
    ${...declaration.members}
  }
}
"#,
    );

    let StatementKind::Variable(type_node) = &source_file.statements[0].kind else {
        panic!("expected a quote binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(quote),
        ..
    }) = type_node.declarations[0].initializer.as_ref()
    else {
        panic!("expected a quote");
    };
    assert!(matches!(quote.body.items[0], QuoteItem::Syntax(_)));

    let StatementKind::Variable(declaration) = &source_file.statements[2].kind else {
        panic!("expected a declaration quote");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(quote),
        ..
    }) = declaration.declarations[0].initializer.as_ref()
    else {
        panic!("expected a quote");
    };
    assert!(quote.body.items.iter().any(
        |item| matches!(item, QuoteItem::Interpolation(interpolation) if !interpolation.is_spread)
    ));

    let StatementKind::Variable(generated) = &source_file.statements[3].kind else {
        panic!("expected a generated quote");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(quote),
        ..
    }) = generated.declarations[0].initializer.as_ref()
    else {
        panic!("expected a quote");
    };
    assert!(quote.body.items.iter().any(
        |item| matches!(item, QuoteItem::Interpolation(interpolation) if interpolation.is_spread)
    ));
}

#[test]
fn parses_trailing_closures_and_chains() {
    let source_file = parse_ok(
        r#"
execute(async () => { await sleep(1000) })
Column {
  Text("Hello")
  Button("Continue").onClick { navigate() }.width(200)
}
  .padding(24)
"#,
    );

    let StatementKind::Expression(execute) = &source_file.statements[0].kind else {
        panic!("expected an execute call");
    };
    assert!(matches!(
        execute.expression.kind,
        ExpressionKind::Call { .. }
    ));

    let StatementKind::Expression(column) = &source_file.statements[1].kind else {
        panic!("expected a trailing-closure call");
    };
    let ExpressionKind::Call { callee, .. } = &column.expression.kind else {
        panic!("expected the chained padding call");
    };
    let ExpressionKind::Member {
        object,
        property,
        optional: false,
    } = &callee.kind
    else {
        panic!("expected a member access in the chain");
    };
    assert_eq!(property.name, "padding");
    let ExpressionKind::Call {
        arguments,
        trailing_closure,
        ..
    } = &object.kind
    else {
        panic!("expected a trailing-closure call");
    };
    assert!(arguments.is_empty());
    assert!(trailing_closure.is_some());
}

#[test]
fn parses_generic_calls_and_constructors() {
    let source_file = parse_ok(
        r#"
const box = new Box<Number>(1)
const value = identity<Number>(1)
const nested = factory<Namespace.Type<Number>>()
"#,
    );

    let StatementKind::Variable(constructed) = &source_file.statements[0].kind else {
        panic!("expected a new expression binding");
    };
    assert!(matches!(
        constructed.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::New {
            type_arguments,
            ..
        }) if type_arguments.len() == 1
    ));
}

#[test]
fn accepts_compile_time_annotation_parameter_types() {
    parse_ok(
        r#"
import { Transparent } from "std"

@Transparent
interface Identifier extends String {}

type Label = String
enum Mode { Fast = 0, Safe }
enum Code { Ok = 0 }

annotation Nested {
  constructor(value: Number) {}
}

annotation Config {
  constructor(
    public readonly count: Number,
    name: String,
    enabled: Boolean,
    size: BigInt,
    absent: null,
    missing: undefined,
    literal: "ready",
    mode: Mode,
    code: Code,
    id: Identifier,
    label: Label,
    values: Number[],
    array: Array<Number>,
    pair: [String, Number],
    nested: Nested,
    ...rest: Boolean[]
  ) {}
}
"#,
    );
}

#[test]
fn accepts_compile_time_annotation_arguments() {
    parse_ok(
        r#"
enum Mode { Fast = 0, Safe }

annotation Nested {
  constructor(value: Number) {}
}

annotation Args {
  constructor(
    count: Number,
    name: String,
    enabled: Boolean,
    size: BigInt,
    absent: null,
    missing: undefined,
    mode: Mode,
    values: Number[],
    pair: [String, Number],
    nested: Nested,
    negative: Number
  ) {}
}

@Args(1, "name", true, 1n, null, undefined, Mode.Fast, [1, 2], ["x", 3], @Nested(1), -1)
class Configured {}
"#,
    );
}

#[test]
fn rejects_disallowed_annotation_parameter_types() {
    for source in [
        "annotation Bad { constructor(value: Symbol) {} }",
        "annotation Bad { constructor(value: unknown) {} }",
        "annotation Bad { constructor(value: void) {} }",
        "annotation Bad { constructor(value: never) {} }",
        "class User {}\nannotation Bad { constructor(value: User) {} }",
        "interface User { name: String }\nannotation Bad { constructor(value: User) {} }",
        "annotation Bad { constructor(value: () => void) {} }",
        "annotation Bad { constructor(value: Promise<Number>) {} }",
        "annotation Bad { constructor(value: { name: String }) {} }",
        "annotation Bad { constructor(value: Array<Symbol>) {} }",
        "annotation Bad { constructor(value: [Number, Symbol]) {} }",
        "enum Result<T> { Ok(value: T) }\nannotation Bad { constructor(value: Result<Number>) {} }",
        "type BadType = Symbol\nannotation Bad { constructor(value: BadType) {} }",
        "import { Transparent } from \"std\"\n@Transparent\ninterface BadType extends Symbol {}\nannotation Bad { constructor(value: BadType) {} }",
        "annotation Bad { constructor(value) {} }",
        "annotation Bad { constructor(value: Number = getDefault()) {} }",
        "annotation Bad { constructor(value: TypeNode) {} }",
    ] {
        assert_diagnostic_code(source, "annotation-parameter-type");
    }
}

#[test]
fn rejects_runtime_and_complex_annotation_arguments() {
    for source in [
        r#"
let runtime = 1
annotation A { constructor(value: Number) {} }
@A(runtime)
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A(getValue())
class C {}
"#,
        r#"
class User {}
annotation A { constructor(value: Number) {} }
@A(new User())
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A(Promise.resolve(1))
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A(() => 1)
class C {}
"#,
        r#"
let runtime = createValue()
annotation A { constructor(value: Number) {} }
@A(runtime.value)
class C {}
"#,
        r#"
let runtime = 1
annotation A { constructor(value: Number[]) {} }
@A([1, runtime])
class C {}
"#,
        r#"
let runtime = 1
annotation Nested { constructor(value: Number) {} }
annotation A { constructor(value: Nested) {} }
@A(@Nested(runtime))
class C {}
"#,
        r#"
let runtime = 1
annotation A { constructor(value: String) {} }
@A(`value ${runtime}`)
class C {}
"#,
    ] {
        assert_diagnostic_code(source, "annotation-parameter-type");
    }
}

#[test]
fn accepts_compile_time_annotation_constant_expressions() {
    parse_ok(
        r#"
annotation Nested {
  constructor(value: Number) {}
}

annotation Calculated {
  constructor(
    arithmetic: Number,
    comparison: Boolean,
    logical: Boolean,
    bitwise: Number,
    concatenated: String,
    templated: String,
    conditional: Number,
    indexed: String,
    convertedNumber: Number,
    convertedString: String,
    convertedBoolean: Boolean,
    convertedBigInt: BigInt,
    nested: Nested
  ) {}
}

@Calculated(
  1 + 2 * 3,
  4 >= 3 && 2 != 1,
  true || false,
  (5 & 3) | (1 << 3),
  "hello" + " " + "world",
  `value=${1 + 2}`,
  true ? 10 : 20,
  ["first", "second"][1],
  Number("42"),
  String(42),
  Boolean(0),
  BigInt("123"),
  @Nested(1 + 1)
)
class Configured {}
"#,
    );
}

#[test]
fn checks_annotation_argument_categories_after_evaluation() {
    for source in [
        r#"
annotation A { constructor(value: String) {} }
@A(1 + 2)
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A("a" + "b")
class C {}
"#,
        r#"
annotation A { constructor(value: Boolean) {} }
@A(1 < 2 ? "yes" : 0)
class C {}
"#,
        r#"
annotation A { constructor(value: "ready") {} }
@A("other")
class C {}
"#,
        r#"
annotation A { constructor(value: Number[]) {} }
@A([1, "two"])
class C {}
"#,
        r#"
annotation A { constructor(value: [String, Number]) {} }
@A(["one", 2, 3])
class C {}
"#,
        r#"
annotation Nested { constructor(value: String) {} }
annotation A { constructor(value: Nested) {} }
@A(@Nested(1))
class C {}
"#,
    ] {
        assert_diagnostic_code(source, "annotation-parameter-type");
    }
}

#[test]
fn rejects_out_of_bounds_zero_division_and_unresolvable_annotation_expressions() {
    for source in [
        r#"
annotation A { constructor(value: Number) {} }
@A([1, 2][2])
class C {}
"#,
        r#"
annotation A { constructor(value: String) {} }
@A("abc"[3])
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A(1 / 0)
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A(1 % 0)
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A(1 + missingValue)
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A(Number("not a number"))
class C {}
"#,
        r#"
annotation A { constructor(value: BigInt) {} }
@A(BigInt(1.5))
class C {}
"#,
        r#"
annotation A { constructor(value: Number) {} }
@A(1e308 * 1e308)
class C {}
"#,
        r#"
annotation A { constructor(value: BigInt) {} }
@A(2n ** -1n)
class C {}
"#,
    ] {
        assert_diagnostic_code(source, "annotation-parameter-type");
    }
}

#[test]
fn accepts_ast_node_macro_targets_and_returns() {
    parse_ok(
        r#"
import type {
  ClassDeclaration as ClassNode,
  ImportDeclaration,
  Statement as AstStatement,
  TypeNode,
} from "std/ast"
import type * as Ast from "std/ast"

macro Identity(target: ClassDeclaration): ClassDeclaration {
  return target
}

macro Constrained<T extends Declaration>(target: T): T {
  return target
}

macro AliasTarget(target: ClassNode): void {}
macro ImportTarget(target: ImportDeclaration): void {}

macro TypeTarget(target: TypeNode): TypeNode[] {
  return []
}

macro NamespaceTarget(target: Ast.TypeNode): AstStatement[] {
  return []
}

macro QualifiedTarget(target: Compiler.ImportDeclaration): ImportDeclaration[] {
  return []
}

macro Sequence(target: ClassDeclaration): ClassDeclaration[] {
  return [target]
}
"#,
    );
}

#[test]
fn accepts_explicit_std_ast_node_macro_targets() {
    let source = r#"
import type {
  Declaration,
  Expression,
  Statement,
  TypeNode,
  ClassDeclaration,
  FunctionDeclaration,
  InterfaceDeclaration,
  EnumDeclaration,
  TypeAliasDeclaration,
  NamespaceDeclaration,
  AnnotationDeclaration,
  MacroDeclaration,
  ImportDeclaration,
  ExportDeclaration,
} from "std/ast"
import type * as Ast from "std/ast"

macro ClassTarget(target: ClassDeclaration): void {}
macro FunctionTarget(target: FunctionDeclaration): void {}
macro InterfaceTarget(target: InterfaceDeclaration): void {}
macro EnumTarget(target: EnumDeclaration): void {}
macro TypeAliasTarget(target: TypeAliasDeclaration): void {}
macro NamespaceTarget(target: NamespaceDeclaration): void {}
macro AnnotationTarget(target: AnnotationDeclaration): void {}
macro MacroTarget(target: MacroDeclaration): void {}
macro ImportTarget(target: ImportDeclaration): void {}
macro ExportTarget(target: ExportDeclaration): void {}
macro BaseTarget(target: Declaration): Declaration { return target }
macro ExpressionTarget(target: Expression): Expression { return target }
macro StatementTarget(target: Statement): Statement { return target }
macro TypeTarget(target: TypeNode): TypeNode { return target }
macro NamespaceQualifiedTarget(target: Ast.ImportDeclaration): Ast.ImportDeclaration {
  return target
}
"#;
    let result = check(source);
    assert!(
        result.is_empty(),
        "expected std/ast macro types to check successfully, got {result:?}"
    );
}

#[test]
fn rejects_locally_shadowed_ast_node_macro_types() {
    for source in [
        "interface FakeDeclaration {}\nmacro M(target: FakeDeclaration): void {}",
        "class FakeDeclaration {}\nmacro M(target: FakeDeclaration): void {}",
        "interface ClassDeclaration {}\nmacro M(target: ClassDeclaration): void {}",
        "type ClassDeclaration = Number\nmacro M(target: ClassDeclaration): void {}",
        "enum ClassDeclaration { Value = 0 }\nmacro M(target: ClassDeclaration): void {}",
        "import type { ClassDeclaration } from \"./fake\"\nmacro M(target: ClassDeclaration): void {}",
        "namespace FakeAst { export interface ClassDeclaration {} }\nmacro M(target: FakeAst.ClassDeclaration): void {}",
    ] {
        assert_diagnostic_code(source, "macro-target-type");
    }

    for source in [
        "interface FakeDeclaration {}\nmacro M(target: ClassDeclaration): FakeDeclaration { return target }",
        "interface ClassDeclaration {}\nmacro M(target: ClassDeclaration): ClassDeclaration { return target }",
        "import type { Declaration } from \"./fake\"\nmacro M(target: ClassDeclaration): Declaration { return target }",
        "namespace FakeAst { export interface Declaration {} }\nmacro M(target: ClassDeclaration): FakeAst.Declaration { return target }",
    ] {
        assert_diagnostic_code(source, "macro-return-type");
    }
}

#[test]
fn rejects_invalid_macro_target_parameters() {
    for source in [
        "macro NoTarget(): void {}",
        "macro Wrong(target: Number): void {}",
        "macro Wrong(target: String): void {}",
        "macro Wrong(target: unknown): void {}",
        "class User {}\nmacro Wrong(target: User): void {}",
        "interface User { name: String }\nmacro Wrong(target: User): void {}",
        "macro Wrong(target: ClassDeclaration[]): void {}",
        "macro Wrong<T>(target: T): void {}",
        "macro Wrong(target): void {}",
        "macro Wrong(target: Promise<ClassDeclaration>): void {}",
    ] {
        assert_diagnostic_code(source, "macro-target-type");
    }
}

#[test]
fn rejects_invalid_macro_return_types() {
    for source in [
        "macro Wrong(target: ClassDeclaration): Number { return 1 }",
        "macro Wrong(target: ClassDeclaration): String { return \"value\" }",
        "macro Wrong(target: ClassDeclaration): Promise<ClassDeclaration> { return target }",
        "macro Wrong(target: ClassDeclaration): unknown { return target }",
        "macro Wrong(target: ClassDeclaration): never { return target }",
        "macro Wrong(target: ClassDeclaration): Array<Number> { return [] }",
        "import type { ClassDeclaration } from \"std/ast\"\nmacro Wrong(target: ClassDeclaration) { return 1 }",
        "class User {}\nmacro Wrong(target: ClassDeclaration): User { return target }",
        "macro Wrong<T extends Number>(target: ClassDeclaration): T { return target }",
    ] {
        assert_diagnostic_code(source, "macro-return-type");
    }
}

#[test]
fn infers_macro_results_and_expands_nodes_sequences_and_void() {
    let source = r#"
import type { ClassDeclaration as Target } from "std/ast"
import { createClassDeclaration } from "std/ast"
macro Keep<T extends Target>(node: T) { const copy = node; return quote { ${copy} } }
macro Add(node: Target) { return [node, createClassDeclaration("Extra", [])] }
macro Drop(node: Target) {}
macro Replace(node: Target) { return quote { interface Made {} } }
macro Generate(node: Target, replace: Boolean) {
    if (replace) { return quote { class Generated {} } }
    return node
}
export macro FromHelper(node: Target) { return makeReplacement() }
function makeReplacement() { return quote { interface FromLaterHelper {} } }
macro Choose(node: Target, keep: Boolean) {
    if (keep) { return node }
    return quote { function Switched() {} }
}
@Keep class Kept {}
@Add class Original {}
@Drop class Gone {}
@Replace class Replaced {}
@Generate(true) class Template {}
@Generate(false) class Untouched {}
@FromHelper class ForwardReference {}
@Choose(false) class Fallback {}
"#;
    let diagnostics = check(source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    let expanded = tsp::expand(source).unwrap();
    let classes: Vec<_> = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        classes,
        ["Kept", "Original", "Extra", "Generated", "Untouched"]
    );
    let interfaces: Vec<_> = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Interface(decl) => Some(decl.name.name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(interfaces, ["Made", "FromLaterHelper"]);
    assert!(expanded.statements.iter().any(|statement| matches!(&statement.kind, StatementKind::Function(function) if function.name.name == "Switched")));
}

#[test]
fn infers_quoted_macro_results_in_the_target_member_category() {
    let source = r#"
import type { MethodDeclaration as Method, InterfaceMethodDeclaration, Parameter } from "std/ast"
macro Rewrite<T extends Method>(member: T) { return quote { renamed(): Number { return 1 } } }
macro RenameSignature(member: InterfaceMethodDeclaration) { return quote { signature(): String } }
macro RenameParameter(parameter: Parameter) { return quote { amount: Number } }
class Example { @Rewrite original(): Number { return 0 } }
interface Contract { @RenameSignature original(): String }
function read(example: Example): Number { return example.renamed() }
function sign(contract: Contract): String { return contract.signature() }
function consume(@RenameParameter input: Number): Number { return amount }
"#;
    let diagnostics = check(source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn validates_inferred_macro_contracts_without_an_invocation() {
    let prelude = "import type { ClassDeclaration as Target } from \"std/ast\"\n";
    for value in ["1", "[1]", "[[node]]", "new ClassDeclaration()"] {
        let source = format!("{prelude}class ClassDeclaration {{}}\nmacro Invalid(node: Target) {{ return {value} }}");
        assert_diagnostic_code(&source, "macro-return-type");
    }
    let mixed = format!(
        "{prelude}macro Mixed(node: Target, keep: Boolean) {{ if (keep) {{ return node }} }}"
    );
    assert_diagnostic_code(&mixed, "return-type-inference");
    let invalid_branch = format!(
        "{prelude}macro Invalid<T extends Target>(node: T, keep: Boolean) {{ if (keep) {{ return node }}; return 1 }}"
    );
    assert_diagnostic_code(&invalid_branch, "return-type-inference");
    let signature = format!("{prelude}export macro Signature(node: Target)");
    let diagnostics = tsp::parse_for_path(&signature, "macros.d.tsp").unwrap_err();
    assert!(diagnostics
        .iter()
        .any(|issue| issue.code.as_deref() == Some("macro-return-type")));
}

#[test]
fn enforces_annotation_constructor_shape_and_parameter_modifiers() {
    parse_error_contains(
        "annotation Broken { constructor() {} constructor() {} }",
        "at most one constructor",
    );
    parse_error_contains(
        "annotation Broken { constructor() { run() } }",
        "must have an empty body",
    );
    parse_ok("annotation Fine { constructor(public readonly value: Number) {} }");
    parse_ok("annotation Fine { constructor(readonly value: Number) {} }");
    assert!(
        parse("annotation Broken { constructor(public static value: Number) {} }").is_err(),
        "static parameter modifiers must be rejected"
    );
}
