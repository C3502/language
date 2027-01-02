//! Protocol-level regressions for all semantic coordinate spaces used by macros.

mod common;

use serde_json::{json, Value};
use tsp_lsp::{position::path_to_uri, LspServer};

use common::{
    completion_labels, definition, hover, initialize_with_options, line_of, notify, open,
    position_at, repo_stdlib, request, semantic_tokens, server_with_stdlib, tokens_on_line,
};

const MEMBER: &str = "getPlatformTarget";
const MEMBERS: &[&str] = &[
    "getArchitectureTarget",
    "getPlatformTarget",
    "getSourceFile",
    "getTypeChecker",
    "report",
];
const CONTEXT_HOVER: &str = "```tsp\n(method) MacroContext.getPlatformTarget(): PlatformTarget\n```\n\n---\n\nReturns the active compilation platform target.";

fn blocking_diagnostics(diagnostics: &[Value]) -> Vec<&Value> {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["severity"] != 4)
        .collect()
}

fn clean_open(server: &mut LspServer, uri: &str, text: &str) {
    let diagnostics = open(server, uri, text);
    let blocking = blocking_diagnostics(&diagnostics);
    assert!(blocking.is_empty(), "{uri}: {blocking:#?}");
}

fn range(text: &str, offset: usize, length: usize) -> Value {
    json!({ "start": position_at(text, offset), "end": position_at(text, offset + length) })
}

fn completion(server: &mut LspServer, uri: &str, text: &str, offset: usize) -> Value {
    request(
        server,
        3,
        "textDocument/completion",
        json!({
            "textDocument": { "uri": uri }, "position": position_at(text, offset),
        }),
    )
}

fn signature_help(server: &mut LspServer, uri: &str, text: &str, offset: usize) -> Value {
    let _ = open(server, uri, text);
    request(
        server,
        8,
        "textDocument/signatureHelp",
        json!({
            "textDocument": { "uri": uri },
            "position": position_at(text, offset),
        }),
    )
}

fn completion_at_cursor(server: &mut LspServer, uri: &str, source_with_cursor: &str) -> Value {
    let offset = source_with_cursor
        .find('‸')
        .expect("completion cursor marker");
    let text = source_with_cursor.replace('‸', "");
    let _ = open(server, uri, &text);
    completion(server, uri, &text, offset)
}

fn assert_context_member(server: &mut LspServer, uri: &str, text: &str, context: &str) {
    let offset = text.find(context).expect("use site") + context.find(MEMBER).expect("member");
    assert_eq!(
        completion_labels(server, uri, position_at(text, offset)),
        MEMBERS
    );
    assert_eq!(
        completion(server, uri, text, offset + 7)["items"],
        json!([{
            "label": MEMBER,
            "kind": 2,
            "detail": "getPlatformTarget(): PlatformTarget",
            "documentation": {
                "kind": "markdown",
                "value": "Returns the active compilation platform target.",
            },
            "textEdit": { "range": range(text, offset, 7), "newText": MEMBER },
        }])
    );
    let at = position_at(text, offset + 3);
    assert_eq!(
        hover(server, uri, at.clone()),
        json!({
            "contents": { "kind": "markdown", "value": CONTEXT_HOVER },
            "range": range(text, offset, MEMBER.len()),
        })
    );
    let ast_contract =
        std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).expect("stdlib ast contract");
    let member_line = line_of(&ast_contract, "getPlatformTarget(): PlatformTarget");
    assert_eq!(
        definition(server, uri, at),
        json!({
            "uri": path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false),
            "range": { "start": { "line": member_line, "character": 2 }, "end": { "line": member_line, "character": 19 } },
        })
    );
    let tokens = semantic_tokens(server, uri, text);
    let token = tokens_on_line(&tokens, line_of(text, context), MEMBER);
    assert_eq!(token.len(), 1, "{token:?}");
    assert_eq!(token[0].token_type, "method");
    assert_eq!(token[0].modifiers, ["defaultLibrary"]);
}

#[test]
fn invalid_macro_node_member_is_published_and_has_no_hover_or_definition() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/strict-node.tsp";
    let text = r#"import type { Node } from "std/ast"
macro invalid(fn: Node): void {
  const emoji = "😀"; fn.name
}
@invalid
function target(): void {}
"#;
    let offset = text.find("fn.name").unwrap() + "fn.".len();
    let diagnostics = open(&mut server, uri, text);
    let blocking = blocking_diagnostics(&diagnostics);
    let [diagnostic] = blocking.as_slice() else {
        panic!("{diagnostics:#?}")
    };
    assert_eq!(diagnostic["code"], "E3043");
    assert_eq!(diagnostic["severity"], 1);
    assert_eq!(diagnostic["range"], range(text, offset, "name".len()));
    let position = position_at(text, offset + 1);
    assert_eq!(hover(&mut server, uri, position.clone()), Value::Null);
    assert_eq!(definition(&mut server, uri, position), Value::Null);
}

#[test]
fn macro_context_accessor_outside_macro_body_is_diagnosed() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-context-outside.tsp";
    let text = r#"import { useMacroContext } from "std/ast"

export function outside(): void {
  useMacroContext()
}
"#;
    let diagnostics = open(&mut server, uri, text);
    let blocking = blocking_diagnostics(&diagnostics);
    let [diagnostic] = blocking.as_slice() else {
        panic!("{diagnostics:#?}")
    };
    assert_eq!(diagnostic["code"], "E3072");
    assert_eq!(diagnostic["severity"], 1);
    let offset = text.rfind("useMacroContext").unwrap();
    assert_eq!(
        diagnostic["range"],
        range(text, offset, "useMacroContext".len())
    );
}

#[test]
fn declared_node_and_function_members_hover_and_resolve_to_std_ast() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/valid-node.tsp";
    let text = r#"import type { Node, FunctionDeclaration } from "std/ast"
macro inspect(fn: Node): Node {
  const rendered = fn.toString()
  const position = fn.getSourcePosition()
  return fn
}
macro inspectFunction(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName()
  return fn
}
"#;
    clean_open(&mut server, uri, text);
    let ast = repo_stdlib().join("std/ast.d.tsp");
    let decl = std::fs::read_to_string(&ast).unwrap();
    for member in ["toString", "getSourcePosition", "getIdentifier"] {
        let offset = text.find(&format!("fn.{member}")).unwrap() + "fn.".len();
        let position = position_at(text, offset + 1);
        let tooltip = hover(&mut server, uri, position.clone());
        assert_eq!(tooltip["range"], range(text, offset, member.len()));
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(&format!(".{member}()")),
            "{tooltip}"
        );
        let target = definition(&mut server, uri, position);
        assert_eq!(target["uri"], path_to_uri(ast.to_str().unwrap(), false));
        let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
        assert!(
            decl.lines()
                .nth(line)
                .unwrap()
                .trim_start()
                .starts_with(&format!("{member}()")),
            "{target}"
        );
        if member == "getIdentifier" {
            let function_decl =
                line_of(&decl, "export interface FunctionDeclaration extends") as usize;
            assert!(
                line > function_decl,
                "must resolve the concrete declaration, not another identifier getter"
            );
        }
    }
}

#[test]
fn literal_factories_and_value_members_complete_and_resolve_to_std_ast() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/literals.tsp";
    let text = r#"import { IntLiteral, Node, StringLiteral } from "std/ast"
macro literals(node: Node): Node {
  const integer = IntLiteral.create(1)
  const text = StringLiteral.create("value")
  const current = integer.getValue()
  integer.setValue(2)
  const replacement = text.getValue()
  return node
}
"#;
    clean_open(&mut server, uri, text);
    for owner in ["IntLiteral.", "StringLiteral."] {
        let offset = text.find(owner).unwrap() + owner.len();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == "create"),
            "{owner}: {labels:?}"
        );
    }
    for context in ["integer.getValue", "integer.setValue", "text.getValue"] {
        let member = context.split_once('.').unwrap().1;
        let offset = text.find(context).unwrap() + context.find(member).unwrap();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == member),
            "{context}: {labels:?}"
        );
        let position = position_at(text, offset + 1);
        let tooltip = hover(&mut server, uri, position.clone());
        assert_eq!(tooltip["range"], range(text, offset, member.len()));
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(&format!(".{member}(")),
            "{tooltip}"
        );
        let target = definition(&mut server, uri, position);
        assert_eq!(
            target["uri"],
            path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false)
        );
        let declaration = std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).unwrap();
        let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
        assert!(
            declaration
                .lines()
                .nth(line)
                .unwrap()
                .trim_start()
                .starts_with(&format!("{member}(")),
            "{context}: {target}"
        );
    }
}

#[test]
fn type_node_factories_and_members_complete_and_resolve_to_std_ast() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/types.tsp";
    let text = r#"import { ArrayType, Identifier, Node, TypeReference, UnionType } from "std/ast"
macro types(node: Node): Node {
  const element = TypeReference.create(Identifier.create("Int"))
  const union = UnionType.create([element])
  const array = ArrayType.create(union)
  const current = array.getElementType()
  array.setElementType(current)
  const readonly = array.isReadonly
  return node
}
"#;
    clean_open(&mut server, uri, text);
    for owner in ["TypeReference.", "UnionType.", "ArrayType."] {
        let offset = text.find(owner).unwrap() + owner.len();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == "create"),
            "{owner}: {labels:?}"
        );
    }
    let field_offset = text.find("array.isReadonly").unwrap() + "array.".len();
    let labels = completion_labels(
        &mut server,
        uri,
        position_at(text, text.find("array.").unwrap() + "array.".len()),
    );
    assert!(labels.iter().any(|label| label == "getElementType"));
    assert!(labels.iter().any(|label| label == "setElementType"));
    assert!(labels.iter().any(|label| label == "isReadonly"));
    let tooltip = hover(&mut server, uri, position_at(text, field_offset + 1));
    assert_eq!(
        tooltip["range"],
        range(text, field_offset, "isReadonly".len())
    );
    assert!(
        tooltip["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("ArrayType.isReadonly"),
        "{tooltip}"
    );
    let declaration = std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).unwrap();
    for context in ["array.getElementType", "array.setElementType"] {
        let member = context.split_once('.').unwrap().1;
        let offset = text.find(context).unwrap() + "array.".len();
        let target = definition(&mut server, uri, position_at(text, offset + 1));
        assert_eq!(
            target["uri"],
            path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false)
        );
        let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
        assert!(
            declaration
                .lines()
                .nth(line)
                .unwrap()
                .trim_start()
                .starts_with(&format!("{member}(")),
            "{context}: {target}"
        );
    }
}

#[test]
fn expression_factories_and_members_complete_and_resolve_to_std_ast() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/expressions.tsp";
    let text = r#"import {
  BinaryExpression,
  BinaryOperator,
  CallExpression,
  Identifier,
  IntLiteral,
  MemberExpression,
  Node
} from "std/ast"
macro expressions(node: Node): Node {
  const operand = IntLiteral.create(1)
  const binary = BinaryExpression.create(operand, BinaryOperator.Equal, operand, true)
  const strict = binary.isStrict
  binary.setLeft(operand)
  const callee = CallExpression.create(
    MemberExpression.create(Identifier.create("Box"), Identifier.create("answer"))
  )
  return node
}
"#;
    clean_open(&mut server, uri, text);
    for owner in ["BinaryExpression.", "CallExpression.", "MemberExpression."] {
        let offset = text.find(owner).unwrap() + owner.len();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == "create"),
            "{owner}: {labels:?}"
        );
    }
    let member_offset = text.find("binary.isStrict").unwrap() + "binary.".len();
    let labels = completion_labels(&mut server, uri, position_at(text, member_offset));
    assert!(labels.iter().any(|label| label == "getLeft"));
    assert!(labels.iter().any(|label| label == "setLeft"));
    assert!(labels.iter().any(|label| label == "isStrict"));
    let tooltip = hover(&mut server, uri, position_at(text, member_offset + 1));
    assert_eq!(
        tooltip["range"],
        range(text, member_offset, "isStrict".len())
    );
    assert!(
        tooltip["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("BinaryExpression.isStrict"),
        "{tooltip}"
    );
    let declaration = std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).unwrap();
    let context = "binary.setLeft";
    let member = context.split_once('.').unwrap().1;
    let offset = text.find(context).unwrap() + "binary.".len();
    let target = definition(&mut server, uri, position_at(text, offset + 1));
    assert_eq!(
        target["uri"],
        path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false)
    );
    let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
    assert!(
        declaration
            .lines()
            .nth(line)
            .unwrap()
            .trim_start()
            .starts_with(&format!("{member}(")),
        "{context}: {target}"
    );
}

#[test]
fn statement_factories_and_members_complete_and_resolve_to_std_ast() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/statements.tsp";
    let text = r#"import {
  BlockStatement,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IfStatement,
  IntLiteral,
  Node,
  ReturnStatement,
  VariableKind,
  VariableStatement
} from "std/ast"
macro statements(fn: FunctionDeclaration): Node {
  const pattern = IdentifierPattern.create(Identifier.create("value"))
  const declaration = VariableStatement.create(
    VariableKind.Let,
    pattern,
    undefined,
    IntLiteral.create(1)
  )
  const initializer = declaration.getInitializer()
  declaration.setInitializer(IntLiteral.create(2))
  const branch = IfStatement.create(
    IntLiteral.create(1),
    BlockStatement.create([]),
    BlockStatement.create([])
  )
  const thenBranch = branch.getThenBranch()
  branch.setThenBranch(BlockStatement.create([]))
  const block = BlockStatement.create([declaration, branch])
  const statements = block.statements
  const returned = ReturnStatement.create(undefined)
  return block
}
"#;
    clean_open(&mut server, uri, text);

    for owner in [
        "BlockStatement.",
        "IfStatement.",
        "ReturnStatement.",
        "VariableStatement.",
    ] {
        let offset = text.find(owner).unwrap() + owner.len();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == "create"),
            "{owner}: {labels:?}"
        );
    }

    let declaration = std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).unwrap();
    let declaration_uri = path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false);
    for (context, member) in [
        ("declaration.getInitializer", "getInitializer"),
        ("declaration.setInitializer", "setInitializer"),
        ("branch.getThenBranch", "getThenBranch"),
        ("branch.setThenBranch", "setThenBranch"),
        ("block.statements", "statements"),
    ] {
        let offset = text.find(context).unwrap() + context.find(member).unwrap();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == member),
            "{context}: {labels:?}"
        );
        let position = position_at(text, offset + 1);
        let tooltip = hover(&mut server, uri, position.clone());
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(&format!(".{member}")),
            "{context}: {tooltip}"
        );
        let target = definition(&mut server, uri, position);
        assert_eq!(target["uri"], declaration_uri);
        let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
        let declaration_line = declaration
            .lines()
            .nth(line)
            .unwrap()
            .trim_start()
            .trim_start_matches("readonly ");
        let expected_prefix = if member.starts_with("get") || member.starts_with("set") {
            format!("{member}(")
        } else {
            format!("{member}:")
        };
        assert!(
            declaration_line.starts_with(&expected_prefix),
            "{context}: {target} resolved to {declaration_line:?}"
        );
    }
}

#[test]
fn pattern_factories_and_members_complete_and_resolve_to_std_ast() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/patterns.tsp";
    let text = r#"import {
  ArrayPattern,
  EnumPattern,
  Identifier,
  IdentifierPattern,
  Node,
  TypePattern,
  TypeReference,
  WildcardPattern
} from "std/ast"
macro patterns(node: Node): Node {
  const name = Identifier.create("item")
  const binding = IdentifierPattern.create(name)
  const array = ArrayPattern.create([binding, undefined], binding)
  const arrayElements = array.elements
  const rest = array.getRest()
  array.setRest(binding)
  const mutable = binding.isMutable
  const identifier = binding.getIdentifier()
  binding.setIdentifier(name)
  const type = TypeReference.create(Identifier.create("Int"))
  const typed = TypePattern.create(type, name)
  const typeNode = typed.getType()
  typed.setType(type)
  const typedIdentifier = typed.getIdentifier()
  typed.setIdentifier(name)
  const typedMutable = typed.isMutable
  const choice = EnumPattern.create(name, [WildcardPattern.create()], true)
  const expression = choice.getEnumExpression()
  choice.setEnumExpression(name)
  const tagged = choice.isTagged
  const arguments = choice.arguments
  return node
}
"#;
    clean_open(&mut server, uri, text);

    for owner in [
        "IdentifierPattern.",
        "ArrayPattern.",
        "TypePattern.",
        "EnumPattern.",
        "WildcardPattern.",
    ] {
        let offset = text.find(owner).unwrap() + owner.len();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == "create"),
            "{owner}: {labels:?}"
        );
    }

    let declaration = std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).unwrap();
    let declaration_uri = path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false);
    for (context, member) in [
        ("binding.isMutable", "isMutable"),
        ("binding.getIdentifier", "getIdentifier"),
        ("binding.setIdentifier", "setIdentifier"),
        ("array.elements", "elements"),
        ("array.getRest", "getRest"),
        ("array.setRest", "setRest"),
        ("typed.isMutable", "isMutable"),
        ("typed.getIdentifier", "getIdentifier"),
        ("typed.setIdentifier", "setIdentifier"),
        ("typed.getType", "getType"),
        ("typed.setType", "setType"),
        ("choice.isTagged", "isTagged"),
        ("choice.arguments", "arguments"),
        ("choice.getEnumExpression", "getEnumExpression"),
        ("choice.setEnumExpression", "setEnumExpression"),
    ] {
        let offset = text.find(context).unwrap() + context.find(member).unwrap();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == member),
            "{context}: {labels:?}"
        );
        let position = position_at(text, offset + 1);
        let tooltip = hover(&mut server, uri, position.clone());
        assert_eq!(tooltip["range"], range(text, offset, member.len()));
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(&format!(".{member}")),
            "{context}: {tooltip}"
        );
        let target = definition(&mut server, uri, position);
        assert_eq!(target["uri"], declaration_uri);
        let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
        let declaration_line = declaration
            .lines()
            .nth(line)
            .unwrap()
            .trim_start()
            .trim_start_matches("readonly ");
        let expected_prefix = if member.starts_with("get") || member.starts_with("set") {
            format!("{member}(")
        } else {
            format!("{member}:")
        };
        assert!(
            declaration_line.starts_with(&expected_prefix),
            "{context}: {target} resolved to {declaration_line:?}"
        );
    }
}

#[test]
fn wave8_parameter_annotation_and_expression_members_complete_and_resolve_to_std_ast() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/wave8-macro-nodes.tsp";
    let text = r#"import {
  Annotation,
  ArrayLiteral,
  ArrowFunctionExpression,
  AwaitExpression,
  BlockStatement,
  GeneratorFunctionExpression,
  Identifier,
  IdentifierPattern,
  ImportExpression,
  IntLiteral,
  Interpolation,
  MatchArm,
  MatchExpression,
  Node,
  Parameter,
  QuoteExpression,
  TemplateLiteral,
  TypeParameter,
  TypeReference,
  YieldExpression
} from "std/ast"
macro wave8(node: Node): Node {
  const id = Identifier.create("value")
  const ty = TypeReference.create(Identifier.create("Int"))
  const pattern = IdentifierPattern.create(id)
  const block = BlockStatement.create([])

  const annotationNode = Annotation.create(id, [IntLiteral.create(1)])
  annotationNode.setExpression(id)
  const annotationNodeExpression = annotationNode.getExpression()
  const annotationNodeArguments = annotationNode.arguments

  const interpolation = Interpolation.create(IntLiteral.create(1), false)
  interpolation.setExpression(IntLiteral.create(2))
  interpolation.isSpread = true
  const interpolationExpression = interpolation.getExpression()
  const interpolationSpread = interpolation.isSpread

  const parameter = Parameter.create(pattern, ty)
  parameter.setPattern(pattern)
  parameter.setType(ty)
  parameter.setDefaultValue(IntLiteral.create(0))
  parameter.setAccessModifier(undefined)
  const parameterPattern = parameter.getPattern()
  const parameterType = parameter.getType()
  const parameterDefault = parameter.getDefaultValue()
  const parameterAccess = parameter.getAccessModifier()
  const parameterOptional = parameter.isOptional
  const parameterRest = parameter.isRest
  const parameterReadonly = parameter.isReadonly
  const parameterAnnotations = parameter.annotations

  const typeParameter = TypeParameter.create(id)
  typeParameter.setIdentifier(id)
  typeParameter.setConstraint(ty)
  typeParameter.setDefault(ty)
  const typeIdentifier = typeParameter.getIdentifier()
  const constraint = typeParameter.getConstraint()
  const defaultType = typeParameter.getDefault()

  const elements = ArrayLiteral.create([IntLiteral.create(1), undefined])
  const arrayElements = elements.elements
  const template = TemplateLiteral.create(["", ""], [interpolation], id)
  template.setTag(id)
  const templateTag = template.getTag()
  const quasis = template.quasis
  const interpolations = template.interpolations

  const arrow = ArrowFunctionExpression.create([parameter], block, [typeParameter], true)
  arrow.isAsync = false
  arrow.setReturnType(ty)
  arrow.setBody(IntLiteral.create(42))
  const arrowReturnType = arrow.getReturnType()
  const arrowBody = arrow.getBody()
  const arrowParameters = arrow.parameters
  const arrowTypeParameters = arrow.typeParameters

  const generator = GeneratorFunctionExpression.create([parameter], block, [typeParameter], false)
  generator.isAsync = true
  generator.setReturnType(ty)
  generator.setBody(block)
  const generatorReturnType = generator.getReturnType()
  const generatorBody = generator.getBody()
  const generatorParameters = generator.parameters
  const generatorTypeParameters = generator.typeParameters

  const matchArm = MatchArm.create(pattern, block, undefined)
  matchArm.setPattern(pattern)
  matchArm.setGuard(IntLiteral.create(1))
  matchArm.setBody(IntLiteral.create(2))
  const armPattern = matchArm.getPattern()
  const armGuard = matchArm.getGuard()
  const armBody = matchArm.getBody()

  const matchExpression = MatchExpression.create(id, [matchArm])
  matchExpression.setSubject(id)
  const matchSubject = matchExpression.getSubject()
  const matchArms = matchExpression.arms

  const awaited = AwaitExpression.create(id)
  awaited.setExpression(id)
  const awaitedExpression = awaited.getExpression()

  const yielded = YieldExpression.create(ty, false)
  yielded.isDelegate = true
  yielded.setValue(undefined)
  const yieldedValue = yielded.getValue()
  const yieldedDelegate = yielded.isDelegate

  const imported = ImportExpression.create("std/ast")
  imported.setFrom("std")
  const importedFrom = imported.getFrom()

  const quoted = QuoteExpression.create(node)
  quoted.setBody(node)
  const quoteBody = quoted.getBody()
  return node
}
"#;
    clean_open(&mut server, uri, text);

    for owner in [
        "Annotation.",
        "Interpolation.",
        "Parameter.",
        "TypeParameter.",
        "ArrayLiteral.",
        "TemplateLiteral.",
        "ArrowFunctionExpression.",
        "GeneratorFunctionExpression.",
        "MatchArm.",
        "MatchExpression.",
        "AwaitExpression.",
        "YieldExpression.",
        "ImportExpression.",
        "QuoteExpression.",
    ] {
        let offset = text.find(owner).unwrap() + owner.len();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == "create"),
            "{owner}: {labels:?}"
        );
    }

    let declaration = std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).unwrap();
    let declaration_uri = path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false);
    for (context, member) in [
        ("annotationNode.getExpression", "getExpression"),
        ("annotationNode.setExpression", "setExpression"),
        ("annotationNode.arguments", "arguments"),
        ("interpolation.getExpression", "getExpression"),
        ("interpolation.setExpression", "setExpression"),
        ("interpolation.isSpread", "isSpread"),
        ("parameter.getPattern", "getPattern"),
        ("parameter.setPattern", "setPattern"),
        ("parameter.getType", "getType"),
        ("parameter.setType", "setType"),
        ("parameter.getDefaultValue", "getDefaultValue"),
        ("parameter.setDefaultValue", "setDefaultValue"),
        ("parameter.getAccessModifier", "getAccessModifier"),
        ("parameter.setAccessModifier", "setAccessModifier"),
        ("parameter.isOptional", "isOptional"),
        ("parameter.isRest", "isRest"),
        ("parameter.isReadonly", "isReadonly"),
        ("parameter.annotations", "annotations"),
        ("typeParameter.getIdentifier", "getIdentifier"),
        ("typeParameter.setIdentifier", "setIdentifier"),
        ("typeParameter.getConstraint", "getConstraint"),
        ("typeParameter.setConstraint", "setConstraint"),
        ("typeParameter.getDefault", "getDefault"),
        ("typeParameter.setDefault", "setDefault"),
        ("elements.elements", "elements"),
        ("template.getTag", "getTag"),
        ("template.setTag", "setTag"),
        ("template.quasis", "quasis"),
        ("template.interpolations", "interpolations"),
        ("arrow.getReturnType", "getReturnType"),
        ("arrow.setReturnType", "setReturnType"),
        ("arrow.getBody", "getBody"),
        ("arrow.setBody", "setBody"),
        ("arrow.isAsync", "isAsync"),
        ("arrow.parameters", "parameters"),
        ("arrow.typeParameters", "typeParameters"),
        ("generator.getReturnType", "getReturnType"),
        ("generator.setReturnType", "setReturnType"),
        ("generator.getBody", "getBody"),
        ("generator.setBody", "setBody"),
        ("generator.isAsync", "isAsync"),
        ("generator.parameters", "parameters"),
        ("generator.typeParameters", "typeParameters"),
        ("matchArm.getPattern", "getPattern"),
        ("matchArm.setPattern", "setPattern"),
        ("matchArm.getGuard", "getGuard"),
        ("matchArm.setGuard", "setGuard"),
        ("matchArm.getBody", "getBody"),
        ("matchArm.setBody", "setBody"),
        ("matchExpression.getSubject", "getSubject"),
        ("matchExpression.setSubject", "setSubject"),
        ("matchExpression.arms", "arms"),
        ("awaited.getExpression", "getExpression"),
        ("awaited.setExpression", "setExpression"),
        ("yielded.getValue", "getValue"),
        ("yielded.setValue", "setValue"),
        ("yielded.isDelegate", "isDelegate"),
        ("imported.getFrom", "getFrom"),
        ("imported.setFrom", "setFrom"),
        ("quoted.getBody", "getBody"),
        ("quoted.setBody", "setBody"),
    ] {
        let offset = text.find(context).unwrap() + context.find('.').unwrap() + 1;
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == member),
            "{context}: {labels:?}"
        );
        let position = position_at(text, offset + 1);
        let tooltip = hover(&mut server, uri, position.clone());
        assert_eq!(tooltip["range"], range(text, offset, member.len()));
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(&format!(".{member}")),
            "{context}: {tooltip}"
        );
        let target = definition(&mut server, uri, position);
        assert_eq!(target["uri"], declaration_uri);
        let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
        let declaration_line = declaration
            .lines()
            .nth(line)
            .unwrap()
            .trim_start()
            .trim_start_matches("readonly ");
        let expected_prefix = if member.starts_with("get") || member.starts_with("set") {
            format!("{member}(")
        } else {
            format!("{member}:")
        };
        assert!(
            declaration_line.starts_with(&expected_prefix),
            "{context}: {target} resolved to {declaration_line:?}"
        );
    }
}

#[test]
fn wave9_class_and_interface_members_complete_and_resolve_to_std_ast() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/wave9-macro-members.tsp";
    let text = r#"import {
  BlockStatement,
  ClassConstructorDeclaration,
  ClassFieldDeclaration,
  ClassGetterDeclaration,
  ClassMethodDeclaration,
  ClassSetterDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  InterfaceCallSignature,
  InterfaceConstructSignature,
  InterfaceFieldDeclaration,
  InterfaceGetterDeclaration,
  InterfaceMethodDeclaration,
  InterfaceSetterDeclaration,
  Node,
  Parameter,
  StaticBlockDeclaration,
  TypeParameter,
  TypeReference
} from "std/ast"
macro wave9(node: Node): Node {
  const id = Identifier.create("value")
  const ty = TypeReference.create(Identifier.create("Int"))
  const parameter = Parameter.create(IdentifierPattern.create(id), ty)
  const typeParameter = TypeParameter.create(id)
  const block = BlockStatement.create([])

  const classField = ClassFieldDeclaration.create(id, ty, IntLiteral.create(1))
  classField.setIdentifier(id)
  classField.setType(ty)
  classField.setInitializer(IntLiteral.create(2))
  classField.setAccessModifier(undefined)
  classField.isOptional = true
  classField.isReadonly = true
  classField.isStatic = true
  classField.isAbstract = true
  classField.isOverride = true
  const classFieldIdentifier = classField.getIdentifier()
  const classFieldType = classField.getType()
  const classFieldInitializer = classField.getInitializer()
  const classFieldAccess = classField.getAccessModifier()
  const classFieldAnnotations = classField.annotations

  const classMethod = ClassMethodDeclaration.create(id, [parameter], block, ty)
  classMethod.setIdentifier(id)
  classMethod.setReturnType(ty)
  classMethod.setBody(block)
  classMethod.setAccessModifier(undefined)
  classMethod.isStatic = true
  classMethod.isAbstract = true
  classMethod.isOverride = true
  classMethod.isAsync = true
  classMethod.isGenerator = true
  const classMethodIdentifier = classMethod.getIdentifier()
  const classMethodTypeParameters = classMethod.typeParameters
  const classMethodParameters = classMethod.parameters
  const classMethodReturnType = classMethod.getReturnType()
  const classMethodBody = classMethod.getBody()
  const classMethodAccess = classMethod.getAccessModifier()
  const classMethodAnnotations = classMethod.annotations

  const classGetter = ClassGetterDeclaration.create(id, block, ty)
  classGetter.setIdentifier(id)
  classGetter.setReturnType(ty)
  classGetter.setBody(block)
  classGetter.setAccessModifier(undefined)
  classGetter.isStatic = true
  classGetter.isAbstract = true
  classGetter.isAsync = true
  const classGetterIdentifier = classGetter.getIdentifier()
  const classGetterReturnType = classGetter.getReturnType()
  const classGetterBody = classGetter.getBody()
  const classGetterAccess = classGetter.getAccessModifier()
  const classGetterAnnotations = classGetter.annotations

  const classSetter = ClassSetterDeclaration.create(id, [parameter], block)
  classSetter.setIdentifier(id)
  classSetter.setBody(block)
  classSetter.setAccessModifier(undefined)
  classSetter.isStatic = true
  classSetter.isAbstract = true
  const classSetterIdentifier = classSetter.getIdentifier()
  const classSetterParameters = classSetter.parameters
  const classSetterBody = classSetter.getBody()
  const classSetterAccess = classSetter.getAccessModifier()
  const classSetterAnnotations = classSetter.annotations

  const constructor = ClassConstructorDeclaration.create([parameter], block, [typeParameter])
  constructor.setBody(block)
  constructor.setAccessModifier(undefined)
  const constructorTypeParameters = constructor.typeParameters
  const constructorParameters = constructor.parameters
  const constructorBody = constructor.getBody()
  const constructorAccess = constructor.getAccessModifier()
  const constructorAnnotations = constructor.annotations

  const staticBlock = StaticBlockDeclaration.create(block)
  staticBlock.setBody(block)
  const staticBody = staticBlock.getBody()
  const staticAnnotations = staticBlock.annotations

  const interfaceField = InterfaceFieldDeclaration.create(id, ty)
  interfaceField.setIdentifier(id)
  interfaceField.setType(ty)
  interfaceField.isOptional = true
  interfaceField.isReadonly = true
  const interfaceFieldIdentifier = interfaceField.getIdentifier()
  const interfaceFieldType = interfaceField.getType()
  const interfaceFieldAnnotations = interfaceField.annotations

  const interfaceMethod = InterfaceMethodDeclaration.create(id, [parameter], ty, block)
  interfaceMethod.setIdentifier(id)
  interfaceMethod.setReturnType(ty)
  interfaceMethod.setBody(block)
  interfaceMethod.isOptional = true
  interfaceMethod.isAsync = true
  interfaceMethod.isGenerator = true
  const interfaceMethodIdentifier = interfaceMethod.getIdentifier()
  const interfaceMethodTypeParameters = interfaceMethod.typeParameters
  const interfaceMethodParameters = interfaceMethod.parameters
  const interfaceMethodReturnType = interfaceMethod.getReturnType()
  const interfaceMethodBody = interfaceMethod.getBody()
  const interfaceMethodAnnotations = interfaceMethod.annotations

  const interfaceGetter = InterfaceGetterDeclaration.create(id, ty, block)
  interfaceGetter.setIdentifier(id)
  interfaceGetter.setReturnType(ty)
  interfaceGetter.setBody(block)
  const interfaceGetterIdentifier = interfaceGetter.getIdentifier()
  const interfaceGetterReturnType = interfaceGetter.getReturnType()
  const interfaceGetterBody = interfaceGetter.getBody()
  const interfaceGetterAnnotations = interfaceGetter.annotations

  const interfaceSetter = InterfaceSetterDeclaration.create(id, [parameter], block)
  interfaceSetter.setIdentifier(id)
  interfaceSetter.setBody(block)
  const interfaceSetterIdentifier = interfaceSetter.getIdentifier()
  const interfaceSetterParameters = interfaceSetter.parameters
  const interfaceSetterBody = interfaceSetter.getBody()
  const interfaceSetterAnnotations = interfaceSetter.annotations

  const callSignature = InterfaceCallSignature.create([parameter], ty, [typeParameter])
  callSignature.setReturnType(ty)
  const callTypeParameters = callSignature.typeParameters
  const callParameters = callSignature.parameters
  const callReturnType = callSignature.getReturnType()
  const callAnnotations = callSignature.annotations

  const constructSignature = InterfaceConstructSignature.create([parameter], ty, [typeParameter])
  constructSignature.setReturnType(ty)
  const constructTypeParameters = constructSignature.typeParameters
  const constructParameters = constructSignature.parameters
  const constructReturnType = constructSignature.getReturnType()
  const constructAnnotations = constructSignature.annotations
  return node
}
"#;
    clean_open(&mut server, uri, text);

    for owner in [
        "ClassFieldDeclaration.",
        "ClassMethodDeclaration.",
        "ClassGetterDeclaration.",
        "ClassSetterDeclaration.",
        "ClassConstructorDeclaration.",
        "StaticBlockDeclaration.",
        "InterfaceFieldDeclaration.",
        "InterfaceMethodDeclaration.",
        "InterfaceGetterDeclaration.",
        "InterfaceSetterDeclaration.",
        "InterfaceCallSignature.",
        "InterfaceConstructSignature.",
    ] {
        let offset = text.find(owner).unwrap() + owner.len();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == "create"),
            "{owner}: {labels:?}"
        );
    }

    let declaration = std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).unwrap();
    let declaration_uri = path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false);
    for (context, member) in [
        ("classField.getIdentifier", "getIdentifier"),
        ("classField.setIdentifier", "setIdentifier"),
        ("classField.getType", "getType"),
        ("classField.setType", "setType"),
        ("classField.getInitializer", "getInitializer"),
        ("classField.setInitializer", "setInitializer"),
        ("classField.getAccessModifier", "getAccessModifier"),
        ("classField.setAccessModifier", "setAccessModifier"),
        ("classField.isOptional", "isOptional"),
        ("classField.isReadonly", "isReadonly"),
        ("classField.isStatic", "isStatic"),
        ("classField.isAbstract", "isAbstract"),
        ("classField.isOverride", "isOverride"),
        ("classField.annotations", "annotations"),
        ("classMethod.getIdentifier", "getIdentifier"),
        ("classMethod.setIdentifier", "setIdentifier"),
        ("classMethod.typeParameters", "typeParameters"),
        ("classMethod.parameters", "parameters"),
        ("classMethod.getReturnType", "getReturnType"),
        ("classMethod.setReturnType", "setReturnType"),
        ("classMethod.getBody", "getBody"),
        ("classMethod.setBody", "setBody"),
        ("classMethod.getAccessModifier", "getAccessModifier"),
        ("classMethod.setAccessModifier", "setAccessModifier"),
        ("classMethod.isStatic", "isStatic"),
        ("classMethod.isAbstract", "isAbstract"),
        ("classMethod.isOverride", "isOverride"),
        ("classMethod.isAsync", "isAsync"),
        ("classMethod.isGenerator", "isGenerator"),
        ("classMethod.annotations", "annotations"),
        ("classGetter.getIdentifier", "getIdentifier"),
        ("classGetter.setIdentifier", "setIdentifier"),
        ("classGetter.getReturnType", "getReturnType"),
        ("classGetter.setReturnType", "setReturnType"),
        ("classGetter.getBody", "getBody"),
        ("classGetter.setBody", "setBody"),
        ("classGetter.getAccessModifier", "getAccessModifier"),
        ("classGetter.setAccessModifier", "setAccessModifier"),
        ("classGetter.isStatic", "isStatic"),
        ("classGetter.isAbstract", "isAbstract"),
        ("classGetter.isAsync", "isAsync"),
        ("classGetter.annotations", "annotations"),
        ("classSetter.getIdentifier", "getIdentifier"),
        ("classSetter.setIdentifier", "setIdentifier"),
        ("classSetter.parameters", "parameters"),
        ("classSetter.getBody", "getBody"),
        ("classSetter.setBody", "setBody"),
        ("classSetter.getAccessModifier", "getAccessModifier"),
        ("classSetter.setAccessModifier", "setAccessModifier"),
        ("classSetter.isStatic", "isStatic"),
        ("classSetter.isAbstract", "isAbstract"),
        ("classSetter.annotations", "annotations"),
        ("constructor.typeParameters", "typeParameters"),
        ("constructor.parameters", "parameters"),
        ("constructor.getBody", "getBody"),
        ("constructor.setBody", "setBody"),
        ("constructor.getAccessModifier", "getAccessModifier"),
        ("constructor.setAccessModifier", "setAccessModifier"),
        ("constructor.annotations", "annotations"),
        ("staticBlock.getBody", "getBody"),
        ("staticBlock.setBody", "setBody"),
        ("staticBlock.annotations", "annotations"),
        ("interfaceField.getIdentifier", "getIdentifier"),
        ("interfaceField.setIdentifier", "setIdentifier"),
        ("interfaceField.getType", "getType"),
        ("interfaceField.setType", "setType"),
        ("interfaceField.isOptional", "isOptional"),
        ("interfaceField.isReadonly", "isReadonly"),
        ("interfaceField.annotations", "annotations"),
        ("interfaceMethod.getIdentifier", "getIdentifier"),
        ("interfaceMethod.setIdentifier", "setIdentifier"),
        ("interfaceMethod.typeParameters", "typeParameters"),
        ("interfaceMethod.parameters", "parameters"),
        ("interfaceMethod.getReturnType", "getReturnType"),
        ("interfaceMethod.setReturnType", "setReturnType"),
        ("interfaceMethod.getBody", "getBody"),
        ("interfaceMethod.setBody", "setBody"),
        ("interfaceMethod.isOptional", "isOptional"),
        ("interfaceMethod.isAsync", "isAsync"),
        ("interfaceMethod.isGenerator", "isGenerator"),
        ("interfaceMethod.annotations", "annotations"),
        ("interfaceGetter.getIdentifier", "getIdentifier"),
        ("interfaceGetter.setIdentifier", "setIdentifier"),
        ("interfaceGetter.getReturnType", "getReturnType"),
        ("interfaceGetter.setReturnType", "setReturnType"),
        ("interfaceGetter.getBody", "getBody"),
        ("interfaceGetter.setBody", "setBody"),
        ("interfaceGetter.annotations", "annotations"),
        ("interfaceSetter.getIdentifier", "getIdentifier"),
        ("interfaceSetter.setIdentifier", "setIdentifier"),
        ("interfaceSetter.parameters", "parameters"),
        ("interfaceSetter.getBody", "getBody"),
        ("interfaceSetter.setBody", "setBody"),
        ("interfaceSetter.annotations", "annotations"),
        ("callSignature.typeParameters", "typeParameters"),
        ("callSignature.parameters", "parameters"),
        ("callSignature.getReturnType", "getReturnType"),
        ("callSignature.setReturnType", "setReturnType"),
        ("callSignature.annotations", "annotations"),
        ("constructSignature.typeParameters", "typeParameters"),
        ("constructSignature.parameters", "parameters"),
        ("constructSignature.getReturnType", "getReturnType"),
        ("constructSignature.setReturnType", "setReturnType"),
        ("constructSignature.annotations", "annotations"),
    ] {
        let offset = text.find(context).unwrap() + context.find('.').unwrap() + 1;
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == member),
            "{context}: {labels:?}"
        );
        let position = position_at(text, offset + 1);
        let tooltip = hover(&mut server, uri, position.clone());
        assert_eq!(tooltip["range"], range(text, offset, member.len()));
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(&format!(".{member}")),
            "{context}: {tooltip}"
        );
        let target = definition(&mut server, uri, position);
        assert_eq!(target["uri"], declaration_uri);
        let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
        let declaration_line = declaration
            .lines()
            .nth(line)
            .unwrap()
            .trim_start()
            .trim_start_matches("readonly ");
        let expected_prefix = if member.starts_with("get") || member.starts_with("set") {
            format!("{member}(")
        } else {
            format!("{member}:")
        };
        assert!(
            declaration_line.starts_with(&expected_prefix),
            "{context}: {target} resolved to {declaration_line:?}"
        );
    }
}

#[test]
fn invalid_raw_quote_is_diagnosed_only_when_expanded() {
    let mut server = server_with_stdlib();
    let raw = r#"import type { Node } from "std/ast"
macro emit(fn: Node): Node {
  return quote { export function generated(fn: Node): void { fn.name } }
}
"#;
    clean_open(&mut server, "tsp://workspace/unused-quote.tsp", raw);
    let invoked = format!("{raw}@emit\nfunction target(): void {{}}\n");
    let diagnostics = open(&mut server, "tsp://workspace/invoked-quote.tsp", &invoked);
    let blocking = blocking_diagnostics(&diagnostics);
    let [diagnostic] = blocking.as_slice() else {
        panic!("{diagnostics:#?}")
    };
    assert_eq!(diagnostic["code"], "E3043");
    assert_eq!(diagnostic["severity"], 1);
    assert_eq!(
        diagnostic["range"]["start"],
        position_at(&invoked, invoked.find("@emit").unwrap())
    );
}

#[test]
fn inferred_macro_locals_have_the_same_member_identity_as_runtime_locals() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-locals.tsp";
    let text = r#"import { MacroContext, Node, useMacroContext } from "std/ast"
macro example(node: Node): Node {
  const context = useMacroContext()
  const inMacro = context.getPlatformTarget()
  return node
}
function ordinary(input: MacroContext): void {
  const context = input
  const inRuntime = context.getPlatformTarget()
}
"#;
    clean_open(&mut server, uri, text);
    for context in [
        "inMacro = context.getPlatformTarget",
        "inRuntime = context.getPlatformTarget",
    ] {
        assert_context_member(&mut server, uri, text, context);
    }
    let local = text.find("inMacro = context").unwrap() + "inMacro = ".len();
    let decl = text.find("const context").unwrap() + "const ".len();
    assert_eq!(
        definition(&mut server, uri, position_at(text, local)),
        json!({
            "uri": uri, "range": range(text, decl, "context".len()),
        })
    );
    assert_eq!(
        hover(&mut server, uri, position_at(text, local))["contents"]["value"],
        "```tsp\n(local var) const context: MacroContext\n```"
    );
}

#[test]
fn source_file_members_resolve_after_get_source_file() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-source-file.tsp";
    let text = r#"import { Node, useMacroContext } from "std/ast"
macro inspect(node: Node): Node {
  const file = useMacroContext().getSourceFile()
  const path = file.getSourcePath()
  const source = file.getSourceText()
  const statements = file.statements
  const first = statements[0].toString()
  return node
}
"#;
    clean_open(&mut server, uri, text);
}

#[test]
fn type_checker_and_semantic_type_members_complete_hover_and_resolve() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-type-checker.tsp";
    let text = r#"import { FunctionDeclaration, Identifier, Node, Type, TypeChecker, TypeReference, useMacroContext } from "std/ast"
macro inspect(fn: FunctionDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const inferred: Type | undefined = checker.typeOf(fn)
  const rendered = inferred?.toString()
  const returnType = fn.getReturnType()
  const returnValue = returnType === undefined ? undefined : checker.typeOf(returnType)
  const annotations = checker.getAnnotations(fn)
  const exported = fn.isExported
  fn.isDefaultExport = false
  const synthetic = TypeReference.create(Identifier.create("Int"))
  const unresolved = checker.resolveDeclaration(synthetic)
  const identifier = fn.getIdentifier()
  if (identifier === undefined) return fn
  const declaration = checker.resolveDeclaration(identifier)
  return fn
}
"#;
    clean_open(&mut server, uri, text);
    let ast_uri = path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false);

    let factory = text.find(".getTypeChecker").unwrap() + 1;
    assert_eq!(
        completion_labels(&mut server, uri, position_at(text, factory)),
        MEMBERS
    );
    assert!(
        hover(&mut server, uri, position_at(text, factory + 2))["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("MacroContext.getTypeChecker(): TypeChecker")
    );
    assert_eq!(
        definition(&mut server, uri, position_at(text, factory + 2))["uri"],
        ast_uri
    );

    for (context, member, signature) in [
        ("checker.typeOf", "typeOf", "TypeChecker.typeOf"),
        (
            "checker.resolveDeclaration",
            "resolveDeclaration",
            "TypeChecker.resolveDeclaration",
        ),
        (
            "checker.getAnnotations",
            "getAnnotations",
            "TypeChecker.getAnnotations",
        ),
        ("inferred?.toString", "toString", "Type.toString"),
    ] {
        let offset = text.find(context).unwrap() + context.find(member).unwrap();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == member),
            "{context}: {labels:?}"
        );
        let tooltip = hover(&mut server, uri, position_at(text, offset + 1));
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(signature),
            "{context}: {tooltip}"
        );
        let target = definition(&mut server, uri, position_at(text, offset + 1));
        assert_eq!(target["uri"], ast_uri, "{context}: {target}");
        let declaration = std::fs::read_to_string(repo_stdlib().join("std/ast.d.tsp")).unwrap();
        let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
        assert!(
            declaration
                .lines()
                .nth(line)
                .unwrap()
                .contains(&format!("{member}(")),
            "{context}: {target}"
        );
    }
}

#[test]
fn uninvoked_raw_quotes_check_local_and_enclosing_receivers() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/quote-preview.tsp";
    let text = r#"import { Node, useMacroContext } from "std/ast"
macro example(node: Node): Node {
  const outer = useMacroContext()
  return quote {
    function inner(): void {
      const context = useMacroContext()
      const localPlatform = context.getPlatformTarget()
      const capturedPlatform = outer.getPlatformTarget()
    }
  }
}
"#;
    clean_open(&mut server, uri, text);
    for context in [
        "localPlatform = context.getPlatformTarget",
        "capturedPlatform = outer.getPlatformTarget",
    ] {
        assert_context_member(&mut server, uri, text, context);
    }
    for (declaration, name, usage) in [
        ("const context", "context", "localPlatform = "),
        ("const outer", "outer", "capturedPlatform = "),
    ] {
        let offset = text.find(usage).unwrap() + usage.len();
        let target = text.find(declaration).unwrap() + "const ".len();
        assert_eq!(
            definition(&mut server, uri, position_at(text, offset)),
            json!({
                "uri": uri, "range": range(text, target, name.len()),
            })
        );
    }
}

#[test]
fn quote_interpolations_use_the_macro_body_environment() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-interpolation.tsp";
    let text = r#"import { Node, useMacroContext } from "std/ast"
macro example(node: Node): Node {
  const context = useMacroContext()
  return quote { function target(): Int { return ${context.getPlatformTarget()} } }
}
"#;
    clean_open(&mut server, uri, text);
    assert_context_member(&mut server, uri, text, "${context.getPlatformTarget");
}

#[test]
fn utf16_positions_and_ranges_are_authored_even_after_emoji() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-utf16.tsp";
    let text = r#"import { Node, useMacroContext } from "std/ast"
macro example(node: Node): Node {
  const context = useMacroContext()
  const emoji = "😀"; const inBody = context.getPlatformTarget();
  return quote {
    function inner(): void {
      const emoji = "🚀"; const inQuote = context.getPlatformTarget();
    }
  }
}
"#;
    clean_open(&mut server, uri, text);
    assert_context_member(&mut server, uri, text, "inBody = context.getPlatformTarget");
    assert_context_member(
        &mut server,
        uri,
        text,
        "inQuote = context.getPlatformTarget",
    );
}

#[test]
fn member_completion_recovers_at_bare_and_optional_dots() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-recovery.tsp";
    let text = r#"import { Node, useMacroContext } from "std/ast"
macro example(node: Node): Node {
  const context = useMacroContext()
  context?.
  return quote { useMacroContext(). }
}
"#;
    open(&mut server, uri, text);
    for context in ["context?.", "useMacroContext()."] {
        let offset = text.find(context).unwrap() + context.len();
        assert_eq!(
            completion_labels(&mut server, uri, position_at(text, offset)),
            MEMBERS,
            "{context}"
        );
    }
}

#[test]
fn hello_showcase_shape_uses_a_local_context_and_falls_back_to_the_invocation_for_spliced_names() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-hello-regression.tsp";
    let text = r#"import { FunctionDeclaration, Node, useMacroContext } from "std/ast"

macro definePlatformValue(fn: FunctionDeclaration, seed: Int): Node {
  const prefix = "function "
  const context = useMacroContext()
  const platform = context.getPlatformTarget()

  return quote {
    ${prefix}${fn.getIdentifier()?.getName() ?? ""}Value(): Int { return ${seed} + ${platform} }
  }
}

@definePlatformValue(41)
function macroSeed(): Int {
  return 0
}
const result = macroSeedValue()
"#;
    clean_open(&mut server, uri, text);
    assert_context_member(
        &mut server,
        uri,
        text,
        "const platform = context.getPlatformTarget",
    );
    let name = "macroSeedValue";
    let usage = text.find(name).unwrap();
    assert_eq!(
        completion_labels(
            &mut server,
            uri,
            position_at(text, usage + "macroSeedV".len())
        ),
        [name]
    );
    let at = position_at(text, usage + 2);
    assert_eq!(
        hover(&mut server, uri, at.clone()),
        json!({
            "contents": { "kind": "markdown", "value": "```tsp\nfunction macroSeedValue(): Int\n```\n\n*(Generated by compile-time macro)*" },
            "range": range(text, usage, name.len()),
        })
    );
    let invocation = "@definePlatformValue(41)\nfunction macroSeed(): Int {\n  return 0\n}";
    let invocation_range = range(text, text.find(invocation).unwrap(), invocation.len());
    assert_eq!(
        definition(&mut server, uri, at),
        json!({
            "uri": uri, "range": invocation_range,
        })
    );
    // The raw suffix is a fragment of the expanded identifier, not the
    // declaration of that identifier. Don't invent a precise token for it.
    let suffix = position_at(text, text.find("}Value").unwrap() + 2);
    assert_eq!(
        hover(&mut server, uri, suffix.clone())["range"],
        invocation_range
    );
    assert_eq!(
        definition(&mut server, uri, suffix),
        json!({ "uri": uri, "range": invocation_range })
    );
    let tokens = semantic_tokens(&mut server, uri, text);
    let suffix_tokens = tokens_on_line(&tokens, line_of(text, "}Value"), "Value");
    assert_eq!(suffix_tokens.len(), 1);
    assert_eq!(suffix_tokens[0].token_type, "variable");
    assert!(suffix_tokens[0].modifiers.is_empty());
}

#[test]
fn generated_class_and_interface_members_use_exact_quote_origins_in_both_directions() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-members.tsp";
    let text = r#"import { Node } from "std/ast"
macro classMember(node: Node): Node {
  return quote { generated(): Int { const emoji = "😀"; return this.original() } }
}
macro interfaceMember(node: Node): Node {
  return quote { readonly area: Int; }
}
class Device {
  original(): Int { return 10 }
  @classMember
  replaced(): Int { return 0 }
}
interface Surface {
  @interfaceMember
  old: Int;
}
function fromClass(value: Device): Int { return value.generated() }
function fromInterface(value: Surface): Int { return value.area }
"#;
    clean_open(&mut server, uri, text);
    for (use_fragment, declaration, member, signature, expected_labels, kind, modifiers) in [
        (
            "value.generated",
            "generated(): Int",
            "generated",
            "(method) Device.generated(): Int",
            &["generated", "original"][..],
            "method",
            &[][..],
        ),
        (
            "value.area",
            "area: Int",
            "area",
            "(property) readonly Surface.area: Int",
            &["area"][..],
            "property",
            &["readonly"][..],
        ),
        (
            "this.original",
            "original(): Int",
            "original",
            "(method) Device.original(): Int",
            &["generated", "original"][..],
            "method",
            &[][..],
        ),
    ] {
        let offset = text.find(use_fragment).unwrap() + use_fragment.find('.').unwrap() + 1;
        let decl = text.find(declaration).unwrap();
        assert_eq!(
            completion_labels(&mut server, uri, position_at(text, offset)),
            expected_labels
        );
        let at = position_at(text, offset + 1);
        let marker = if member == "original" {
            ""
        } else {
            "\n\n*(Generated by compile-time macro)*"
        };
        assert_eq!(
            hover(&mut server, uri, at.clone()),
            json!({
                "contents": { "kind": "markdown", "value": format!("```tsp\n{signature}\n```{marker}") },
                "range": range(text, offset, member.len()),
            })
        );
        assert_eq!(
            definition(&mut server, uri, at),
            json!({
                "uri": uri, "range": range(text, decl, member.len()),
            })
        );
        let tokens = semantic_tokens(&mut server, uri, text);
        let token = tokens_on_line(&tokens, line_of(text, use_fragment), member);
        assert_eq!(token.len(), 1, "{token:?}");
        assert_eq!(token[0].token_type, kind);
        assert_eq!(token[0].modifiers, modifiers);
    }
}

#[test]
fn macro_dependency_edit_refreshes_expanded_and_preview_queries_and_token_results() {
    let mut server = server_with_stdlib();
    let dep_uri = "tsp://workspace/macro-edit/definitions.tsp";
    let uri = "tsp://workspace/macro-edit/main.tsp";
    let dep = r#"import { Node } from "std/ast"
export class Payload { hint: Int = 2 }
function helper(): Int { return 1 }
export macro emit(node: Node): Node {
  return quote {
    class Internal {}
    export class Generated { value: Int = helper() }
  }
}
"#;
    let text = r#"import { Node } from "std/ast"
import { emit, Payload } from "./definitions.tsp"
@emit
class Replaced {}
function read(box: Generated): Int { return box.value }
macro uninvoked(node: Node): Node {
  return quote { function probe(payload: Payload): Int { return payload.hint } }
}
"#;
    clean_open(&mut server, dep_uri, dep);
    let diagnostics = open(&mut server, uri, text);
    let expanded = server.workspace_mut().expanded_analysis(uri).unwrap();
    let main = expanded
        .model
        .modules()
        .module(expanded.model.modules().entry);
    let expanded_text = expanded.model.sources().get(main.source_id).text();
    let blocking = blocking_diagnostics(&diagnostics);
    assert!(
        blocking.is_empty(),
        "{blocking:#?}; expanded source:\n{expanded_text}"
    );
    assert!(
        expanded_text.contains("class __tsp_hyg_"),
        "{expanded_text}"
    );
    assert!(
        expanded_text.contains("import { __tsp_hyg_ref_"),
        "{expanded_text}"
    );
    let labels = completion_labels(&mut server, uri, position_at(text, text.len()));
    assert!(labels.iter().any(|name| name == "Generated"), "{labels:?}");
    assert!(
        labels
            .iter()
            .all(|name| !name.starts_with("__tsp_macro_ref_") && !name.starts_with("__tsp_hyg_")),
        "{labels:?}"
    );

    let full = |server: &mut LspServer| {
        request(
            server,
            9,
            "textDocument/semanticTokens/full",
            json!({ "textDocument": { "uri": uri } }),
        )
    };
    let check_members = |server: &mut LspServer, dep: &str, readonly: bool| {
        let tokens = semantic_tokens(server, uri, text);
        for (site, member, owner) in [
            ("box.value", "value", "Generated"),
            ("payload.hint", "hint", "Payload"),
        ] {
            let offset = text.find(site).unwrap() + site.find('.').unwrap() + 1;
            let at = position_at(text, offset);
            let member_tokens = tokens_on_line(&tokens, line_of(text, site), member);
            assert_eq!(member_tokens.len(), 1, "{member_tokens:?}");
            assert_eq!(member_tokens[0].token_type, "property");
            let modifiers: &[&str] = if readonly { &["readonly"] } else { &[] };
            assert_eq!(member_tokens[0].modifiers, modifiers);
            let prefix = if readonly { "readonly " } else { "" };
            assert!(hover(server, uri, at.clone())["contents"]["value"]
                .as_str()
                .is_some_and(|s| s.contains(&format!("(property) {prefix}{owner}.{member}: Int"))));
            let decl = dep.find(&format!("{member}: Int")).unwrap();
            assert_eq!(
                definition(server, uri, at),
                json!({ "uri": dep_uri, "range": range(dep, decl, member.len()) })
            );
        }
    };
    check_members(&mut server, dep, false);
    let before = full(&mut server);
    let changed = format!(
        "// shift origins\n{}",
        dep.replace("hint: Int", "readonly hint: Int")
            .replace("value: Int", "readonly value: Int")
    );
    notify(
        &mut server,
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": dep_uri, "version": 2 }, "contentChanges": [{ "text": changed }],
        }),
    );
    let delta = request(
        &mut server,
        10,
        "textDocument/semanticTokens/full/delta",
        json!({
            "textDocument": { "uri": uri }, "previousResultId": before["resultId"],
        }),
    );
    assert_ne!(before["resultId"], delta["resultId"]);
    assert!(
        delta["edits"]
            .as_array()
            .is_some_and(|edits| !edits.is_empty()),
        "{delta}"
    );
    check_members(&mut server, &changed, true);
    let after = full(&mut server);
    assert_eq!(after["resultId"], delta["resultId"]);
    assert_ne!(before["data"], after["data"]);
}

#[test]
fn quote_provenance_composes_across_macro_expansion_passes() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-fixed-point.tsp";
    let text = r#"import { Node } from "std/ast"
macro install(node: Node): Node {
  return quote {
    export macro emit(inner: Node): Node {
      return quote { export class Generated { readonly size: Int = 2 } }
    }
    @emit
    class Intermediate {}
  }
}
@install
class Seed {}
function read(box: Generated): Int { return box.size }
"#;
    clean_open(&mut server, uri, text);
    let offset = text.find("box.size").unwrap() + "box.".len();
    let declaration = text.find("size: Int").unwrap();
    assert_eq!(
        completion_labels(&mut server, uri, position_at(text, offset)),
        ["size"]
    );
    let at = position_at(text, offset + 2);
    assert_eq!(
        hover(&mut server, uri, at.clone()),
        json!({
            "contents": { "kind": "markdown", "value": "```tsp\n(property) readonly Generated.size: Int\n```\n\n*(Generated by compile-time macro)*" },
            "range": range(text, offset, "size".len()),
        })
    );
    assert_eq!(
        definition(&mut server, uri, at),
        json!({ "uri": uri, "range": range(text, declaration, "size".len()) })
    );
}

#[test]
fn switching_target_replaces_expanded_members_and_token_revision() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize_with_options(&mut server, json!({ "platform": "macos" }));
    let uri = "tsp://workspace/macro-target.tsp";
    let text = r#"import { Platform, PlatformTarget } from "std"
import { Node } from "std/ast"
@Platform(PlatformTarget.MacOS)
macro emit(node: Node): Node {
  return quote { export class Generated { value: Int = 1 } }
}
@Platform(PlatformTarget.Windows)
macro emit(node: Node): Node {
  return quote { export class Generated { readonly value: Int = 2 } }
}
@emit
class Replaced {}
function read(box: Generated): Int { return box.value }
"#;
    let diagnostics = open(&mut server, uri, text);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic["severity"] != 1),
        "{diagnostics:#?}"
    );
    let offset = text.find("box.value").unwrap() + "box.".len();
    let check_target = |server: &mut LspServer, definition_fragment, modifiers: &[&str]| {
        let decl = text.find(definition_fragment).unwrap();
        assert_eq!(
            definition(server, uri, position_at(text, offset + 2)),
            json!({ "uri": uri, "range": range(text, decl, "value".len()) })
        );
        let tokens = semantic_tokens(server, uri, text);
        let token = tokens_on_line(&tokens, line_of(text, "box.value"), "value");
        assert_eq!(token.len(), 1);
        assert_eq!(token[0].token_type, "property");
        assert_eq!(token[0].modifiers, modifiers);
        request(
            server,
            9,
            "textDocument/semanticTokens/full",
            json!({ "textDocument": { "uri": uri } }),
        )["resultId"]
            .clone()
    };
    let before = check_target(&mut server, "value: Int = 1", &[]);
    notify(
        &mut server,
        "workspace/didChangeConfiguration",
        json!({ "settings": { "tsp": { "platform": "windows" } } }),
    );
    let after = check_target(&mut server, "value: Int = 2", &["readonly"]);
    assert!(before.is_string() && after.is_string());
    assert_ne!(before, after);
}

#[test]
fn wave10_declaration_and_import_nodes_complete_and_hover() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/wave10-declarations.tsp";
    let text = r#"import {
  ClassDeclaration,
  FunctionDeclaration,
  Identifier,
  ImportDeclaration,
  Node
} from "std/ast"
macro emitDeclarations(fn: FunctionDeclaration): Node {
  const declaration = ClassDeclaration.create(Identifier.create("Box"))
  const members = declaration.members
  const imported = ImportDeclaration.create("std/math")
  imported.setFrom("std/regex")
  imported.isTypeOnly = true
  return fn
}
"#;
    clean_open(&mut server, uri, text);

    let factory = text.find("ClassDeclaration.").unwrap() + "ClassDeclaration.".len();
    let labels = completion_labels(&mut server, uri, position_at(text, factory));
    assert!(labels.iter().any(|label| label == "create"), "{labels:?}");

    for (context, member, owner) in [
        ("declaration.members", "members", "ClassDeclaration.members"),
        ("imported.setFrom", "setFrom", "ImportDeclaration.setFrom"),
        (
            "imported.isTypeOnly",
            "isTypeOnly",
            "ImportDeclaration.isTypeOnly",
        ),
    ] {
        let offset = text.find(context).unwrap() + context.find(member).unwrap();
        let position = position_at(text, offset + 1);
        let tooltip = hover(&mut server, uri, position.clone());
        assert_eq!(tooltip["range"], range(text, offset, member.len()));
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(owner),
            "{tooltip}"
        );
        let target = definition(&mut server, uri, position);
        assert_eq!(
            target["uri"],
            path_to_uri(repo_stdlib().join("std/ast.d.tsp").to_str().unwrap(), false)
        );
    }
}

#[test]
fn concrete_semantic_type_interfaces_complete_and_hover() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-semantic-subtypes.tsp";
    let text = r#"import { Diagnostic, Node, Type, useMacroContext } from "std/ast"
macro inspect(
  keyword: Type.Keyword,
  literal: Type.Literal,
  member: Type.Member,
  classType: Type.Class,
  interfaceType: Type.Interface,
  enumType: Type.Enum,
  functionType: Type.Function,
  unionType: Type.Union,
  intersectionType: Type.Intersection,
  tupleType: Type.Tuple,
  parameterType: Type.TypeParameter,
  fn: Node
): Node {
  keyword.getName()
  literal.getValue()
  member.getName()
  member.getType()
  member.getAccessModifier()
  member.isStatic
  member.getDeclaration()
  classType.getDeclaration()
  classType.typeArguments
  classType.getBaseType()
  classType.getInterfaces()
  classType.getMembers()
  classType.getMember("value")
  interfaceType.getBaseInterfaces()
  interfaceType.getMembers()
  enumType.isTagged
  functionType.isAsync
  functionType.parameters
  functionType.getReturnType()
  unionType.members
  intersectionType.members
  tupleType.isReadonly
  tupleType.elements
  parameterType.getConstraint()
  return fn
}

"#;
    clean_open(&mut server, uri, text);

    for (context, member, signature) in [
        (
            "classType.getMember(\"value\")",
            "getMember",
            "Class.getMember",
        ),
        (
            "interfaceType.getMembers()",
            "getMembers",
            "Interface.getMembers",
        ),
        (
            "functionType.getReturnType()",
            "getReturnType",
            "Function.getReturnType",
        ),
        ("tupleType.elements", "elements", "Tuple.elements"),
    ] {
        let start = text
            .find(context)
            .unwrap_or_else(|| panic!("missing context {context}: {text}"));
        let offset = start + context.find(member).unwrap();
        let labels = completion_labels(&mut server, uri, position_at(text, offset));
        assert!(
            labels.iter().any(|label| label == member),
            "{context}: {labels:?}"
        );
        let tooltip = hover(&mut server, uri, position_at(text, offset + 1));
        assert!(
            tooltip["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(signature),
            "{context}: {tooltip}"
        );
    }
}

#[test]
fn annotation_arguments_complete_effect_interface_and_class_types() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/annotation-argument-types.tsp";
    let declarations = r#"import { Inject, Provide, Throws } from "std"
effect Policy { check(): void }
interface Clock { now(): Int }
interface Logger { info(message: String): void }
class ParseError extends Error {}
"#;
    open(&mut server, uri, declarations);

    for (case, expected, kind) in [
        ("@Inject(Pol‸)\nfunction usePolicy(): void {}", "Policy", 8),
        ("@Inject(Clo‸)\nfunction useClock(): void {}", "Clock", 8),
        ("@Throws(Pa‸)\nfunction parse(): void {}", "ParseError", 7),
        (
            "@Provide(Lo‸)\nfunction provideLogger(): void {}",
            "Logger",
            8,
        ),
    ] {
        let source = format!("{declarations}\n{case}");
        let response = completion_at_cursor(&mut server, uri, &source);
        let item = response["items"]
            .as_array()
            .expect("completion items")
            .iter()
            .find(|item| item["label"] == expected)
            .unwrap_or_else(|| panic!("missing {expected} for `{case}`: {response}"));
        assert_eq!(item["kind"], kind, "{case}: {item}");
    }
}

#[test]
fn annotation_arguments_auto_import_unimported_interface_and_effect() {
    let mut server = server_with_stdlib();
    let library_uri = "tsp://workspace/annotation-argument-library.tsp";
    open(
        &mut server,
        library_uri,
        r#"export interface HiddenClock { now(): Int }
export effect Guarded { check(): void }
"#,
    );
    let uri = "tsp://workspace/annotation-argument-auto-import.tsp";
    let source = r#"import { Inject, Provide } from "std"
"#;
    open(&mut server, uri, source);

    for (case, expected) in [
        (
            "@Inject(HiddenCl‸)\nfunction useClock(): void {}",
            "HiddenClock",
        ),
        (
            "@Provide(Guar‸)\nfunction provideGuard(): void {}",
            "Guarded",
        ),
    ] {
        let response = completion_at_cursor(&mut server, uri, case);
        let item = response["items"]
            .as_array()
            .expect("completion items")
            .iter()
            .find(|item| item["label"] == expected)
            .unwrap_or_else(|| panic!("missing auto-import {expected}: {response}"));
        assert!(
            item["additionalTextEdits"]
                .as_array()
                .is_some_and(|edits| !edits.is_empty()),
            "{case}: {item}"
        );
    }
}

#[test]
fn generic_type_parameters_complete_in_their_lexical_scope_only() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/generic-completion.tsp";
    let declarations = "class Sibling {}\n";
    open(&mut server, uri, declarations);

    for (case, expected) in [
        (
            "macro myMacro<T extends Node>(target: ‸): T { return target }",
            vec!["T"],
        ),
        ("function id<T>(x: ‸): T { return x }", vec!["T"]),
        ("class Box<T with E> { run(): ‸ with E {} }", vec!["T", "E"]),
    ] {
        let source = format!("{declarations}{case}");
        let response = completion_at_cursor(&mut server, uri, &source);
        let items = response["items"].as_array().expect("completion items");
        for name in expected {
            let item = items
                .iter()
                .find(|item| item["label"] == name)
                .unwrap_or_else(|| {
                    panic!("missing type parameter {name} for `{case}`: {response}")
                });
            assert_eq!(item["kind"], 25, "{case}: {item}");
            let sort_text = item["sortText"].as_str().expect("sortText");
            for module_item in items.iter().filter(|other| {
                other["kind"] != 25
                    && other["label"]
                        .as_str()
                        .is_some_and(|label| label.starts_with('S'))
            }) {
                let module_sort = module_item["sortText"].as_str().expect("sortText");
                assert!(
                    sort_text < module_sort,
                    "type parameter must sort before module symbols: {item} vs {module_item}"
                );
            }
        }
    }

    let outside = completion_at_cursor(
        &mut server,
        uri,
        "class Sibling {}\nfunction first<T>(x: T): T { return x }\nfunction second(x: ‸): void {}",
    );
    assert!(
        !outside["items"]
            .as_array()
            .expect("completion items")
            .iter()
            .any(|item| item["label"] == "T" && item["kind"] == 25),
        "sibling type parameter leaked: {outside}"
    );
}

#[test]
fn parameter_annotation_preserves_parameter_type_completion() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/forward-param-completion.tsp";
    let declarations = r#"class CallbackResult {}
let value = 1
"#;
    open(&mut server, uri, declarations);

    let source = format!("{declarations}function f(@Forward cb: ‸) {{}}");
    let response = completion_at_cursor(&mut server, uri, &source);
    let items = response["items"].as_array().expect("completion items");
    assert!(
        items.iter().any(|item| item["label"] == "CallbackResult"),
        "@Forward parameter did not complete types: {response}"
    );
    assert!(
        !items.iter().any(|item| item["label"] == "value"),
        "@Forward parameter leaked value completions: {response}"
    );
}

#[test]
fn signature_help_for_macro_invocations_skips_implicit_declaration_parameter() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macro-signature-help.tsp";
    let declarations = r#"import { Node } from "std/ast"
import { Throws } from "std"
class ParseError extends Error {}
macro myMacro(declaration: Node, tag: String): Node { return declaration }
"#;
    open(&mut server, uri, declarations);

    let first_source = format!("{declarations}@Throws()\nfunction parse(): void {{}}\n");
    let first_offset = first_source.rfind("@Throws(").unwrap() + "@Throws(".len();
    let first = signature_help(&mut server, uri, &first_source, first_offset);
    let signature = &first["signatures"][first["activeSignature"].as_u64().unwrap() as usize];
    assert_eq!(first["activeParameter"], 0, "{first}");
    assert_eq!(
        signature["parameters"][0]["label"], "errorType: TypeNode",
        "{first}"
    );
    assert!(
        !signature["label"].as_str().unwrap().contains("declaration"),
        "signature leaked implicit declaration parameter: {first}"
    );

    let second_source =
        format!("{declarations}@Throws(ParseError, )\nfunction parse(): void {{}}\n");
    let second_offset = second_source.rfind("ParseError, ").unwrap() + "ParseError, ".len();
    let second = signature_help(&mut server, uri, &second_source, second_offset);
    let signature = &second["signatures"][second["activeSignature"].as_u64().unwrap() as usize];
    assert_eq!(second["activeParameter"], 1, "{second}");
    assert_eq!(
        signature["parameters"][1]["label"], "...moreErrorTypes: TypeNode[]",
        "{second}"
    );

    let user_source = format!("{declarations}@myMacro()\nfunction target(): void {{}}\n");
    let user_offset = user_source.rfind("@myMacro(").unwrap() + "@myMacro(".len();
    let user = signature_help(&mut server, uri, &user_source, user_offset);
    let signature = &user["signatures"][user["activeSignature"].as_u64().unwrap() as usize];
    assert_eq!(user["activeParameter"], 0, "{user}");
    assert_eq!(signature["parameters"][0]["label"], "tag: String", "{user}");
    assert!(
        !signature["label"].as_str().unwrap().contains("declaration"),
        "user macro signature leaked implicit declaration parameter: {user}"
    );
}
