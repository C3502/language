//! Exhaustive source-bridge round-trip coverage.
//!
//! The bridge normally keeps an exact source snapshot for unchanged nodes.
//! These tests deliberately call `render_canonical_deep`, which disables that
//! optimization recursively and therefore exercises the typed `NodeState`
//! renderers for every materialized descendant.

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};

use tsp_diagnostics::{Severity, SourceId, SourceMap};
use tsp_macro::macro_ast::{bridge_module_items, AstNode};
use tsp_macro::RuntimeValue;
use tsp_syntax::ParseResult;

const GRAMMAR_FIXTURE: &str = r#"
import Default, * as Ns from "mod";
import { type Input as Renamed, Value } from "values";
import "side-effect";
@imported
import { Annotated } from "annotated";
export { Value as Out } from "values";
export * as Everything from "all";
@reexported
export { Annotated as ReAnnotated } from "annotated";
export default 1 + 2;

@top
export async function* transform<T extends Input = Input>(
  @param public readonly value?: T = Default,
  ...rest: Array<T>
): Array<T> {
  let [first, , ...tail]: Array<T> = rest;
  const mutable = -1 + 2 * 3;
  using resource = open();
  await using asyncResource = open();
  yield value;
  if (value) {
    return [first, ...tail];
  } else {
    return;
  }
}

class Box<T> extends Parent<T> implements Interface<T> {
  @field public static readonly value?: T = make();
  abstract method<U>(@arg x?: U): T;
  async run(x: T): T { return super.value; }
  get item(): T { return this.value; }
  set item(value: T) { this.value = value; }
  constructor(public x: T) {}
  static { init(); }
}

interface Interface<T> extends Parent<T> {
  readonly value?: T;
  method<U>(x: U): T { return x; }
  get item(): T;
  set item(value: T);
  <U>(value: U): T;
  new (value: T): Box<T>;
}

enum Constants { Zero, One = 1, Negative = -2, Text = "x" }
enum Variants<T> { Some(T), None() }

export type Computed<T>: T extends String ? String : T {
  type Local = T[0];
  return Local;
  match (T) {
    Array<infer U> => {
      type Nested = U;
      return Nested;
      match (U) {
        String => String
      }
      yield U;
      U
    },
    _ => never
  }
}
type Alias = readonly [Int, label: String, ...rest: Bool[]];
type LiteralTypes = 42 | 1.5 | "x" | true | null | undefined;
type Intersected = Left & Right;
type Query = typeof Outer.Inner;

namespace Outer.Inner {
  import X from "x";
  export const nested = X;
}

annotation Marker { constructor(value: String) {} }
async macro expand<T>(value: T): T { return value; }
declare global { let globalValue: Int; interface Global {} }

let expression = match (value) {
  0 => "zero",
  -1 => "negative",
  true => 1,
  null => 2,
  undefined => 3,
  "text" => 4,
  (let x: Int) if (x > 0) => x,
  [a, , ...rest] => rest,
  Result.Ok(v) => v,
  NaN => 0,
  Infinity => 1,
  -Infinity => 2,
  _ => {
    const arrow = async (x: Int): Int => await x;
    arrow(1) { return; }
  }
};
let thisValue = this;
let orPattern = match (value) {
  (1 || 2) => 0
};
let special = (value) ? 1 : 2;
let instance = value instanceof Parent;
let cast = value as Parent;
let regex = /ab+c/gi;
let single = x => x;
let genericArrow = <T>(x: T): T => x;
let blockArrow = (x: Int): Int => { return x; };
let generator = async function* <T>(x: T): T { yield x; };
let spellings = 0x2a + 1.5e3;
let singleQuoted = 'quoted';
let allOperators = a == b != c === d !== e < f <= g > h >= i
  << j >> k >>> l + m - n * o / p % q ** r & s | t ^ u && v || w ?? x;
let calls = new Box<Int>(1) { init() }?.item?.[0]?.<Int>(2);
let template = tag<Int>`hello ${name} ${rest}`;
let escapedTemplate = `a \` \${x} \\ 
next ${value}`;
let quote = quote { let x = 1; ${name}; ${...rest} };
let imported = import("module");
try { work(); } catch ([code, , ...rest]) if (retry) { recover(); } finally { done(); }
outer: while (flag) { break outer; continue outer; }
do { continue outer; } while (flag);
for (key in items) { key; }
for (let key in items) { key; }
for (obj.key of items) { obj.key; }
for (await using item of items) { item; }
for await (using item of items) { item; }
for (let index: Int = 0; index < 3; index++) { index; }
if (value) { value }

export default class { }
export default class NamedDefault { }
export default function (x: Int): Int { return x; }
export default async function* (x: Int) { yield x; }
"#;

const DECLARATION_FIXTURE: &str = r#"
import type { Node } from "std/ast";
export interface Declared<T> extends Parent<T> {
  @field readonly value?: T;
  default method<U>(x: U): T;
  default get item(): T;
  default set item(value: T);
  <U>(value: U): T;
  new (value: T): Node;
}
export type DeclaredAlias<T = String> = readonly [T, label: String, ...rest: Bool[]];
"#;

// These snippets are copied/adapted from the valid parser regression cases in
// `crates/tsp-syntax/tests/parser/{declarations, declaration_forms,
// expressions, literal_expressions, loop_targets, patterns, statements, types}.rs`.
// Keeping them in this corpus makes the source bridge consume the same edge
// syntax that the parser itself promises to accept.
const PARSER_EDGE_FIXTURE: &str = r#"
import "side-effect";
import type { A, B as C } from "./a";
import D, * as ns from "./d";
import E, { F } from "./e";
@ann import { G } from "./g";
export { A, B as C };
export { D } from "./d";
export * from "./all";
export * as everything from "./everything";
export type { T } from "./t";
@ann export { X } from "./x";

class Reserved {
  catch(): Int { return 0; }
  finally<U = never>(): Unit { }
  implements: Int = 0;
  extends: Bool = false;
  default(): Int { return 0; }
  readonly implements: Int = 0;
  readonly extends: Int = 0;
  static(): Unit { }
  abstract(): Unit { }
  readonly(): Unit { }
  async(): Unit { }
  get catch(): Int { return 0; }
  set finally(value: Int) { }
  get default(): Int { return 0; }
  static catch(): Int { return 0; }
}
interface ReservedInterface {
  catch(): Int;
  finally<U = never>(): Unit;
  implements: Int;
  extends: Bool;
  default(): Int;
  readonly implements: Int;
  readonly extends: Int;
  get catch(): Int;
  set finally(value: Int);
}

const keywordAccess = promise.catch(fn).finally(done);
const optionalKeywordAccess = obj?.default?.catch;
const everyAssignment = a = b;
a += b;
a -= b;
a *= b;
a /= b;
a %= b;
a **= b;
a &&= b;
a ||= b;
a ??= b;
a &= b;
a |= b;
a ^= b;
a <<= b;
a >>= b;
a >>>= b;

let precedence = a || b ?? c;
let precedence2 = a ?? b || c;
let relational = a + b < c * d;
let shifts = a << b + c;
let bitwise = a & b == c;
let exponent = a ** b ** c;
let subtract = a - b - c;
let assignChain = a = b = c;
let conditional = a ? b : c ? d : e;
let instanceOf = a instanceof T;
let castChain = a as T as U;
let unary = -!~+a;
let prefix = ++a;
let postfix = b--;
let awaited = await a + b;

let arrays = [1, , 3, ...rest];
let regex = /ab+c/gi;
let regexClass = /[/]/;
let divided = a / b / c;
let templates = `a${1}b${2}c`;
let tagged = tag<Int>`hello ${name} world`;
let arrow = x => x + 1;
let asyncArrow = async x => await x;
let typedArrow = (x: Int, y: Int): Int => x + y;
let genericArrow = <T>(x: T) => x;
let blockArrow = x => { return x; };
let generator = async function* <T>(x: T): T { yield x; };
let callClosure = foo<Int>(1) { bar() };
let callOnlyClosure = foo<Int> { };
let optionalChain = a?.b?.[c]?.<Int>(1);
let newClosure = new Foo<Int>(1) { init() };
let newBare = new Foo;
let imported = import("./module");
let quoted = quote {
  let x = 1;
  if (x) { foo(); }
  ${name}
  ${...rest}
};

let matched = match (value) {
  0 => "zero",
  -1 => "minus one",
  1 if (flag) => "one",
  _ => { let x = value; x },
  (n: Int) => n,
  (let m: Int) => m,
  (1 || 2) => "or",
  ((x: Int) || (x: String)) => "typed or",
  [a, , ...rest] => "array",
  Color.Red => "enum constant",
  Result.Ok(v) => v,
  Ok(v) => v,
  NaN => 0,
  Infinity => 1,
  -Infinity => 2,
  "text" => 3,
  true => 4,
  null => 5,
  undefined => 6,
  Named => 7
};

function parameterForms(
  @inject public readonly x?: Int,
  ...rest: String[]
): Unit { }
let destructured = ([first, , ...tail] = rows);
try { a(); }
catch ([code, , ...rest]) { }
try { a(); }
catch ((e: Error)) { }
try { a(); }
catch (e) if (retry) { b(); }
finally { c(); }

outer: while (true) { break outer; continue outer; }
inner: do { x--; } while (x > 0);
for (let i = 0; i < 10; i++) { }
for (; ; ) { }
for (k in obj) { }
for (let j: Int of xs) { }
for (using resource = open(); false; ) { }
for (await using asyncResource = open(); false; ) { }
for (using item of items) { }
for (await using item of items) { }
for await (const item of stream) { }
for await (using item of items) { }
while (flag) x = y;
do x++; while (x < 10);

function asi(x: Int): Int {
  if (x > 0) return
  x
  return x
}
loop: while (true) {
  break
  continue loop
}

type Precedence = A[] & B[K] | C extends D ? E : F;
type LeadingUnion = | A | B;
type LeadingIntersection = & A & B;
type ReadonlyTuple = readonly [Int, String];
type ReadonlyArray = readonly Array<Int>[];
type ParenthesizedArray = (A | B)[];
type Parenthesized = (A);
type Indexed = B[K];
type Inferred = infer U extends Base;
type QualifiedQuery = typeof Foo.Bar;
type ImportedQuery = typeof import("./m");
type Tuple = [Int, label: String, ...rest: Bool[]];
type LiteralUnion = -1 | 1.5 | "s" | true | false | null | undefined
  | unknown | never | void | this;
type NestedGenerics = Array<Array<Array<Int>>>;
type TypeMatched = match (Input) {
  Array<infer U> => {
    type Elem = U;
    return Elem;
    yield U;
    U
  },
  _ => match (Input) { _ => Int }
};

enum Color { Red, Green = 2, Blue = -3, Name = "x" }
enum Result<T> { Ok(T), Err(String) }
type TypeBlock<T>: T {
  type Alias = T[0];
  return Alias;
  match (T) {
    Array<infer U> => U,
    _ => never
  }
}
"#;

fn stdlib_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../stdlib/std")
}

fn corpus() -> Vec<(String, String, bool)> {
    let mut corpus = Vec::new();
    let mut paths: Vec<_> = fs::read_dir(stdlib_dir())
        .expect("stdlib directory")
        .map(|entry| entry.expect("stdlib entry").path())
        .filter(|path| path.extension().and_then(|extension| extension.to_str()) == Some("tsp"))
        .collect();
    paths.sort();
    for path in paths {
        corpus.push((
            path.display().to_string(),
            fs::read_to_string(&path).expect("stdlib source"),
            true,
        ));
    }
    let hello = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/fixtures/showcase.tsp");
    corpus.push((
        hello.display().to_string(),
        fs::read_to_string(hello).expect("showcase source"),
        false,
    ));
    corpus.push((
        "embedded grammar coverage fixture".into(),
        GRAMMAR_FIXTURE.into(),
        false,
    ));
    corpus.push((
        "embedded-declaration-grammar-coverage.d.tsp".into(),
        DECLARATION_FIXTURE.into(),
        true,
    ));
    corpus.push((
        "parser-regression-edge-coverage".into(),
        PARSER_EDGE_FIXTURE.into(),
        false,
    ));
    corpus
}

fn parse_source(text: &str, declaration_file: bool) -> ParseResult {
    if declaration_file {
        tsp_syntax::parse_declaration(SourceId(0), text)
    } else {
        tsp_syntax::parse(SourceId(0), text)
    }
}

fn hex_encode(value: &str) -> String {
    value
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn erase_spans<T: Debug>(value: &T, source: &str) -> String {
    let debug = format!("{value:#?}");
    let mut with_raw_text = String::with_capacity(debug.len());
    let mut cursor = 0;
    const RAW_SPAN: &str = "Raw(Span {";
    while let Some(relative_start) = debug[cursor..].find(RAW_SPAN) {
        let start = cursor + relative_start;
        with_raw_text.push_str(&debug[cursor..start]);
        let end = debug[start..]
            .find("})")
            .expect("raw span debug output must have a closing `})`")
            + start
            + 2;
        let span = &debug[start..end];
        let start_marker = "start: ";
        let end_marker = ", end: ";
        let source_start = span
            .find(start_marker)
            .expect("raw span debug output must contain a start")
            + start_marker.len();
        let source_end = span[source_start..]
            .find(end_marker)
            .expect("raw span debug output must contain an end")
            + source_start;
        let start_offset = span[source_start..source_end]
            .parse::<usize>()
            .expect("raw span start must be numeric");
        let end_offset = span[source_end + end_marker.len()..]
            .trim_end_matches(" })")
            .parse::<usize>()
            .expect("raw span end must be numeric");
        let raw = source
            .get(start_offset..end_offset)
            .expect("raw span must be within the source text");
        with_raw_text.push_str("RawTextHex(\"");
        with_raw_text.push_str(&hex_encode(raw));
        with_raw_text.push_str("\")");
        cursor = end;
    }
    with_raw_text.push_str(&debug[cursor..]);

    let mut result = String::with_capacity(with_raw_text.len());
    let mut rest = with_raw_text.as_str();
    while let Some(start) = rest.find("Span {") {
        result.push_str(&rest[..start]);
        let end = rest[start..]
            .find('}')
            .expect("Span debug output must have a closing brace")
            + start
            + 1;
        result.push_str("Span");
        rest = &rest[end..];
    }
    result.push_str(rest);
    result
}

fn parse_errors(result: &ParseResult) -> Vec<String> {
    result
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| {
            let offset = diagnostic
                .labels
                .iter()
                .find(|label| label.is_primary)
                .or_else(|| diagnostic.labels.first())
                .map_or(0, |label| label.span.start);
            format!("{} @ byte {offset}", diagnostic.message)
        })
        .collect()
}

fn render_items(
    file: &tsp_syntax::ast::SourceFile,
    source: &tsp_diagnostics::SourceFile,
) -> String {
    bridge_module_items(file, source)
        .iter()
        .map(|node| node.render_canonical_deep())
        .collect::<Vec<_>>()
        .join("\n")
}

fn invoke_node(node: &mut AstNode, member: &str, args: &[RuntimeValue]) -> RuntimeValue {
    let receiver = RuntimeValue::ast(node.clone());
    node.call(&receiver, member, args)
        .unwrap_or_else(|error| panic!("{member} failed: {error:?}"))
}

fn invoke_value(value: &RuntimeValue, member: &str, args: &[RuntimeValue]) -> RuntimeValue {
    let handle = value
        .ast_handle()
        .unwrap_or_else(|| panic!("{member} receiver is not an AST value"));
    let receiver = value.clone();
    let result = handle
        .borrow_mut()
        .call(&receiver, member, args)
        .unwrap_or_else(|error| panic!("{member} failed: {error:?}"));
    result
}

fn render_value(value: &RuntimeValue) -> String {
    value
        .ast_node()
        .unwrap_or_else(|| panic!("expected AST value"))
        .render_canonical_deep()
}

#[test]
fn every_corpus_file_round_trips_through_typed_macro_ast() {
    let corpus = corpus();
    assert!(
        corpus.len() >= 12,
        "expected ten stdlib files plus hello and fixture"
    );

    for (name, source_text, declaration_file) in corpus {
        let parsed = parse_source(&source_text, declaration_file);
        let errors = parse_errors(&parsed);
        assert!(errors.is_empty(), "{name} has parse errors: {errors:#?}");

        let mut original_sources = SourceMap::new();
        let original_id = original_sources.add_file(&name, &source_text);
        assert_eq!(original_id, SourceId(0));
        let rendered = render_items(&parsed.file, original_sources.get(original_id));

        let reparsed = parse_source(&rendered, declaration_file);
        let errors = parse_errors(&reparsed);
        assert!(
            errors.is_empty(),
            "{name} canonical rendering has parse errors: {errors:#?}\n--- rendered ---\n{rendered}"
        );
        assert_eq!(
            erase_spans(&parsed.file, &source_text),
            erase_spans(&reparsed.file, &rendered),
            "{name} changed syntax structure after canonical rendering\n--- rendered ---\n{rendered}"
        );

        let mut rendered_sources = SourceMap::new();
        let rendered_id = rendered_sources.add_file(&name, &rendered);
        assert_eq!(rendered_id, SourceId(0));
        let rendered_again = render_items(&reparsed.file, rendered_sources.get(rendered_id));
        assert_eq!(
            rendered, rendered_again,
            "{name} canonical rendering is not idempotent\n--- first ---\n{rendered}\n--- second ---\n{rendered_again}"
        );
    }
}

#[test]
fn deep_render_bypasses_snapshots_and_mutations_use_typed_children() {
    let source_text = "function f(x:Int):Int{return x}\n\
        let hex = 0x2a;\n\
        let quoted = 'quoted';\n\
        let binary = a < b + c;\n";
    let parsed = tsp_syntax::parse(SourceId(0), source_text);
    assert!(
        parse_errors(&parsed).is_empty(),
        "{:?}",
        parse_errors(&parsed)
    );

    let mut sources = SourceMap::new();
    let source_id = sources.add_file("mutation-roundtrip.tsp", source_text);
    let mut items = bridge_module_items(&parsed.file, sources.get(source_id));

    assert_eq!(items[0].render(), "function f(x:Int):Int{return x}");
    assert_eq!(
        items[0].render_canonical_deep(),
        "function f(x: Int): Int { return x; }"
    );
    assert_ne!(
        items[0].render(),
        items[0].render_canonical_deep(),
        "the ordinary render should retain the exact source snapshot while the deep render must use typed state"
    );

    let hex = &mut items[1];
    let hex_initializer = invoke_node(hex, "getInitializer", &[]);
    assert_eq!(render_value(&hex_initializer), "0x2a");
    invoke_value(&hex_initializer, "setValue", &[RuntimeValue::Int(42)]);
    assert_eq!(hex.render(), "let hex = 42;");

    let quoted = &mut items[2];
    let quoted_initializer = invoke_node(quoted, "getInitializer", &[]);
    assert_eq!(render_value(&quoted_initializer), "'quoted'");
    invoke_value(
        &quoted_initializer,
        "setValue",
        &[RuntimeValue::String("changed".into())],
    );
    assert_eq!(quoted.render(), "let quoted = \"changed\";");

    let binary = RuntimeValue::ast(items[3].clone());
    let binary_copy = invoke_value(&binary, "clone", &[]);
    let binary_initializer = invoke_value(&binary, "getInitializer", &[]);
    let binary_left = invoke_value(&binary_initializer, "getLeft", &[]);
    invoke_value(
        &binary_left,
        "setName",
        &[RuntimeValue::String("changed".into())],
    );
    assert_eq!(
        render_value(&binary),
        "let binary = changed < b + c;",
        "the source-only binary representation must retain its typed children"
    );
    assert_eq!(
        render_value(&binary_copy),
        "let binary = a < b + c;",
        "clone() must detach source-only binary children"
    );
}

#[test]
fn bridged_nodes_remain_explicitly_opaque_only_outside_source_bridge() {
    let source_text = "opaque";
    let mut sources = SourceMap::new();
    let source_id = sources.add_file("opaque.tsp", source_text);
    let span = tsp_diagnostics::Span::new(source_id, 0, source_text.len() as u32);
    let node = AstNode::bridged(
        tsp_macro::macro_ast::AstNodeKind::Expression,
        source_text.into(),
        span,
        sources.get(source_id),
    );
    assert_eq!(node.render(), source_text);
    assert_eq!(node.render_canonical_deep(), source_text);
}
