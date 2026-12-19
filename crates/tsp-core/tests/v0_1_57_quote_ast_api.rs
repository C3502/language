use tsp::ast::*;
use tsp::{expand, parse_syntax};

fn variable_initializer<'a>(source_file: &'a SourceFile, name: &str) -> &'a Expression {
    source_file
        .statements
        .iter()
        .find_map(|statement| {
            let StatementKind::Variable(variable) = &statement.kind else {
                return None;
            };
            variable.declarations.iter().find_map(|declaration| {
                let BindingPattern::Identifier(identifier) = &declaration.pattern else {
                    return None;
                };
                (identifier.name == name)
                    .then_some(declaration.initializer.as_ref())
                    .flatten()
            })
        })
        .unwrap_or_else(|| panic!("expected a variable initializer named `{name}`"))
}

fn quote_in_expression(expression: &Expression) -> Option<&QuoteExpression> {
    match &expression.kind {
        ExpressionKind::Quote(quote) => Some(quote),
        ExpressionKind::Parenthesized(inner) => quote_in_expression(inner),
        ExpressionKind::As { expression, .. } => quote_in_expression(expression),
        ExpressionKind::Conditional {
            when_true,
            when_false,
            ..
        } => quote_in_expression(when_true).or_else(|| quote_in_expression(when_false)),
        _ => None,
    }
}

fn variable_quote<'a>(source_file: &'a SourceFile, name: &str) -> &'a QuoteExpression {
    quote_in_expression(variable_initializer(source_file, name))
        .unwrap_or_else(|| panic!("expected a quote in variable `{name}`"))
}

fn function<'a>(source_file: &'a SourceFile, name: &str) -> &'a FunctionDeclaration {
    source_file
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Function(function) if function.name.name == name => Some(function),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected a function named `{name}`"))
}

fn function_return_quote<'a>(source_file: &'a SourceFile, name: &str) -> &'a QuoteExpression {
    function(source_file, name)
        .body
        .statements
        .iter()
        .find_map(|statement| {
            let StatementKind::Return(return_statement) = &statement.kind else {
                return None;
            };
            output_quote(return_statement.argument.as_ref()?)
        })
        .unwrap_or_else(|| panic!("expected a quote returned by `{name}`"))
}

fn output_quote(expression: &Expression) -> Option<&QuoteExpression> {
    match &expression.kind {
        ExpressionKind::Quote(quote) => Some(quote),
        ExpressionKind::Parenthesized(inner)
        | ExpressionKind::As {
            expression: inner, ..
        } => output_quote(inner),
        ExpressionKind::Arrow(arrow) => match &arrow.body {
            ArrowFunctionBody::Expression(expression) => output_quote(expression),
            ArrowFunctionBody::Block(_) => None,
        },
        _ => None,
    }
}

#[test]
fn defers_quote_interpolation_value_checks_until_macro_execution() {
    parse_syntax(
        r#"
import type { ClassDeclaration } from "std/ast"

const parsed: ClassDeclaration = quote {
  class ${"User"} {}
}
"#,
    )
    .expect("literal interpolation values must be accepted by the parser");

    let expanded = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { Identifier } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration {
  const name = Identifier.create("User")
  const declaration: ClassDeclaration = quote {
    class ${name} {}
  }
  return declaration
}

@Generate
class Original {}
"#,
    )
    .expect("factory-created identifiers must interpolate into identifier positions");
    assert!(expanded.statements.iter().any(|statement| matches!(
        &statement.kind,
        StatementKind::Class(class) if class.name.name == "User"
    )));

    let diagnostics = expand(
        r#"
import type { ClassDeclaration } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration {
  const declaration: ClassDeclaration = quote {
    class ${"User"} {}
  }
  return declaration
}

@Generate
class Original {}
"#,
    )
    .expect_err("non-node interpolation values must fail during macro execution");
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.code.as_deref() == Some("macro-quote-interpolation")
            && diagnostic.message.contains("identifier interpolation")
    }));
}

#[test]
fn infers_quote_categories_from_typed_syntactic_contexts() {
    let source_file = parse_syntax(
        r#"
import type { ClassDeclaration, TypeNode } from "std/ast"

function returnsClass(): ClassDeclaration {
  return quote { class Returned {} }
}

function returnsType(): TypeNode {
  return quote { Array<String> }
}

function withDefault(
  value: ClassDeclaration = quote { class Defaulted {} },
): void {}

const casted = (quote { class Casted {} }) as ClassDeclaration
const conditional = (flag ? quote { class Left {} } : quote { class Right {} }) as ClassDeclaration
const typedConditional: ClassDeclaration = flag
  ? quote { class TypedLeft {} }
  : quote { class TypedRight {} }
const generic = quote { class Generic {} }
const arrow = (): ClassDeclaration => quote { class ArrowReturned {} }

class Holder {
  value: ClassDeclaration = quote { class FieldValue {} }

  make(): ClassDeclaration {
    return quote { class MethodReturned {} }
  }
}
"#,
    )
    .expect("typed quote contexts must parse");

    assert_eq!(
        function_return_quote(&source_file, "returnsClass").category,
        QuoteCategory::ClassDeclaration
    );
    assert_eq!(
        function_return_quote(&source_file, "returnsType").category,
        QuoteCategory::TypeNode
    );
    let default_value = function(&source_file, "withDefault").parameters[0]
        .default_value
        .as_ref()
        .expect("expected a default parameter value");
    assert_eq!(
        quote_in_expression(default_value)
            .expect("expected a quote default value")
            .category,
        QuoteCategory::ClassDeclaration
    );
    assert_eq!(
        variable_quote(&source_file, "casted").category,
        QuoteCategory::ClassDeclaration
    );
    let conditional = variable_quote(&source_file, "conditional");
    assert_eq!(conditional.category, QuoteCategory::ClassDeclaration);
    let conditional_initializer = variable_initializer(&source_file, "typedConditional");
    let ExpressionKind::Conditional {
        when_true,
        when_false,
        ..
    } = &conditional_initializer.kind
    else {
        panic!("expected a typed conditional initializer");
    };
    assert_eq!(
        quote_in_expression(when_true)
            .expect("expected a quote in the true branch")
            .category,
        QuoteCategory::ClassDeclaration
    );
    assert_eq!(
        quote_in_expression(when_false)
            .expect("expected a quote in the false branch")
            .category,
        QuoteCategory::ClassDeclaration
    );
    assert_eq!(
        variable_quote(&source_file, "generic").category,
        QuoteCategory::Generic
    );
    let arrow_initializer = variable_initializer(&source_file, "arrow");
    assert_eq!(
        output_quote(arrow_initializer)
            .expect("expected an arrow-body quote")
            .category,
        QuoteCategory::ClassDeclaration
    );

    let holder = source_file
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == "Holder" => Some(class),
            _ => None,
        })
        .expect("expected the Holder class");
    let ClassMemberKind::Field(field) = &holder.members[0].kind else {
        panic!("expected a class field");
    };
    assert_eq!(
        quote_in_expression(
            field
                .initializer
                .as_ref()
                .expect("expected a field initializer")
        )
        .expect("expected a field quote")
        .category,
        QuoteCategory::ClassDeclaration
    );
    let ClassMemberKind::Method(method) = &holder.members[1].kind else {
        panic!("expected a class method");
    };
    let StatementKind::Return(return_statement) = &method.body.statements[0].kind else {
        panic!("expected a method return");
    };
    assert_eq!(
        output_quote(
            return_statement
                .argument
                .as_ref()
                .expect("expected a returned quote")
        )
        .expect("expected a method-return quote")
        .category,
        QuoteCategory::ClassDeclaration
    );
}

#[test]
fn supports_nested_quotes_as_compile_time_expressions() {
    let expanded = expand(
        r#"
import type {
  ClassDeclaration,
  Expression,
  TypeNode,
} from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration {
  const nestedExpression: Expression = quote {
    ${quote { 2 }}
  }
  const nestedType: TypeNode = quote {
    ${quote { Array<String> }}
  }
  const nestedLiteralType: TypeNode = quote {
    ${quote { "literal" }}
  }
  const declaration: ClassDeclaration = quote {
    class Generated {
      value: ${nestedType} = ${nestedExpression}
      literal: ${nestedLiteralType} = "literal"
    }
  }
  return declaration
}

@Generate
class Original {}
"#,
    )
    .expect("nested quotes must evaluate as compile-time expressions");

    let generated = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == "Generated" => Some(class),
            _ => None,
        })
        .expect("expected the generated class");
    let ClassMemberKind::Field(field) = &generated.members[0].kind else {
        panic!("expected a generated field");
    };
    assert!(matches!(
        field.type_node.as_ref().map(|type_node| &type_node.kind),
        Some(TypeNodeKind::Named { name, arguments })
            if name.name == "Array"
                && matches!(
                    arguments.first().map(|argument| &argument.kind),
                    Some(TypeNodeKind::Named { name, .. }) if name.name == "String"
                )
    ));
    assert!(matches!(
        field.initializer.as_ref().map(|expression| &expression.kind),
        Some(ExpressionKind::IntLiteral(value)) if value == "2"
    ));
    let ClassMemberKind::Field(literal_field) = &generated.members[1].kind else {
        panic!("expected a generated literal field");
    };
    assert!(matches!(
        literal_field
            .type_node
            .as_ref()
            .map(|type_node| &type_node.kind),
        Some(TypeNodeKind::Literal(TypeLiteral::String(value))) if value.value == "literal"
    ));
}

#[test]
fn rejects_api_values_as_macro_targets() {
    for api_type in [
        "MacroContext",
        "TypeChecker",
        "Diagnostic",
        "SyntaxKind",
        "Type",
    ] {
        let source = format!(
            r#"
import type {{ ClassDeclaration, {api_type} }} from "std/ast"

macro Invalid(target: {api_type}): ClassDeclaration {{
  return quote {{ class Generated {{}} }}
}}
"#
        );
        let diagnostics = expand(&source).expect_err("API values must not be valid macro targets");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| { diagnostic.code.as_deref() == Some("macro-target-type") }),
            "expected `{api_type}` to be rejected as a macro target, got {diagnostics:?}"
        );
    }
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn quotes_method_declarations_and_has_no_phantom_method_factory() {
    let expanded = expand(
        r#"
import type { ClassDeclaration, MethodDeclaration } from "std/ast"

macro AddGreeting(target: ClassDeclaration): ClassDeclaration {
  const method: MethodDeclaration = quote {
    greet(name: String): String {
      return name
    }
  }
  const declaration: ClassDeclaration = quote {
    class Greeting {
      ${method}
    }
  }
  return declaration
}

@AddGreeting
class Original {}
"#,
    )
    .expect("method declarations must be quotable inside class-member positions");
    let generated = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == "Greeting" => Some(class),
            _ => None,
        })
        .expect("expected the generated class");
    assert!(matches!(
        &generated.members[0].kind,
        ClassMemberKind::Method(method)
            if method.name.as_identifier().is_some_and(|name| name.name == "greet")
    ));

    parse_syntax(
        r#"
import {
  Annotation,
  ArrowFunctionExpression,
  BlockStatement,
  CallExpression,
  ClassDeclaration,
  EnumDeclaration,
  ExportDeclaration,
  FunctionDeclaration,
  Identifier,
  ImportDeclaration,
  InterfaceDeclaration,
  NamespaceDeclaration,
  ReturnStatement,
  TypeAliasDeclaration,
  TypeReference,
  parseAst,
  useMacroContext,
} from "std/ast"
"#,
    )
    .expect("every public std/ast factory must be importable");
    let result = tsp::check(r#"import { MethodDeclaration } from "std/ast""#);
    assert!(
        result.diagnostics.iter().any(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("unknown-std-export")
        }),
        "std/ast must not export a factory that the macro implementation does not provide"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn quotes_class_members_parameters_interface_members_and_source_files() {
    let expanded = expand(
        r#"
import type {
  ClassConstructorDeclaration,
  ClassDeclaration,
  ClassFieldDeclaration,
  ClassGetterDeclaration,
  ClassSetterDeclaration,
  InterfaceMember,
  InterfaceMethodDeclaration,
  MethodDeclaration,
  Parameter,
  SourceFile,
} from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const field: ClassFieldDeclaration = quote {
    fieldValue: Int
  }
  const getter: ClassGetterDeclaration = quote {
    get current(): Int {
      return 1
    }
  }
  const setter: ClassSetterDeclaration = quote {
    set current(next: Int) {}
  }
  const constructor: ClassConstructorDeclaration = quote {
    constructor(seed: Int) {}
  }
  const parameter: Parameter = quote {
    input: Int
  }
  const method: MethodDeclaration = quote {
    use(${parameter}): Int {
      return 1
    }
  }
  const source: SourceFile = quote {
    class First {}
    class Second {}
  }
  const statementCount: Int = source.statementCount
  const declaration: ClassDeclaration = quote {
    class Generated {
      ${field}
      ${getter}
      ${setter}
      ${constructor}
      ${method}
    }
  }
  return declaration
}

macro AddInterfaceMember(_target: InterfaceMember): InterfaceMember {
  const member: InterfaceMethodDeclaration = quote {
    run(input: Int): String
  }
  return quote {
    ${member}
  }
}

@Generate
class Original {}

interface OriginalInterface {
  @AddInterfaceMember
  existing(): void
}
"#,
    )
    .expect("quote categories for members, parameters, and source files must expand");

    let generated = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == "Generated" => Some(class),
            _ => None,
        })
        .expect("expected the generated class");
    assert!(matches!(
        &generated.members[0].kind,
        ClassMemberKind::Field(field)
            if field.name.as_identifier().is_some_and(|name| name.name == "fieldValue")
    ));
    assert!(matches!(
        &generated.members[1].kind,
        ClassMemberKind::Getter(accessor)
            if accessor.name.as_identifier().is_some_and(|name| name.name == "current")
    ));
    assert!(matches!(
        &generated.members[2].kind,
        ClassMemberKind::Setter(accessor)
            if accessor.name.as_identifier().is_some_and(|name| name.name == "current")
    ));
    assert!(matches!(
        &generated.members[3].kind,
        ClassMemberKind::Constructor(_)
    ));
    let ClassMemberKind::Method(method) = &generated.members[4].kind else {
        panic!("expected the quoted method");
    };
    assert!(method
        .name
        .as_identifier()
        .is_some_and(|name| name.name == "use"));
    assert_eq!(method.parameters.len(), 1);
    assert!(method.parameters[0]
        .pattern
        .as_identifier()
        .is_some_and(|identifier| identifier.name.starts_with("input")));

    let interface = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Interface(interface) if interface.name.name == "OriginalInterface" => {
                Some(interface)
            }
            _ => None,
        })
        .expect("expected the generated interface");
    assert_eq!(interface.members.len(), 1);
    assert!(matches!(
        &interface.members[0].kind,
        InterfaceMemberKind::Method(method)
            if method.name.as_identifier().is_some_and(|name| name.name == "run")
    ));
}

#[test]
fn preserves_annotations_declared_around_member_interpolations() {
    let expanded = expand(
        r#"
import type {
  ClassDeclaration,
  ClassFieldDeclaration,
  InterfaceMember,
  InterfaceMethodDeclaration,
} from "std/ast"

annotation Marker {}

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const field: ClassFieldDeclaration = quote {
    value: Int
  }
  return quote {
    class Generated {
      @Marker ${field}
    }
  }
}

macro AddInterfaceMember(_target: InterfaceMember): InterfaceMember {
  const member: InterfaceMethodDeclaration = quote {
    run(): void
  }
  return quote {
    @Marker ${member}
  }
}

@Generate
class Original {}

interface OriginalInterface {
  @AddInterfaceMember
  existing(): void
}
"#,
    )
    .expect("annotations around member interpolations must expand");

    let generated = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == "Generated" => Some(class),
            _ => None,
        })
        .expect("expected the generated class");
    assert!(generated.members[0].annotations.iter().any(|annotation| {
        annotation
            .name
            .segments
            .last()
            .is_some_and(|segment| segment.name == "Marker")
    }));

    let interface = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Interface(interface) if interface.name.name == "OriginalInterface" => {
                Some(interface)
            }
            _ => None,
        })
        .expect("expected the generated interface");
    assert!(interface.members[0].annotations.iter().any(|annotation| {
        annotation
            .name
            .segments
            .last()
            .is_some_and(|segment| segment.name == "Marker")
    }));
}
