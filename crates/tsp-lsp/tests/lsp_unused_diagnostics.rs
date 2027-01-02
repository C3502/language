//! End-to-end coverage for unused-symbol hints and their quick fixes.

mod common;

use common::{open, repo_stdlib, request};
use serde_json::{json, Value};
use tsp_lsp::position::{LineIndex, Position};
use tsp_lsp::LspServer;

const UNUSED_CODES: [&str; 6] = [
    "unused-import",
    "unused-declaration",
    "unused-variable",
    "unused-parameter",
    "unused-type-parameter",
    "unused-member",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Hint {
    code: String,
    name: String,
    message: String,
}

fn new_server() -> LspServer {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    common::initialize(&mut server);
    server
}

fn expected_message(code: &str, name: &str) -> String {
    match code {
        "unused-import" => format!("`{name}` is imported but never used"),
        "unused-declaration" | "unused-variable" => {
            format!("`{name}` is declared but never used")
        }
        "unused-parameter" => format!("parameter `{name}` is never used"),
        "unused-type-parameter" => format!("type parameter `{name}` is never used"),
        "unused-member" => format!("private member `{name}` is never used"),
        other => panic!("unexpected unused diagnostic code `{other}`"),
    }
}

fn unused_hints(uri: &str, source: &str, diagnostics: &[Value]) -> Vec<Hint> {
    let line_index = LineIndex::new(source);
    let mut hints = Vec::new();
    for diagnostic in diagnostics {
        let Some(code) = diagnostic["code"]
            .as_str()
            .filter(|code| UNUSED_CODES.contains(code))
        else {
            continue;
        };
        assert_eq!(diagnostic["severity"], 4, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["tags"], json!([1]), "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["source"], "tsp", "diagnostic: {diagnostic}");
        let start =
            Position::from_json(&diagnostic["range"]["start"]).expect("unused hint start position");
        let end =
            Position::from_json(&diagnostic["range"]["end"]).expect("unused hint end position");
        let start = line_index.offset(source, start) as usize;
        let end = line_index.offset(source, end) as usize;
        let name = source[start..end].to_string();
        assert!(
            !name.is_empty() && !name.contains(char::is_whitespace),
            "unused hint must cover one identifier for {uri}, got {name:?} in {diagnostic}"
        );
        let message = diagnostic["message"]
            .as_str()
            .expect("unused hint message")
            .to_string();
        assert_eq!(
            message,
            expected_message(code, &name),
            "unexpected message for {uri}: {diagnostic}"
        );
        hints.push(Hint {
            code: code.to_string(),
            name,
            message,
        });
    }
    hints.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.code.cmp(&right.code))
    });
    hints
}

fn hints_for(uri: &str, source: &str) -> Vec<Hint> {
    let mut server = new_server();
    let diagnostics = open(&mut server, uri, source);
    unused_hints(uri, source, &diagnostics)
}

fn assert_hints(uri: &str, source: &str, expected: &[(&str, &str)]) {
    let hints = hints_for(uri, source);
    let mut expected: Vec<Hint> = expected
        .iter()
        .map(|(name, code)| Hint {
            code: (*code).to_string(),
            name: (*name).to_string(),
            message: expected_message(code, name),
        })
        .collect();
    expected.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.code.cmp(&right.code))
    });
    assert_eq!(hints, expected, "unexpected unused hints for {uri}");
}

#[test]
fn unused_imports_are_per_binding_and_ignore_reexports_and_side_effects() {
    let mut server = new_server();
    let dep_uri = "tsp://workspace/unused_import_dep.tsp";
    let dep_source = "\
export default function defaultExport(): Int {
  return 1
}
export function namedExport(value: Int): Int {
  return value
}
";
    let _ = open(&mut server, dep_uri, dep_source);

    let uri = "tsp://workspace/unused_imports.tsp";
    let source = r#"import { Int, Error as UsedAlias, Throws, String as UnusedAlias } from "std"
import { Error } from "std"
import type { Promise as UnusedType } from "std/async"
import DefaultUnused, { namedExport } from "./unused_import_dep"
import * as UnusedNamespace from "std"
import * as UsedNamespace from "std"
import "./unused_import_dep"
import { Int as AliasedUsed } from "std"
export { Int as Reexported } from "std"

export class CustomError extends UsedAlias {}
export const namespaceValue: UsedNamespace.Int = 1

export async function run(value: Int): Promise<Int, void> {
  const other: AliasedUsed = value
  return namedExport(other)
}
"#;
    let diagnostics = open(&mut server, uri, source);
    let hints = unused_hints(uri, source, &diagnostics);
    let pairs: Vec<(&str, &str)> = hints
        .iter()
        .map(|hint| (hint.name.as_str(), hint.code.as_str()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("DefaultUnused", "unused-import"),
            ("Error", "unused-import"),
            ("Throws", "unused-import"),
            ("UnusedAlias", "unused-import"),
            ("UnusedNamespace", "unused-import"),
            ("UnusedType", "unused-import"),
        ],
        "unexpected import hints; diagnostics: {diagnostics:#?}"
    );
}

#[test]
fn unused_declarations_cover_private_kinds_recursion_and_export_exemptions() {
    let source = r#"import { Node } from "std/ast"

function unusedFunction(): Int { return 1 }
async function unusedAsync() { return 1 }
function* unusedGenerator() { yield 1 }
class UnusedClass {}
interface UnusedInterface { read(): Int }
effect UnusedEffect { ask(): Int }
enum UnusedEnum { A }
type UnusedAlias = Int
type UnusedBlock { return Int; }
namespace UnusedNamespace {}
export namespace ExportedNamespace {
  function privateNamespaceFunction(): Int { return 1 }
  export function exportedNamespaceFunction(): Int { return 2 }
}
annotation UnusedAnnotation {}
macro UnusedMacro(node: Node): Node { return node }

function recursive(value: Int): Int {
  if (value <= 0) { return 0 }
  return recursive(value - 1)
}
type RecursiveType = Int | RecursiveType[]

export function exportedFunction(): Int { return 1 }
function localExported(): Int { return 2 }
export { localExported as surface }
export default function defaulted(): Int { return 3 }

declare global {
  function ambientGlobal(value: Int): void
}
"#;
    assert_hints(
        "tsp://workspace/unused_declarations.tsp",
        source,
        &[
            ("unusedFunction", "unused-declaration"),
            ("unusedAsync", "unused-declaration"),
            ("unusedGenerator", "unused-declaration"),
            ("UnusedClass", "unused-declaration"),
            ("UnusedInterface", "unused-declaration"),
            ("UnusedEffect", "unused-declaration"),
            ("UnusedEnum", "unused-declaration"),
            ("UnusedAlias", "unused-declaration"),
            ("UnusedBlock", "unused-declaration"),
            ("UnusedNamespace", "unused-declaration"),
            ("privateNamespaceFunction", "unused-declaration"),
            ("UnusedAnnotation", "unused-declaration"),
            ("UnusedMacro", "unused-declaration"),
            ("recursive", "unused-declaration"),
            ("RecursiveType", "unused-declaration"),
        ],
    );
}

#[test]
fn unused_variables_handle_destructuring_and_side_effect_exemptions() {
    let source = r#"import { Inject, Provide } from "std"
import { Promise } from "std/async"

interface Contract { value: Int }
class Impl implements Contract { value: Int = 1 }
class SyncResource { dispose(): void {} }
class AsyncResource { async dispose(): Promise<void> {} }

@Provide const provided: Contract = new Impl()
using activeResource = new SyncResource()
await using asyncResource = new AsyncResource()

export function exercise(): Int {
  @Inject const unusedInject: Contract
  const unusedConst = 1
  let unusedLet = 2
  const [usedElement, unusedElement] = [1, 2]
  const [_, _ignored, ...unusedRest] = [3, 4, 5]
  const _ignoredConst = 6
  return usedElement
}
"#;
    assert_hints(
        "tsp://workspace/unused_variables.tsp",
        source,
        &[
            ("unusedInject", "unused-variable"),
            ("unusedConst", "unused-variable"),
            ("unusedLet", "unused-variable"),
            ("unusedElement", "unused-variable"),
            ("unusedRest", "unused-variable"),
        ],
    );
}

#[test]
fn unused_parameters_cover_executable_scopes_and_exempt_signature_only_shapes() {
    let source = r#"import { Inject } from "std"

effect Ask {
  confirm(prompt: String): Boolean
}

export enum Pair {
  First(value: Int),
  Second(value: Int)
}

export function functionParams(unusedFunctionParam: Int, _ignoredFunctionParam: Int): Int {
  return 1
}

export class ParameterClass {
  method(unusedMethodParam: Int): Int { return 1 }
  constructor(
    unusedConstructorParam: Int,
    public exposedProperty: Int,
    readonly readonlyProperty: Int
  ) {}
}

export const arrow = (unusedArrowParam: Int, _ignoredArrowParam: Int): Int => 1
export const shorthandArrow = unusedShorthandParam => 1
export const usedShorthandArrow = usedShorthandParam => usedShorthandParam

export function ordinaryCatch(): Int {
  try {
    return 1
  } catch (unusedCatch) {
    return 2
  } catch (_ignoredCatch) {
    return 3
  }
}

export function effectCatch(): Int {
  @Inject const ask: Ask
  try {
    return ask.confirm("ready") ? 1 : 0
  } catch (Ask.confirm(unusedPrompt), unusedContext) {
    return 2
  }
}

export function usedEffectCatch(): Int {
  @Inject const ask: Ask
  try {
    return ask.confirm("ready") ? 1 : 0
  } catch (Ask.confirm(_ignoredPrompt), context) {
    context.resume(1)
    return 2
  }
}

export function matchBindings(pair: Pair): Int {
  return match (pair) {
    Pair.First(unusedMatch) => 0,
    Pair.Second(usedMatch) => usedMatch
  }
}

export interface Contract {
  serve(unusedContractParam: Int): Int
}

export class Service implements Contract {
  serve(unusedImplementationParam: Int): Int { return 1 }
}

export abstract class Base {
  abstract work(unusedAbstractParam: Int): Int
}

export class Derived extends Base {
  work(unusedOverrideParam: Int): Int { return 1 }
}

export interface Signature {
  method(unusedInterfaceMethod: Int): Int
  (unusedCallSignature: Int): Int
  new (unusedConstructSignature: Int): Signature
}

export abstract class AbstractMembers {
  abstract read(unusedAbstractMethod: Int): Int
}

export class Overloads {
  method(unusedMethodOverload: Int): Int;
  method(usedMethod: Int): Int { return usedMethod }
}

export function overloaded(unusedFunctionOverload: Int): Int;
export function overloaded(value: Int): Int { return value }
"#;
    assert_hints(
        "tsp://workspace/unused_parameters.tsp",
        source,
        &[
            ("unusedFunctionParam", "unused-parameter"),
            ("unusedMethodParam", "unused-parameter"),
            ("unusedConstructorParam", "unused-parameter"),
            ("unusedArrowParam", "unused-parameter"),
            ("unusedShorthandParam", "unused-parameter"),
            ("unusedCatch", "unused-parameter"),
            ("unusedPrompt", "unused-parameter"),
            ("unusedContext", "unused-parameter"),
            ("unusedMatch", "unused-parameter"),
        ],
    );
}

#[test]
fn unused_type_parameters_respect_underscore_exemption() {
    let source = r#"export function generic<UnusedGeneric, UsedGeneric>(value: UsedGeneric): UsedGeneric {
  return value
}
export type Alias<UnusedAliasGeneric> = Int
export interface Box<UnusedBoxGeneric, Kept> { value: Kept }
export class Holder<UnusedHolderGeneric> { size: Int = 0 }
export type Ignored<_T> = Int
"#;
    assert_hints(
        "tsp://workspace/unused_type_parameters.tsp",
        source,
        &[
            ("UnusedGeneric", "unused-type-parameter"),
            ("UnusedAliasGeneric", "unused-type-parameter"),
            ("UnusedBoxGeneric", "unused-type-parameter"),
            ("UnusedHolderGeneric", "unused-type-parameter"),
        ],
    );
}

#[test]
fn private_members_are_precise_and_do_not_exempt_underscore_names() {
    let source = r#"export class PrivateBox {
  private deadField: Int = 0
  private _cache: Int = 0
  private usedField: Int = 0
  private usedByOther: Int = 0
  private static deadStatic: Int = 0
  private static usedStatic: Int = 0
  public publicField: Int = 0
  protected protectedField: Int = 0

  private deadMethod(): Int { return this.deadMethod() }
  private usedMethod(): Int { return 1 }
  private get deadGet(): Int { return 1 }
  private get usedGet(): Int { return 2 }
  private set deadSet(_value: Int) {}
  private set usedSet(_value: Int) {}

  run(): Int {
    const other = new PrivateBox()
    this.usedSet = 1
    return this.usedField + this.usedMethod() + this.usedGet
      + other.usedByOther + PrivateBox.usedStatic
  }
}
"#;
    assert_hints(
        "tsp://workspace/unused_private_members.tsp",
        source,
        &[
            ("deadField", "unused-member"),
            ("_cache", "unused-member"),
            ("deadStatic", "unused-member"),
            ("deadMethod", "unused-member"),
            ("deadGet", "unused-member"),
            ("deadSet", "unused-member"),
        ],
    );
}

#[test]
fn declaration_files_syntax_errors_and_inactive_regions_do_not_emit_unused_hints() {
    let unused_declaration = r#"import { Throws } from "std"
const deadValue = 1
function deadFunction(unusedParam: Int): Int { return unusedParam }
"#;
    assert_hints(
        "tsp://workspace/unused_symbols.d.tsp",
        unused_declaration,
        &[],
    );

    let syntax_error = r#"import { Int } from "std"
function broken( {
  const deadValue = 1
}
"#;
    let mut server = new_server();
    let broken_uri = "tsp://workspace/unused_syntax_error.tsp";
    let broken_diagnostics = open(&mut server, broken_uri, syntax_error);
    assert!(
        broken_diagnostics.iter().any(|diagnostic| {
            diagnostic["severity"] == 1
                && diagnostic["code"]
                    .as_str()
                    .is_some_and(|code| code.starts_with("E1"))
        }),
        "fixture must contain a syntax error: {broken_diagnostics:#?}"
    );
    assert!(
        unused_hints(broken_uri, syntax_error, &broken_diagnostics).is_empty(),
        "syntax-error files must not emit unused hints"
    );

    let inactive_source = r#"import { Platform, PlatformTarget } from "std"
@Platform(PlatformTarget.Windows)
const windowsOnly = 1
@Platform(PlatformTarget.Linux)
const linuxOnly = 2
@Platform(PlatformTarget.MacOS)
const macOnly = 3
"#;
    let expected_name = if cfg!(target_os = "windows") {
        Some("windowsOnly")
    } else if cfg!(target_os = "macos") {
        Some("macOnly")
    } else if cfg!(target_os = "linux") {
        Some("linuxOnly")
    } else {
        None
    };
    let expected: Vec<(&str, &str)> = expected_name
        .into_iter()
        .map(|name| (name, "unused-variable"))
        .collect();
    assert_hints(
        "tsp://workspace/unused_inactive_regions.tsp",
        inactive_source,
        &expected,
    );
}

#[test]
fn macro_expansions_keep_referenced_imports_and_declarations_live() {
    let source = r#"import { FunctionDeclaration, Node } from "std/ast"
import type { String } from "std"

function macroUsedFunction(): Int { return 1 }
const macroUsedValue: Int = 2
type MacroUsedType = Int

macro addGenerated(fn: FunctionDeclaration): Node {
  fn.getIdentifier()
  return quote {
    export function generated(label: String): Int {
      const local: MacroUsedType = macroUsedValue
      return macroUsedFunction() + local
    }
  }
}

@addGenerated
export function anchor(): Int { return 0 }
"#;
    assert_hints("tsp://workspace/unused_macro_consumers.tsp", source, &[]);
}

fn find_hint(diagnostics: &[Value], name: &str) -> Value {
    diagnostics
        .iter()
        .find(|diagnostic| {
            diagnostic["message"]
                .as_str()
                .is_some_and(|message| message.contains(&format!("`{name}`")))
                && diagnostic["severity"] == 4
        })
        .unwrap_or_else(|| panic!("missing unused hint for `{name}` in {diagnostics:#?}"))
        .clone()
}

fn quick_fix(
    server: &mut LspServer,
    uri: &str,
    source: &str,
    diagnostics: &[Value],
    hint_name: &str,
    title: &str,
) -> Value {
    let hint = find_hint(diagnostics, hint_name);
    let response = request(
        server,
        200,
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": uri },
            "range": hint["range"],
            "context": { "diagnostics": diagnostics },
        }),
    );
    let actions = response.as_array().expect("code actions array");
    actions
        .iter()
        .find(|action| action["title"] == title)
        .unwrap_or_else(|| {
            panic!("missing quick fix `{title}` for {source}; actions: {response:#?}")
        })
        .clone()
}

fn apply_action(source: &str, uri: &str, action: &Value) -> String {
    assert_eq!(action["kind"], "quickfix", "action: {action}");
    let edits = action["edit"]["changes"][uri]
        .as_array()
        .unwrap_or_else(|| panic!("missing edits for {uri}: {action:#?}"));
    assert_eq!(edits.len(), 1, "expected one edit: {action:#?}");
    let edit = &edits[0];
    let line_index = LineIndex::new(source);
    let start = line_index.offset(
        source,
        Position::from_json(&edit["range"]["start"]).expect("edit start"),
    ) as usize;
    let end = line_index.offset(
        source,
        Position::from_json(&edit["range"]["end"]).expect("edit end"),
    ) as usize;
    let replacement = edit["newText"].as_str().expect("edit replacement");
    format!("{}{}{}", &source[..start], replacement, &source[end..])
}

#[test]
fn unused_import_quick_fixes_remove_lines_or_only_the_dead_specifier() {
    let single_uri = "tsp://workspace/unused_fix_single_import.tsp";
    let single_source = "\
import { Throws } from \"std\"
export function run(): Int { return 1 }
";
    let mut server = new_server();
    let diagnostics = open(&mut server, single_uri, single_source);
    let action = quick_fix(
        &mut server,
        single_uri,
        single_source,
        &diagnostics,
        "Throws",
        "Remove unused import `Throws`",
    );
    assert_eq!(
        apply_action(single_source, single_uri, &action),
        "export function run(): Int { return 1 }\n"
    );

    let multi_uri = "tsp://workspace/unused_fix_multi_import.tsp";
    let multi_source = "\
import { Int, Throws, Error } from \"std\"
export class CustomError extends Error {}
export function run(value: Int): Int { return value }
";
    let mut server = new_server();
    let diagnostics = open(&mut server, multi_uri, multi_source);
    let action = quick_fix(
        &mut server,
        multi_uri,
        multi_source,
        &diagnostics,
        "Throws",
        "Remove unused import `Throws`",
    );
    assert_eq!(
        apply_action(multi_source, multi_uri, &action),
        "\
import { Int, Error } from \"std\"
export class CustomError extends Error {}
export function run(value: Int): Int { return value }
"
    );

    let first_uri = "tsp://workspace/unused_fix_first_import.tsp";
    let first_source = "\
import { Throws, Int, Error } from \"std\"
export class CustomError extends Error {}
export function run(value: Int): Int { return value }
";
    let mut server = new_server();
    let diagnostics = open(&mut server, first_uri, first_source);
    let action = quick_fix(
        &mut server,
        first_uri,
        first_source,
        &diagnostics,
        "Throws",
        "Remove unused import `Throws`",
    );
    assert_eq!(
        apply_action(first_source, first_uri, &action),
        "\
import { Int, Error } from \"std\"
export class CustomError extends Error {}
export function run(value: Int): Int { return value }
"
    );

    let all_uri = "tsp://workspace/unused_fix_all_imports.tsp";
    let all_source = "\
import { String, Throws } from \"std\"
export function run(): Int { return 1 }
";
    let mut server = new_server();
    let diagnostics = open(&mut server, all_uri, all_source);
    let action = quick_fix(
        &mut server,
        all_uri,
        all_source,
        &diagnostics,
        "Throws",
        "Remove unused import `Throws`",
    );
    assert_eq!(
        apply_action(all_source, all_uri, &action),
        "export function run(): Int { return 1 }\n"
    );

    let dep_uri = "tsp://workspace/unused_fix_dep.tsp";
    let dep_source = "\
export default function helper(): Int { return 1 }
export function named(value: Int): Int { return value }
";
    let default_uri = "tsp://workspace/unused_fix_default_import.tsp";
    let default_source = "\
import UnusedDefault, { named } from \"./unused_fix_dep\"
export function run(value: Int): Int { return named(value) }
";
    let mut server = new_server();
    let _ = open(&mut server, dep_uri, dep_source);
    let diagnostics = open(&mut server, default_uri, default_source);
    let action = quick_fix(
        &mut server,
        default_uri,
        default_source,
        &diagnostics,
        "UnusedDefault",
        "Remove unused import `UnusedDefault`",
    );
    assert_eq!(
        apply_action(default_source, default_uri, &action),
        "\
import { named } from \"./unused_fix_dep\"
export function run(value: Int): Int { return named(value) }
"
    );

    let namespace_uri = "tsp://workspace/unused_fix_namespace_import.tsp";
    let namespace_source = "\
import * as UnusedNamespace from \"./unused_fix_dep\"
export function run(): Int { return 1 }
";
    let mut server = new_server();
    let _ = open(&mut server, dep_uri, dep_source);
    let diagnostics = open(&mut server, namespace_uri, namespace_source);
    let action = quick_fix(
        &mut server,
        namespace_uri,
        namespace_source,
        &diagnostics,
        "UnusedNamespace",
        "Remove unused import `UnusedNamespace`",
    );
    assert_eq!(
        apply_action(namespace_source, namespace_uri, &action),
        "export function run(): Int { return 1 }\n"
    );
}

#[test]
fn unused_parameter_quick_fix_prefixes_the_declaration_span() {
    let uri = "tsp://workspace/unused_fix_parameter.tsp";
    let source = "\
export function run(unusedParam: Int): Int {
  return 1
}
";
    let mut server = new_server();
    let diagnostics = open(&mut server, uri, source);
    let action = quick_fix(
        &mut server,
        uri,
        source,
        &diagnostics,
        "unusedParam",
        "Prefix `unusedParam` with `_`",
    );
    assert_eq!(
        apply_action(source, uri, &action),
        "\
export function run(_unusedParam: Int): Int {
  return 1
}
"
    );
}
