//! Cursor-oriented completion matrix.  Each case is intentionally a complete
//! document so the cursor exercises the same didOpen/completion path as an IDE.

use serde_json::{json, Value};
use tsp_lsp::{position::LineIndex, LspServer};

/// Cursor marker used by matrix cases whose source itself contains `|`
/// (union types, logical operators).  The plain `|` marker stays supported
/// for backwards compatibility with the older tests.
const CURSOR: char = '‸';

fn complete_at(source_with_cursor: &str) -> Vec<Value> {
    let (source, cursor) = if let Some(cursor) = source_with_cursor.find(CURSOR) {
        (source_with_cursor.replace(CURSOR, ""), cursor)
    } else {
        let cursor = source_with_cursor.find('|').expect("cursor marker");
        (source_with_cursor.replace('|', ""), cursor)
    };
    let mut server = LspServer::with_stdlib_dir(Some(
        std::fs::canonicalize(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../stdlib"),
        )
        .unwrap(),
    ));
    server.handle_message(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}));
    let uri = "tsp://workspace/completion-matrix.tsp";
    server.handle_message(json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"tsp","version":1,"text":source}}}));
    let line_index = LineIndex::new(&source);
    let position = line_index.position(&source, cursor as u32);
    let response = server.handle_message(json!({"jsonrpc":"2.0","id":2,"method":"textDocument/completion","params":{"textDocument":{"uri":uri},"position":position.to_json()}}));
    response
        .into_iter()
        .find(|m| m.get("id") == Some(&json!(2)))
        .unwrap()["result"]["items"]
        .as_array()
        .unwrap()
        .clone()
}

fn labels(source: &str) -> Vec<String> {
    complete_at(source)
        .into_iter()
        .filter_map(|item| item["label"].as_str().map(str::to_owned))
        .collect()
}

fn has(source: &str, expected: &[&str]) {
    let labels = labels(source);
    for item in expected {
        assert!(
            labels.iter().any(|label| label == item),
            "missing {item}: {labels:?}"
        );
    }
}

#[test]
fn qualified_type_and_merged_namespace_matrix() {
    has(
        "const count: Int.| = 42",
        &["Int8", "Int16", "Int32", "UInt8", "UInt16", "UInt32"],
    );
    has("const count: Int.U| = 42", &["UInt8", "UInt16", "UInt32"]);
    has("function f(x: RegExp.|) {}", &["Match"]);
    has(
        "namespace Outer { export namespace Inner { export class Item {} } }\nconst x: Outer.| = 1",
        &["Inner"],
    );
    has("namespace Outer { export namespace Inner { export class Item {} } }\nconst x: Outer.Inner.| = 1", &["Item"]);
    has("const xs: Array<Int.|> = []", &["Int8", "UInt8"]);
    has("function f(): Int.| { return 0 }", &["Int8"]);
    has("const x = 1 as Int.|", &["Int8"]);
    has(
        "namespace Ns { export class Foo {} }\nclass A extends Ns.| {}",
        &["Foo"],
    );
}

#[test]
fn type_filtering_does_not_break_value_positions() {
    let type_labels = labels("class User {}\nlet value = 1\nconst x: | = 1");
    assert!(type_labels.iter().any(|x| x == "Int") && type_labels.iter().any(|x| x == "User"));
    assert!(!type_labels
        .iter()
        .any(|x| x == "while" || x == "return" || x == "value"));
    has(
        "let value = 1\nconst flag = true\nconst x = flag ? 1 : |",
        &["value", "flag"],
    );
    has("let value = 1\nconst o = { a: | }", &["value"]);
}

#[test]
fn import_annotation_member_and_suppression_matrix() {
    has(
        "import { | } from \"std/collections\"",
        &["Array", "Map", "Set"],
    );
    has("import { Array } from \"std/|\"", &["std/collections"]);
    has("annotation MyAnnotation {}\n@|", &["MyAnnotation"]);
    has(
        "class S { match() {} matchAll() {} }\nlet s: S\ns.m|",
        &["match", "matchAll"],
    );
    has("enum Color { Red }\nconst c = Color.|", &["Red"]);
    has(
        "namespace Ns { export const x = 1 }\nconst y = Ns.|",
        &["x"],
    );
    has("class C { f() { this.| } }", &["f"]);
    has(
        "class Base { f() {} }\nclass C extends Base { g() { super.| } }",
        &["f"],
    );
    has("enum Color { Red }\nmatch (Color.Red) { .| }", &["Red"]);
    assert!(labels("// Int.|").is_empty());
    assert!(labels("/* | */").is_empty());
    assert!(labels("const s = \"Int.|\"").is_empty());
    has("let local = 1\nconst s = `${|}`", &["local"]);
}

#[test]
fn keyword_hygiene_covers_every_syntactic_context() {
    for source in [
        "const |",
        "const m|",
        "let my|",
        "function |",
        "function foo|",
        "function* |",
        "class |",
        "interface |",
        "enum |",
        "type |",
        "namespace |",
        "macro |",
        "annotation |",
        "function f(|) {}",
        "function f(a: Int, |) {}",
        "class C { m(|) {} }",
        "enum Color { | }",
        "enum Color { Red, | }",
    ] {
        let actual = labels(source);
        assert!(actual.is_empty(), "{source:?} leaked keywords: {actual:?}");
    }

    has("function f(a: |) {}", &["Int"]);
    has("function f(a: Int = |) {}", &["Int"]);
    has(
        "class C { | }",
        &[
            "private",
            "static",
            "constructor",
            "readonly",
            "async",
            "get",
            "set",
        ],
    );
    for keyword in [
        "while", "for", "return", "import", "macro", "if", "const", "let",
    ] {
        assert!(
            !labels("class C { | }").iter().any(|label| label == keyword),
            "class member leaked {keyword}"
        );
    }
    assert!(
        !labels("class C { let local = 1; | }")
            .iter()
            .any(|label| label == "local"),
        "class member leaked local symbol"
    );

    has("interface I { | }", &["readonly", "get", "set"]);
    for keyword in ["private", "static", "while", "return", "import", "macro"] {
        assert!(
            !labels("interface I { | }")
                .iter()
                .any(|label| label == keyword),
            "interface member leaked {keyword}"
        );
    }
    assert!(
        !labels("interface I { let local = 1; | }")
            .iter()
            .any(|label| label == "local"),
        "interface member leaked local symbol"
    );

    let block = labels("function f(): void { | }");
    for keyword in ["let", "const", "return", "if", "for", "while", "match"] {
        assert!(
            block.iter().any(|label| label == keyword),
            "missing {keyword}"
        );
    }
    for keyword in [
        "import",
        "export",
        "macro",
        "annotation",
        "namespace",
        "private",
        "static",
        "constructor",
        "else",
        "catch",
        "finally",
        "from",
        "of",
        "extends",
        "implements",
        "infer",
    ] {
        assert!(
            !block.iter().any(|label| label == keyword),
            "block leaked {keyword}"
        );
    }

    let root = labels("|");
    for keyword in [
        "import", "export", "function", "class", "macro", "const", "let",
    ] {
        assert!(
            root.iter().any(|label| label == keyword),
            "missing {keyword}"
        );
    }
    for keyword in [
        "return",
        "break",
        "continue",
        "private",
        "static",
        "constructor",
        "else",
        "catch",
        "finally",
        "from",
        "of",
        "extends",
        "implements",
    ] {
        assert!(
            !root.iter().any(|label| label == keyword),
            "root leaked {keyword}"
        );
    }

    let expression = labels("const x = \"a\" + ma|");
    for keyword in [
        "macro", "import", "while", "return", "class", "let", "const", "private",
    ] {
        assert!(
            !expression.iter().any(|label| label == keyword),
            "expression leaked {keyword}"
        );
    }
    assert!(labels("enum Color { Red = | }")
        .iter()
        .any(|label| label == "undefined"));
}

#[test]
fn stray_dots_and_invalid_receivers_do_not_fallback_to_lexical_completion() {
    assert!(labels(".|").is_empty());
    assert!(labels("let x = 1\n.|").is_empty());
    assert!(labels("const scale: Float = 2.|").is_empty());
    assert!(labels("const xs = [...|]").is_empty());
    assert!(labels("const a = [1, 2]\nconst b = [..|]").is_empty());
    assert!(labels("unknownSymbol.|").is_empty());
    assert!(labels("class Plain {}\nconst p: Plain.| = 1").is_empty());
    assert!(labels("const u: UnknownType.| = 1").is_empty());
    // CJK / full-width punctuation must never trigger lexical completion.
    assert!(labels("。|").is_empty());
    assert!(labels("let x = 1\n，|").is_empty());
    assert!(labels("let x = 1；|").is_empty());
    // Whitespace or newline after a previous member access is lexical, not member access.
    has(
        "class C { f() {} }\nlet c: C\nlet local = 1\nc.f\nloc|",
        &["local"],
    );
}

#[test]
fn completion_sort_text_prioritizes_locals_and_prelude_over_auto_imports() {
    let items = complete_at("const item = 1\nI|");
    let sort_of = |label: &str| -> String {
        items
            .iter()
            .find(|item| item["label"] == label)
            .and_then(|item| item["sortText"].as_str())
            .unwrap_or_else(|| panic!("missing `{label}` in {items:?}"))
            .to_string()
    };
    let item_sort = sort_of("item");
    let int_sort = sort_of("Int");
    let if_sort = sort_of("if");
    let ident_sort = sort_of("Identifier");
    assert!(item_sort < int_sort, "{item_sort} < {int_sort}");
    assert!(int_sort < if_sort, "{int_sort} < {if_sort}");
    assert!(if_sort < ident_sort, "{if_sort} < {ident_sort}");
}

#[test]
fn value_position_excludes_pure_interfaces_and_type_aliases() {
    let source = "\
interface IntSupplier { (): Int }
type IntAlias = Int
function demo(): void {
  I|
}
";
    let value_labels = labels(source);
    assert!(
        value_labels.contains(&"Int".to_string()),
        "{value_labels:?}"
    );
    assert!(
        !value_labels.contains(&"IntSupplier".to_string()),
        "pure interface leaked into value position: {value_labels:?}"
    );
    assert!(
        !value_labels.contains(&"IntAlias".to_string()),
        "type alias leaked into value position: {value_labels:?}"
    );
    // In a type position, both pure interfaces and type aliases MUST appear.
    let type_source = "\
interface IntSupplier { (): Int }
type IntAlias = Int
const f: I|
";
    has(type_source, &["Int", "IntSupplier", "IntAlias"]);
}

#[test]
fn macro_replaced_declaration_is_excluded_from_completions() {
    let source = "\
import { FunctionDeclaration, Node } from \"std/ast\"

macro renameFn(fn: FunctionDeclaration): Node {
  const prefix = \"function \"
  return quote {
    ${prefix}${fn.getIdentifier()?.getName()}449(): Int {
      return 449
    }
  }
}

@renameFn
function macroSeed(): Int {
  return 0
}

function demo(): void {
  const x = macroS|
}
";
    let items = labels(source);
    assert!(
        items.contains(&"macroSeed449".to_string()),
        "expected generated symbol `macroSeed449`: {items:?}"
    );
    assert!(
        !items.contains(&"macroSeed".to_string()),
        "macro-replaced symbol `macroSeed` should not appear in completions: {items:?}"
    );
}

/// Preamble shared by the exhaustive type/value matrix.  `IntSupplier` and
/// `IntTransform` are pure interfaces, so they must appear in type positions
/// (via `type_completions`) and never in value positions (via
/// `lexical_completions`).
const MATRIX_PREAMBLE: &str = "\
interface IntSupplier {
  (): Int
}

interface IntTransform {
  (value: Int): Int
}

class MyBox<T> {}

let value = 1
let other = 2
const flag = true
const a = 1
const b = 2
const count = 1
const v = 1
";

fn matrix_source(template: &str, prefix: &str) -> String {
    format!(
        "{MATRIX_PREAMBLE}{}",
        template.replace(CURSOR, &format!("{prefix}{CURSOR}"))
    )
}

/// Asserts both the empty-cursor and `IntT`-prefixed variants classify as a
/// bare type position.  The empty variant must offer both pure interfaces;
/// the prefixed variant must offer `IntTransform` and filter out
/// `IntSupplier`.  A bare type position never offers ordinary value locals
/// or statement keywords.
fn assert_type_position(template: &str) {
    let empty = labels(&matrix_source(template, ""));
    for expected in ["IntTransform", "IntSupplier"] {
        assert!(
            empty.iter().any(|label| label == expected),
            "missing {expected} in type position {template:?}: {empty:?}"
        );
    }
    assert!(
        !empty
            .iter()
            .any(|label| label == "while" || label == "value"),
        "value completion leaked into type position {template:?}: {empty:?}"
    );

    let prefixed = labels(&matrix_source(template, "IntT"));
    assert!(
        prefixed.iter().any(|label| label == "IntTransform"),
        "missing IntTransform in prefixed type position {template:?}: {prefixed:?}"
    );
    assert!(
        !prefixed.iter().any(|label| label == "IntSupplier"),
        "IntSupplier did not honor prefix in type position {template:?}: {prefixed:?}"
    );
    assert!(
        !prefixed
            .iter()
            .any(|label| label == "while" || label == "value"),
        "value completion leaked into prefixed type position {template:?}: {prefixed:?}"
    );
}

/// Asserts the cursor after `Int.` resolves members of the `Int` namespace
/// instead of falling back to value/lexical completion.
fn assert_qualified_type_position(template: &str, expected: &[&str]) {
    let labels = labels(&matrix_source(template, ""));
    for item in expected {
        assert!(
            labels.iter().any(|label| label == item),
            "missing {item} in qualified type position {template:?}: {labels:?}"
        );
    }
    for leaked in ["IntTransform", "IntSupplier", "while", "value"] {
        assert!(
            !labels.iter().any(|label| label == leaked),
            "{leaked} leaked into qualified type position {template:?}: {labels:?}"
        );
    }
}

/// Asserts a value position keeps lexical completion (locals/keywords are
/// offered) and never exposes the pure interfaces as type names.
fn assert_value_position(template: &str, expected: &[&str]) {
    let labels = labels(&matrix_source(template, ""));
    for item in expected {
        assert!(
            labels.iter().any(|label| label == item),
            "missing {item} in value position {template:?}: {labels:?}"
        );
    }
    for leaked in ["IntTransform", "IntSupplier"] {
        assert!(
            !labels.iter().any(|label| label == leaked),
            "{leaked} leaked into value position {template:?}: {labels:?}"
        );
    }
}

/// Same as `assert_value_position`, but inserts a typed prefix at the cursor
/// to mirror incremental typing (e.g. `val‸`).
fn assert_prefixed_value_position(template: &str, prefix: &str, expected: &str) {
    let labels = labels(&matrix_source(template, prefix));
    assert!(
        labels.iter().any(|label| label == expected),
        "missing {expected} in value position {template:?}/{prefix:?}: {labels:?}"
    );
    for leaked in ["IntTransform", "IntSupplier"] {
        assert!(
            !labels.iter().any(|label| label == leaked),
            "{leaked} leaked into value position {template:?}/{prefix:?}: {labels:?}"
        );
    }
}

#[test]
fn type_position_matrix_covers_grammar() {
    // 1. Type alias RHS.
    assert_type_position("type A = ‸");
    assert_type_position("export type A<T> = ‸");
    assert_type_position("type A = ‸\nconst after = 1");
    assert_qualified_type_position("type A = Int.‸", &["Int8", "Int16", "Int32", "UInt8"]);

    // 2. Variable / parameter / class-field / interface-field annotations.
    assert_type_position("const x: ‸");
    assert_qualified_type_position("const x: Int.‸ = 1", &["Int8", "UInt8"]);
    assert_type_position("function f(a: ‸, b?: IntT) {}");
    assert_type_position("function f(a: Int, b?: ‸) {}");
    assert_qualified_type_position("function f(a: Int.‸) {}", &["Int8"]);
    assert_type_position("class C { field: ‸; prop?: IntT }");
    assert_type_position("class C { field: Int; prop?: ‸ }");
    assert_qualified_type_position("class C { field: Int.‸ }", &["Int8"]);
    assert_type_position("interface I { prop: ‸; other: IntT }");
    assert_type_position("interface I { prop: Int; other: ‸ }");
    assert_qualified_type_position("interface I { prop: Int.‸ }", &["Int8"]);

    // 3. Return types.
    assert_type_position("function f(): ‸");
    assert_type_position("function f(a: Int): ‸");
    assert_qualified_type_position("function f(): Int.‸", &["Int8"]);
    assert_type_position("class C { m(): ‸ {} }");
    assert_qualified_type_position("class C { m(): Int.‸ {} }", &["Int8"]);
    assert_type_position("interface I { m(): ‸ }");
    assert_qualified_type_position("interface I { m(): Int.‸ }", &["Int8"]);
    assert_type_position("const g = (a: Int): ‸ => a");
    // A standalone parenthesized arrow after the previous statement's newline
    // must not be read as a call on the previous line's literal.
    assert_type_position(";\n(a: Int): ‸ => a");
    assert_qualified_type_position("const g = (a: Int): Int.‸ => a", &["Int8"]);

    // 4. Inheritance & constraints.
    assert_type_position("class A extends ‸ {}");
    assert_type_position("class A extends Base implements ‸ {}");
    assert_type_position("class A implements Foo, ‸ {}");
    assert_type_position("interface A extends Foo, ‸ {}");
    assert_type_position("function f<T extends ‸>(x: T) {}");
    assert_type_position("type Box<T = ‸> = T");
    assert_qualified_type_position("class A extends Int.‸ {}", &["Int8"]);
    assert_qualified_type_position("class A implements Int.‸ {}", &["Int8"]);
    assert_qualified_type_position("interface A extends Int.‸ {}", &["Int8"]);
    assert_qualified_type_position("function f<T extends Int.‸>() {}", &["Int8"]);
    assert_qualified_type_position("type Box<T = Int.‸> = T", &["Int8"]);

    // 5. Type operators.
    assert_type_position("const x = 1 as ‸");
    assert_qualified_type_position("const x = 1 as Int.‸", &["Int8"]);
    assert_type_position("const x = 1 satisfies ‸");
    assert_qualified_type_position("const x = 1 satisfies Int.‸", &["Int8"]);
    assert_type_position("const x: readonly ‸");
    assert_qualified_type_position("const x: readonly Int.‸", &["Int8"]);
    assert_type_position("type K = keyof ‸");
    assert_qualified_type_position("type K = keyof Int.‸", &["Int8"]);

    // 6. Compound type combinators, recursively inside every type position.
    assert_type_position("type U = String | ‸");
    assert_type_position("const x: String | ‸ = \"\"");
    assert_type_position("type I = Int & ‸");
    assert_type_position("const x: Int & ‸ = 1");
    assert_type_position("const x: Array<‸> = []");
    assert_type_position("const m: Map<String, ‸> = new Map()");
    assert_type_position("const b: MyBox<‸>");
    assert_qualified_type_position("const z: Array<Int.‸>", &["Int8", "UInt8"]);
    assert_type_position("const t: [String, ‸] = [\"\", 1]");
    assert_qualified_type_position("const t: [String, Int.‸]", &["Int8"]);
    assert_type_position("type F = (a: Int) => ‸");
    assert_type_position("const x: (‸)");
    assert_qualified_type_position("const x: (Int.‸)", &["Int8"]);
    assert_type_position("type X = Array<String | ‸>");
    assert_type_position("const x: Map<String, Array<‸>> = new Map()");

    // 7. Type pattern in `match`.
    assert_type_position("match (v) { (x: ‸) => 1 }");
    assert_qualified_type_position("match (v) { (x: Int.‸) => 1 }", &["Int8"]);

    // 8. For-loop declarations, catch type patterns, and generic arrow
    // type parameters (also `TypeNode` positions in `grammar.ebnf`).
    assert_type_position("for (let i: ‸ = 0; i < 10; i = i + 1) {}");
    assert_type_position("for (let item: ‸ of items) {}");
    assert_type_position("for (const [key, item]: ‸ of entries) {}");
    assert_qualified_type_position("for (let i: Int.‸ = 0; i < 10; i = i + 1) {}", &["Int8"]);
    assert_type_position("try {} catch ((e: ‸)) {}");
    assert_qualified_type_position("try {} catch ((e: Int.‸)) {}", &["Int8"]);
    assert_type_position("const fn = <T extends ‸>(x: T) => x");
    assert_type_position("const fn = async <T extends ‸>(x: T) => x");
    assert_qualified_type_position("const fn = <T extends Int.‸>(x: T) => x", &["Int8"]);

    // Qualified `Int.I` / `Int.U` prefixes keep the same type-position
    // classification as bare `Int.` across representative contexts.
    assert_qualified_type_position("type A = Int.I‸", &["Int8", "Int16", "Int32"]);
    assert_qualified_type_position("const count: Int.U‸ = 42", &["UInt8", "UInt16", "UInt32"]);
    assert_qualified_type_position("function f(): Int.I‸", &["Int8", "Int16"]);
    assert_qualified_type_position("const x = 1 as Int.I‸", &["Int8", "Int16"]);
    assert_qualified_type_position("const z: Array<Int.I‸>", &["Int8", "Int16"]);
    assert_qualified_type_position("const t: [String, Int.I‸]", &["Int8", "Int16"]);
}

#[test]
fn value_position_matrix_never_classifies_as_type() {
    // 1. Ternary operator: `:` after `?` is a value branch, not an annotation.
    assert_value_position("const x = flag ? 1 : ‸", &["value", "true"]);
    assert_prefixed_value_position("const x = flag ? 1 : ‸", "val", "value");
    assert_value_position("const x = flag ? (b ? 1 : ‸) : 2", &["value"]);

    // 2. Object literal property values.
    assert_value_position("const o = { a: ‸ }", &["value", "true"]);
    assert_prefixed_value_position("const o = { a: ‸ }", "val", "value");

    // 3. Binary comparisons: `<` must not open generic type arguments.
    assert_value_position("if (count < ‸) {}", &["value", "true"]);
    assert_prefixed_value_position("const cmp = a < ‸", "val", "value");

    // 4. Bitwise / logical operators in value expressions.
    assert_prefixed_value_position("const bw = a | ‸", "val", "value");
    assert_prefixed_value_position("const band = a & ‸", "val", "value");
    assert_prefixed_value_position("const lor = a || ‸", "val", "value");
    assert_prefixed_value_position("const land = a && ‸", "val", "value");

    // 5. Ordinary statement / expression inside a function body.
    assert_value_position("function demo(): void {\n  ‸\n}", &["value", "while"]);
    assert_prefixed_value_position("function demo(): void {\n  ‸\n}", "val", "value");
    // Pure interfaces/type aliases must never appear in value position.
    let body_interface = labels(&matrix_source("function demo(): void {\n  IntT‸\n}", ""));
    assert!(
        !body_interface.iter().any(|label| label == "IntTransform"),
        "pure interface leaked into function body value position: {body_interface:?}"
    );

    // 6. Arrow function body after `=>` in a value expression.
    assert_value_position("const f = (x: Int) => ‸", &["value", "true"]);
    assert_prefixed_value_position("const f = (x: Int) => ‸", "val", "value");

    // Expression operands (e.g. after `+`) must not suggest declaration/statement
    // keywords such as `macro`, `while`, or `import`.
    let expr_kw = labels(&matrix_source("const s = \"x\" + ma‸", ""));
    assert!(
        !expr_kw.iter().any(|label| label == "macro"),
        "declaration keyword `macro` leaked into expression operand: {expr_kw:?}"
    );
    assert!(
        expr_kw.iter().any(|label| label == "match"),
        "expression keyword `match` should remain available in expressions: {expr_kw:?}"
    );

    // Loop expressions after a for-loop declaration annotation, generic arrow
    // bodies, and catch guards remain value positions.
    assert_prefixed_value_position("for (let i: Int = 0; i < ‸; i = i + 1) {}", "val", "value");
    assert_prefixed_value_position("for (let item: Int of ‸) {}", "val", "value");
    assert_prefixed_value_position("for (let item: Int in ‸) {}", "val", "value");
    assert_prefixed_value_position("const fn = <T extends Int>(x: T) => ‸", "val", "value");
    assert_prefixed_value_position("try {} catch ((e: Int)) if (e < ‸) {}", "val", "value");

    // 7. Stray dots, floats, spread, CJK punctuation, comments and strings
    // keep their existing suppression behavior.
    assert!(labels(&matrix_source(".‸", "")).is_empty());
    assert!(labels(&matrix_source("let local = 1\n.‸", "")).is_empty());
    assert!(labels(&matrix_source("const scale: Float = 2.‸", "")).is_empty());
    assert!(labels(&matrix_source("const xs = [...‸]", "")).is_empty());
    assert!(labels(&matrix_source("const b2 = [..‸]", "")).is_empty());
    assert!(labels(&matrix_source("‸", "。")).is_empty());
    assert!(labels(&matrix_source("‸", "，")).is_empty());
    assert!(labels(&matrix_source("‸", "；")).is_empty());
    assert!(labels(&matrix_source("// Int.‸", "")).is_empty());
    assert!(labels(&matrix_source("/* ‸ */", "")).is_empty());
    assert!(labels(&matrix_source("const s = \"Int.‸\"", "")).is_empty());
    // Qualified `Int.` in a type position still resolves the namespace, while
    // the same text inside a string/comment is suppressed.
    assert_qualified_type_position("const x: Int.‸ = 1", &["Int8"]);
}

#[test]
fn module_namespace_member_completion_formats_signatures_kinds_and_jsdoc() {
    let items = complete_at(
        "import * as Math from \"std/math\"\nexport function main(): void {\n  Math.‸\n}",
    );
    let item = |label: &str| {
        items
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("missing {label} in {items:?}"))
    };

    let absolute = item("absolute");
    let absolute_detail = absolute["detail"].as_str().expect("absolute detail");
    assert!(
        !absolute_detail.contains("unknown"),
        "detail leaked unknown: {absolute_detail}"
    );
    assert!(
        absolute_detail.starts_with("function absolute(value: Int): Int"),
        "unexpected absolute detail: {absolute_detail}"
    );
    assert!(
        absolute_detail.contains("(+1 overload)"),
        "missing overload count: {absolute_detail}"
    );
    assert_eq!(absolute["kind"], 3, "namespace function kind: {absolute}");
    assert_eq!(absolute["documentation"]["kind"], "markdown");
    let absolute_doc = absolute["documentation"]["value"]
        .as_str()
        .expect("absolute JSDoc");
    assert!(
        absolute_doc.contains("Returns the absolute value"),
        "unexpected absolute JSDoc: {absolute_doc}"
    );

    let arc_cosine = item("arcCosine");
    assert_eq!(
        arc_cosine["detail"], "function arcCosine(value: Float): Float",
        "unexpected arcCosine detail: {arc_cosine}"
    );
    assert_eq!(arc_cosine["kind"], 3, "arcCosine kind: {arc_cosine}");
    assert!(
        arc_cosine["documentation"]["value"]
            .as_str()
            .expect("arcCosine JSDoc")
            .contains("Computes the arccosine of a value."),
        "unexpected arcCosine JSDoc: {arc_cosine}"
    );

    let get_pi = item("getPi");
    assert_eq!(
        get_pi["detail"], "function getPi(): Float",
        "unexpected getPi detail: {get_pi}"
    );
    assert_eq!(get_pi["kind"], 3, "getPi kind: {get_pi}");
    assert!(
        get_pi["documentation"]["value"]
            .as_str()
            .expect("getPi JSDoc")
            .contains("Returns the ratio of a circle's circumference to its diameter."),
        "unexpected getPi JSDoc: {get_pi}"
    );
}

#[test]
fn module_namespace_member_completion_uses_declaration_kinds_and_signatures() {
    let items = complete_at(
        "import * as ProcessModule from \"std/process\"\nexport function main(): void {\n  ProcessModule.‸\n}",
    );
    let item = |label: &str| {
        items
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("missing {label} in {items:?}"))
    };

    let process = item("Process");
    assert_eq!(process["kind"], 7, "class member kind: {process}");
    assert_eq!(process["detail"], "class Process", "{process}");
    assert!(
        process["documentation"]["value"]
            .as_str()
            .expect("Process JSDoc")
            .contains("The current host process."),
        "unexpected Process JSDoc: {process}"
    );

    let console = item("Console");
    assert_eq!(console["kind"], 9, "namespace member kind: {console}");
    assert_eq!(console["detail"], "namespace Console", "{console}");
    assert!(
        console["documentation"]["value"]
            .as_str()
            .expect("Console JSDoc")
            .contains("Levelled diagnostic output"),
        "unexpected Console JSDoc: {console}"
    );
}

#[test]
fn ordinary_member_completion_keeps_method_field_kinds_and_adds_jsdoc() {
    let items = complete_at(
        "/** A 2D point. */\nclass Point {\n  /** Horizontal coordinate. */\n  x: Int = 0;\n  /** Distance from the origin. */\n  distance(): Int { return 0; }\n}\nconst point = Point();\npoint.‸",
    );
    let item = |label: &str| {
        items
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("missing {label} in {items:?}"))
    };

    let x = item("x");
    assert_eq!(x["kind"], 5, "field kind: {x}");
    assert_eq!(x["detail"], "Int", "{x}");
    assert_eq!(x["documentation"]["kind"], "markdown");
    assert_eq!(x["documentation"]["value"], "Horizontal coordinate.", "{x}");

    let distance = item("distance");
    assert_eq!(distance["kind"], 2, "method kind: {distance}");
    assert_eq!(distance["detail"], "distance(): Int", "{distance}");
    assert_eq!(distance["documentation"]["kind"], "markdown");
    assert_eq!(
        distance["documentation"]["value"], "Distance from the origin.",
        "{distance}"
    );
}

#[test]
fn method_completion_details_include_inject_and_throws_contracts() {
    let items = complete_at(
        "import { Inject, Throws, Error } from \"std\"\n\
class ParseError extends Error {}\n\
interface Logger { log(): Int }\n\
class Service {\n\
  @Throws(ParseError) run(): Int { throw new ParseError() }\n\
  save(): Int { @Inject const logger: Logger; return logger.log() }\n\
  @Inject(Logger) explicit(): Int { return 1 }\n\
}\n\
const service = Service();\n\
service.‸",
    );
    let detail = |label: &str| {
        items
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("missing {label} in {items:?}"))["detail"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_default()
    };
    assert_eq!(
        detail("run"),
        "@Throws(ParseError)\nrun(): Int",
        "throws contract must appear in completion detail"
    );
    assert_eq!(
        detail("save"),
        "@Inject(Logger)\nsave(): Int",
        "synthesized inject contract must appear in completion detail"
    );
    assert_eq!(
        detail("explicit"),
        "@Inject(Logger)\nexplicit(): Int",
        "explicit inject contract must appear in completion detail"
    );
}

#[test]
fn method_completion_details_include_callback_effect_parameter_contracts() {
    let items = complete_at(
        "import { Throws, Inject } from \"std\"\n\
class Service {\n\
  @Throws(callback) runCallback(callback: () => Int): Int { return callback() }\n\
  withCallback(callback: () => Int): Int { return callback() }\n\
  @Throws(callback) @Inject(callback) both(callback: () => Int): Int { return callback() }\n\
}\n\
const service = Service();\n\
service.‸",
    );
    let detail = |label: &str| {
        items
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("missing {label} in {items:?}"))["detail"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_default()
    };
    assert_eq!(
        detail("runCallback"),
        "@Throws(callback)\n@Inject(callback)\nrunCallback(callback: () => Int): Int",
        "completion must preserve @Throws(callback) and synthesize @Inject(callback)"
    );
    assert_eq!(
        detail("withCallback"),
        "@Inject(callback)\nwithCallback(callback: () => Int): Int",
        "completion must synthesize the inferred callback inject contract"
    );
    assert_eq!(
        detail("both"),
        "@Throws(callback)\n@Inject(callback)\nboth(callback: () => Int): Int",
        "completion must deduplicate an explicit callback inject contract"
    );
}

#[test]
fn completion_details_include_inferred_throws_for_functions_and_accessors() {
    let function_items = complete_at(
        "import { Throws, Error } from \"std\"\n\
class ParseError extends Error {}\n\
function parse(): Int { throw new ParseError() }\n\
const value = par‸",
    );
    let function_detail = function_items
        .iter()
        .find(|item| item["label"] == "parse")
        .unwrap_or_else(|| panic!("missing parse in {function_items:?}"))["detail"]
        .as_str()
        .unwrap_or_default();
    assert_eq!(
        function_detail, "@Throws(ParseError)\nfunction parse(): Int",
        "function completion must show inferred throws above the signature"
    );

    let member_items = complete_at(
        "import { Throws, Error } from \"std\"\n\
class ParseError extends Error {}\n\
class Service {\n\
  run(): Int { throw new ParseError() }\n\
  get current(): Int { throw new ParseError() }\n\
  set current(value: Int) { throw new ParseError() }\n\
}\n\
const service = Service();\n\
service.‸",
    );
    let detail = |label: &str| {
        member_items
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("missing {label} in {member_items:?}"))["detail"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(
        detail("run"),
        "@Throws(ParseError)\nrun(): Int",
        "method completion must show inferred throws"
    );
    let accessor = detail("current");
    assert!(
        accessor.starts_with("@Throws(ParseError)\n") && accessor.contains("current"),
        "accessor completion must show inferred throws: {accessor}"
    );
}

#[test]
fn merged_class_namespace_members_complete_with_signatures_kinds_and_jsdoc() {
    let items = complete_at("export function main(): void {\n  Int.‸\n}");
    let item = |label: &str| {
        items
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("missing {label} in {items:?}"))
    };

    let get_max = item("getMaxValue");
    assert_eq!(get_max["kind"], 2, "static method kind: {get_max}");
    assert_eq!(
        get_max["detail"], "static getMaxValue(): Int",
        "unexpected getMaxValue detail: {get_max}"
    );
    assert_eq!(get_max["documentation"]["kind"], "markdown");
    let get_max_doc = get_max["documentation"]["value"]
        .as_str()
        .expect("getMaxValue JSDoc");
    assert!(
        get_max_doc.contains("Returns the maximum 64-bit signed integer value."),
        "unexpected getMaxValue JSDoc: {get_max_doc}"
    );

    let parse = item("parse");
    assert_eq!(parse["kind"], 2, "static method kind: {parse}");
    assert_eq!(
        parse["detail"], "@Throws(Error)\nstatic parse(text: String, radix?: Int): Int",
        "unexpected parse detail: {parse}"
    );

    for (label, detail_prefix, doc) in [
        (
            "Int8",
            "class Int8",
            "Fixed-width signed 8-bit integer in the range -128 through 127.",
        ),
        ("Int16", "class Int16", "Fixed-width signed 16-bit integer"),
        ("Int32", "class Int32", "Fixed-width signed 32-bit integer"),
        ("UInt8", "class UInt8", "Fixed-width unsigned 8-bit integer"),
        (
            "UInt16",
            "class UInt16",
            "Fixed-width unsigned 16-bit integer",
        ),
        (
            "UInt32",
            "class UInt32",
            "Fixed-width unsigned 32-bit integer",
        ),
        (
            "UInt64",
            "class UInt64",
            "Fixed-width unsigned 64-bit integer",
        ),
    ] {
        let item = item(label);
        assert_eq!(item["kind"], 7, "class member kind for {label}: {item}");
        let detail = item["detail"].as_str().expect("class detail");
        assert!(
            detail.starts_with(detail_prefix),
            "unexpected {label} detail: {item}"
        );
        assert_eq!(
            item["documentation"]["kind"], "markdown",
            "missing {label} JSDoc: {item}"
        );
        let documentation = item["documentation"]["value"]
            .as_str()
            .unwrap_or_else(|| panic!("missing {label} JSDoc: {item}"));
        assert!(
            documentation.contains(doc),
            "unexpected {label} JSDoc: {documentation}"
        );
    }
}
