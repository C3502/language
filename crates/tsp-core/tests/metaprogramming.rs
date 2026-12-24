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
const value = input as Int
const nested = input as Namespace.Type<Int>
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

const name = Identifier.create("User")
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
const box = new Box<Int>(1)
const value = identity<Int>(1)
const nested = factory<Namespace.Type<Int>>()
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
type Identifier = String & String
type Label = String | Int
enum Mode { Fast = 0, Safe }
enum Code { Ok = 0 }

annotation Nested {
  constructor(value: Int) {}
}

annotation Config {
  constructor(
    public readonly count: Int,
    name: String,
    enabled: Boolean,
    size: Int,
    absent: null,
    missing: undefined,
    literal: "ready",
    mode: Mode,
    code: Code,
    id: Identifier,
    label: Label,
    values: Int[],
    array: Array<Int>,
    pair: [String, Int],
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
  constructor(value: Int) {}
}

annotation Args {
  constructor(
    count: Int,
    name: String,
    enabled: Boolean,
    size: Int,
    absent: null,
    missing: undefined,
    mode: Mode,
    values: Int[],
    pair: [String, Int],
    nested: Nested,
    negative: Int
  ) {}
}

@Args(1, "name", true, 1, null, undefined, Mode.Fast, [1, 2], ["x", 3], @Nested(1), -1)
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
        "annotation Bad { constructor(value: Promise<Int>) {} }",
        "annotation Bad { constructor(value: { name: String }) {} }",
        "annotation Bad { constructor(value: Array<Symbol>) {} }",
        "annotation Bad { constructor(value: [Int, Symbol]) {} }",
        "enum Result<T> { Ok(value: T) }\nannotation Bad { constructor(value: Result<Int>) {} }",
        "type BadType = Symbol\nannotation Bad { constructor(value: BadType) {} }",
        "type BadType = String | Symbol\nannotation Bad { constructor(value: BadType) {} }",
        "annotation Bad { constructor(value) {} }",
        "annotation Bad { constructor(value: Int = getDefault()) {} }",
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
annotation A { constructor(value: Int) {} }
@A(runtime)
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(getValue())
class C {}
"#,
        r#"
class User {}
annotation A { constructor(value: Int) {} }
@A(new User())
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(Promise.resolve(1))
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(() => 1)
class C {}
"#,
        r#"
let runtime = createValue()
annotation A { constructor(value: Int) {} }
@A(runtime.value)
class C {}
"#,
        r#"
let runtime = 1
annotation A { constructor(value: Int[]) {} }
@A([1, runtime])
class C {}
"#,
        r#"
let runtime = 1
annotation Nested { constructor(value: Int) {} }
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
  constructor(value: Int) {}
}

annotation Calculated {
  constructor(
    arithmetic: Int,
    comparison: Boolean,
    logical: Boolean,
    bitwise: Int,
    concatenated: String,
    templated: String,
    conditional: Int,
    indexed: String,
    convertedInt: Int,
    convertedString: String,
    convertedBoolean: Boolean,
    convertedInt: Int,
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
  Int("42"),
  String(42),
  Boolean(0),
  Int("123"),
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
annotation A { constructor(value: Int) {} }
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
annotation A { constructor(value: Int[]) {} }
@A([1, "two"])
class C {}
"#,
        r#"
annotation A { constructor(value: [String, Int]) {} }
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
annotation A { constructor(value: Int) {} }
@A([1, 2][2])
class C {}
"#,
        r#"
annotation A { constructor(value: String) {} }
@A("abc"[3])
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(1 / 0)
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(1 % 0)
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(1 + missingValue)
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(Int("not a number"))
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(Int(1.5))
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(1e308 * 1e308)
class C {}
"#,
        r#"
annotation A { constructor(value: Int) {} }
@A(2 ** -1)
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
  TypeDeclaration,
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
macro TypeAliasTarget(target: TypeDeclaration): void {}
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
        "type ClassDeclaration = Int\nmacro M(target: ClassDeclaration): void {}",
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
        "macro Wrong(target: Int): void {}",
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
        "macro Wrong(target: ClassDeclaration): Int { return 1 }",
        "macro Wrong(target: ClassDeclaration): String { return \"value\" }",
        "macro Wrong(target: ClassDeclaration): Promise<ClassDeclaration> { return target }",
        "macro Wrong(target: ClassDeclaration): unknown { return target }",
        "macro Wrong(target: ClassDeclaration): never { return target }",
        "macro Wrong(target: ClassDeclaration): Array<Int> { return [] }",
        "import type { ClassDeclaration } from \"std/ast\"\nmacro Wrong(target: ClassDeclaration) { return 1 }",
        "class User {}\nmacro Wrong(target: ClassDeclaration): User { return target }",
        "macro Wrong<T extends Int>(target: ClassDeclaration): T { return target }",
    ] {
        assert_diagnostic_code(source, "macro-return-type");
    }
}

#[test]
fn infers_macro_results_and_expands_nodes_sequences_and_void() {
    let source = r#"
import type { ClassDeclaration as Target } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
macro Keep<T extends Target>(node: T) { const copy = node; return quote { ${copy} } }
macro Add(node: Target) { return [node, ClassDeclaration.create(Identifier.create("Extra"), [])] }
macro Drop(node: Target) { return [] }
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
import type { ClassMethodDeclaration as Method, InterfaceMethodDeclaration, Parameter } from "std/ast"
macro Rewrite<T extends Method>(member: T) { return quote { renamed(): Int { return 1 } } }
macro RenameSignature(member: InterfaceMethodDeclaration) { return quote { signature(): String } }
macro RenameParameter(parameter: Parameter) { return quote { amount: Int } }
class Example { @Rewrite original(): Int { return 0 } }
interface Contract { @RenameSignature original(): String }
function read(example: Example): Int { return example.renamed() }
function sign(contract: Contract): String { return contract.signature() }
function consume(@RenameParameter input: Int): Int { return amount }
"#;
    let diagnostics = check(source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn treats_expression_shaped_quotes_as_statements_in_macro_sequences() {
    let source = r#"
import type { FunctionDeclaration } from "std/ast"
import { Console } from "std/process"

macro AddStatements(node: FunctionDeclaration) {
    return [
        quote {
            function generated() {}
        },
        quote {
            Console.info("generated")
        }
    ]
}

macro ReplaceWithStatement(node: FunctionDeclaration) {
    return quote {
        Console.info("replaced")
    }
}

@AddStatements
function original() {}

@ReplaceWithStatement
function replaced() {}
"#;
    let diagnostics = check(source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    let expanded = tsp::expand(source).unwrap();
    let expression_statements = expanded
        .statements
        .iter()
        .filter(|statement| {
            matches!(
                &statement.kind,
                StatementKind::Expression(expression)
                    if matches!(expression.expression.kind, ExpressionKind::Call { .. })
            )
        })
        .count();
    assert_eq!(expression_statements, 2, "{:#?}", expanded.statements);
    assert!(expanded.statements.iter().any(|statement| matches!(
        &statement.kind,
        StatementKind::Function(function) if function.name.name == "generated"
    )));
}

#[test]
fn keeps_expression_quotes_in_macro_variable_initializers() {
    let source = r#"
macro Build(node: Statement) {
    const expression = quote {
        Console.info("initializer")
    }
    return quote { ${expression} }
}
"#;
    let file = parse_ok(source);
    let StatementKind::Macro(declaration) = &file.statements[0].kind else {
        panic!("expected a macro declaration");
    };
    let StatementKind::Variable(binding) = &declaration.body.statements[0].kind else {
        panic!("expected a variable declaration");
    };
    let Some(initializer) = binding.declarations[0].initializer.as_ref() else {
        panic!("expected an initializer");
    };
    let ExpressionKind::Quote(quote) = &initializer.kind else {
        panic!("expected a quote expression");
    };
    assert_eq!(quote.category, QuoteCategory::Generic);
    assert!(matches!(
        quote.body.node.as_deref(),
        Some(QuoteNode::Expression(_))
    ));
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
    parse_ok("annotation Fine { constructor(public readonly value: Int) {} }");
    parse_ok("annotation Fine { constructor(readonly value: Int) {} }");
    assert!(
        parse("annotation Broken { constructor(public static value: Int) {} }").is_err(),
        "static parameter modifiers must be rejected"
    );
}

#[test]
fn parses_async_macro_declarations_and_exports() {
    let source = r#"
async macro Direct(node: ClassDeclaration): Promise<ClassDeclaration> { return node }
export async macro Exported(node: ClassDeclaration): Promise<ClassDeclaration> { return node }
export default async macro Default(node: ClassDeclaration): Promise<ClassDeclaration> { return node }
namespace Runtime { export async macro Nested(node: ClassDeclaration): Promise<ClassDeclaration> { return node } }
async macro Inferred(node: ClassDeclaration) { return node }
macro Sync(node: ClassDeclaration): ClassDeclaration { return node }
"#;
    let file = parse_ok(source);
    let StatementKind::Macro(direct) = &file.statements[0].kind else {
        panic!("expected direct async macro declaration");
    };
    assert!(direct.is_async);
    let StatementKind::Export(exported) = &file.statements[1].kind else {
        panic!("expected exported async macro declaration");
    };
    let ExportKind::Declaration(exported) = &exported.kind else {
        panic!("expected exported declaration");
    };
    let StatementKind::Macro(exported) = &exported.kind else {
        panic!("expected exported async macro");
    };
    assert!(exported.is_async);
    let StatementKind::Export(default) = &file.statements[2].kind else {
        panic!("expected default exported async macro declaration");
    };
    let ExportKind::DefaultDeclaration(default) = &default.kind else {
        panic!("expected default declaration");
    };
    let StatementKind::Macro(default) = &default.kind else {
        panic!("expected default exported async macro");
    };
    assert!(default.is_async);
    let StatementKind::Namespace(namespace) = &file.statements[3].kind else {
        panic!("expected namespace declaration");
    };
    let StatementKind::Export(nested) = &namespace.body[0].kind else {
        panic!("expected exported nested async macro");
    };
    let ExportKind::Declaration(nested) = &nested.kind else {
        panic!("expected nested declaration");
    };
    let StatementKind::Macro(nested) = &nested.kind else {
        panic!("expected nested async macro");
    };
    assert!(nested.is_async);
    let StatementKind::Macro(inferred) = &file.statements[4].kind else {
        panic!("expected inferred async macro declaration");
    };
    assert!(inferred.is_async);
    let StatementKind::Macro(sync) = &file.statements[5].kind else {
        panic!("expected sync macro declaration");
    };
    assert!(!sync.is_async);

    let ambient = tsp::parse_for_path(
        "export async macro Declared(node: ClassDeclaration): Promise<ClassDeclaration>",
        "macros.d.tsp",
    )
    .expect("expected ambient async macro declaration to parse");
    let StatementKind::Export(exported) = &ambient.statements[0].kind else {
        panic!("expected exported ambient async macro");
    };
    let ExportKind::Declaration(declared) = &exported.kind else {
        panic!("expected ambient declaration");
    };
    let StatementKind::Macro(declared) = &declared.kind else {
        panic!("expected ambient async macro");
    };
    assert!(declared.is_async);
}

#[test]
fn validates_async_macro_bodies_and_returns() {
    let valid = r#"
import { Error } from "std"
import type { Promise } from "std/async"
import type { Disposable, Nullable } from "std/types"
import type { ClassDeclaration as Target } from "std/ast"
async macro AwaitNode(node: Target): Promise<Target> { const copy = await node; return copy }
async macro AwaitResource(node: Target): Promise<void> { await using item: Nullable<Disposable<Promise<void, Error>>> = null }
async macro Inferred(node: Target) { return node }
"#;
    let diagnostics = check(valid).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");

    let sync_await = "import type { ClassDeclaration as Target } from \"std/ast\"\nmacro Blocked(node: Target): Target { const copy = await node; return copy }";
    let diagnostics = check(sync_await).diagnostics;
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.diagnostic.message.contains("is only allowed")),
        "expected synchronous macro await to be rejected, got {diagnostics:?}"
    );

    let sync_await_using = r#"
import { Error } from "std"
import type { Promise } from "std/async"
import type { Disposable, Nullable } from "std/types"
import type { ClassDeclaration as Target } from "std/ast"
macro Blocked(node: Target): void { await using item: Nullable<Disposable<Promise<void, Error>>> = null }
"#;
    let diagnostics = check(sync_await_using).diagnostics;
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.diagnostic.message.contains("is only allowed")),
        "expected synchronous macro await using to be rejected, got {diagnostics:?}"
    );

    assert_diagnostic_code(
        "import type { ClassDeclaration as Target } from \"std/ast\"\nasync macro Bad(node: Target): Promise<Int> { return node }",
        "macro-return-type",
    );
}

#[test]
fn async_macros_expose_is_async_and_source_at_macro_runtime() {
    let source = r#"
import type { MacroDeclaration, ClassDeclaration } from "std/ast"
macro EnableAsync(target: MacroDeclaration) {
    target.isAsync = true
    if (target.isAsync) {
        return quote { class WriteDetected {} }
    }
    return quote { class WriteFailed {} }
}
macro Inspect(target: MacroDeclaration) {
    if (target.isAsync && target.toString() === "async macro Marked(node: ClassDeclaration): Promise<ClassDeclaration> { return node; }") {
        return quote { class AsyncDetected {} }
    }
    return quote { class SyncDetected {} }
}
@Inspect
async macro Marked(node: ClassDeclaration): Promise<ClassDeclaration> { return node }
@EnableAsync
macro Enabled(node: ClassDeclaration): ClassDeclaration { return node }
"#;
    let expanded = tsp::expand(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected async macro source to expand, got {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
    let class_names: Vec<_> = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(class_names, ["AsyncDetected", "WriteDetected"]);
}

#[test]
fn void_macro_retains_target_and_applies_in_place_mutations() {
    let source = r#"
import type { ClassDeclaration as Target } from "std/ast"
macro Rename(node: Target): void { node.setName("Renamed") }
macro Check(node: Target): Target {
  if (node.getName() === "Renamed") { return quote { class SawRenamed {} } }
  return quote { class Missed {} }
}
@Rename
@Check
class Subject {}
"#;
    let expanded = tsp::expand(source).expect("void macro should retain and mutate the target");
    let classes: Vec<_> = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(classes, ["SawRenamed"]);
}

#[test]
fn empty_array_removes_target_and_skips_follow_up_macros() {
    let source = r#"
import type { ClassDeclaration as Target } from "std/ast"
macro Drop(node: Target) { return [] }
macro Late(node: Target) { return quote { class ShouldNotAppear {} } }
@Drop
@Late
class Removed {}
"#;
    let expanded = tsp::expand(source).expect("dropped target should expand");
    let classes: Vec<_> = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect();
    assert!(classes.is_empty(), "{classes:?}");
}

#[test]
fn multi_node_expansion_with_follow_up_macro_is_rejected() {
    let source = r#"
import type { ClassDeclaration as Target } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
macro Two(node: Target) { return [node, ClassDeclaration.create(Identifier.create("Extra"), [])] }
macro Pass(node: Target) { return node }
@Two
@Pass
class Multi {}
"#;
    let diagnostics = tsp::expand(source).expect_err("multi-node pipeline must fail");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("macro-expansion")),
        "{diagnostics:#?}"
    );
}

#[test]
fn async_macros_await_and_reject_promises() {
    let valid = r#"
import type { ClassDeclaration as Target } from "std/ast"
async macro Resolve(node: Target): Promise<Target> {
  const copy = await Promise.resolve(node)
  return Promise.resolve(copy)
}
@Resolve
class Subject {}
"#;
    let expanded = tsp::expand(valid).expect("async macro should resolve");
    assert!(expanded.statements.iter().any(|statement| matches!(&statement.kind, StatementKind::Class(class) if class.name.name == "Subject")));
    let rejected = r#"
import type { ClassDeclaration as Target } from "std/ast"
import type { Promise } from "std/async"
async macro Reject(node: Target): Promise<Target> {
  return Promise.reject(new Error("boom"))
}
@Reject
class Subject {}
"#;
    let diagnostics = tsp::expand(rejected).expect_err("rejected promise must fail expansion");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("boom")),
        "{diagnostics:#?}"
    );
}

#[test]
fn config_parameters_of_node_type_receive_ast_without_evaluation() {
    let source = r#"
import type { ClassDeclaration, Node } from "std/ast"
macro Alias(node: ClassDeclaration, source: Node): ClassDeclaration {
  if (source.toString() === "Other") { return quote { class NodePassed {} } }
  return quote { class ConstantPassed {} }
}
class Other {}
@Alias(Other)
class Original {}
"#;
    let expanded = tsp::expand(source).expect("node config parameter should receive AST");
    let classes: Vec<_> = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(classes, ["Other", "NodePassed"]);
}

#[test]
fn expands_spread_statement_interpolations_after_asi_line_breaks() {
    let source = r#"
import type { ExpressionStatement, FunctionDeclaration } from "std/ast"
import { Identifier, StringLiteral } from "std/ast"
import { Console } from "std/process"

macro GenerateStatements(target: FunctionDeclaration) {
  const id = Identifier.create("value")
  const statements: ExpressionStatement[] = []
  for (let i: Int = 0; i < 10; i++) {
    const statement: ExpressionStatement = quote {
      Console.info(${StringLiteral.create(String(i))})
    }
    statements.push(statement)
  }
  return quote {
    export function generated() {
      const ${id} = '11'
      ${...statements}
      if (true) {
        ${...statements}
      }
      for (let i = 0; i < 1; i++) {
        ${...statements}
      }
    }
  }
}

@GenerateStatements
export function original() {
  Console.info("original")
}
"#;
    let diagnostics = check(source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");

    let expanded = tsp::expand(source).expect("expected ASI-separated spread statements to expand");
    let generated = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Function(function) if function.name.name == "generated" => {
                Some(function)
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration) => match &declaration.kind {
                    StatementKind::Function(function) if function.name.name == "generated" => {
                        Some(function)
                    }
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .expect("expected the generated function");

    assert_eq!(generated.body.statements.len(), 13);
    assert!(matches!(
        &generated.body.statements[0].kind,
        StatementKind::Variable(variable)
            if variable.declarations.iter().any(|declaration| matches!(
                &declaration.pattern,
                BindingPattern::Identifier(identifier) if identifier.name == "value"
            ))
    ));
    for (index, statement) in generated.body.statements[1..11].iter().enumerate() {
        let StatementKind::Expression(expression) = &statement.kind else {
            panic!("expected expression statement at {index}: {statement:#?}");
        };
        let ExpressionKind::Call {
            callee, arguments, ..
        } = &expression.expression.kind
        else {
            panic!("expected call expression at {index}: {expression:#?}");
        };
        assert!(matches!(
            &callee.kind,
            ExpressionKind::Member { property, .. } if property.name == "info"
        ));
        assert_eq!(arguments.len(), 1);
        assert!(matches!(
            &arguments[0],
            CallArgument::Expression(Expression {
                kind: ExpressionKind::StringLiteral(value),
                ..
            }) if value.value == index.to_string()
        ));
    }
    let StatementKind::If(branch) = &generated.body.statements[11].kind else {
        panic!("expected an if statement");
    };
    let StatementKind::Block(block) = &branch.then_branch.kind else {
        panic!("expected an if block");
    };
    assert_eq!(block.statements.len(), 10);
    let StatementKind::For(loop_statement) = &generated.body.statements[12].kind else {
        panic!("expected a for statement");
    };
    let StatementKind::Block(block) = &loop_statement.body.kind else {
        panic!("expected a for block");
    };
    assert_eq!(block.statements.len(), 10);
}

#[test]
fn rejects_spread_quote_interpolation_in_non_list_positions() {
    for source in [
        r#"
const items = []
const x = quote { const value = ${...items} }
"#,
        r#"
const items = []
const x = quote { const value =
  ${...items} }
"#,
        r#"
const items = []
const x = quote { function run() { return ${...items} } }
"#,
        r#"
const items = []
const x = quote { function run() { return
  ${...items} } }
"#,
        r#"
const items = []
const x = quote { foo(${...items} + 1) }
"#,
        r#"
const items = []
const x = quote { const value = foo + ${...items} }
"#,
    ] {
        parse_error_contains(
            source,
            "a spread quote interpolation is only allowed in a node list position",
        );
    }
}
