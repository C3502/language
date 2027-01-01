//! Integration tests for Phase 2 Milestone 2A name resolution.
//!
//! Covers the embedded standard library corpus, Prelude injection, qualified
//! standard-library names, multi-file ESM linking, declaration merging,
//! lexical scoping, hoisting, patterns, type-level bindings, and loop labels.

use std::path::PathBuf;

use tsp_diagnostics::{render_all, SourceId};
use tsp_sema::stdlib::{all_std_specifiers, PRELUDE_NAMES};
use tsp_sema::{
    analyze_disk_file, analyze_file, analyze_project, MemoryFs, NameAnalysis, ScopeId, SymbolId,
    SymbolKind,
};
use tsp_syntax::ast::{
    BindingPattern, Expr, ExprKind, ModuleItem, NodeId, SourceFile, StmtKind, VariableStmt,
};

fn render(analysis: &NameAnalysis) -> String {
    render_all(&analysis.diagnostics.clone().into_vec(), &analysis.sources)
}

fn assert_clean(analysis: &NameAnalysis) {
    assert!(
        analysis.diagnostics.is_empty(),
        "expected no diagnostics, got:\n{}",
        render(analysis)
    );
}

fn messages(analysis: &NameAnalysis) -> String {
    analysis
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

fn entry_scope(analysis: &NameAnalysis) -> ScopeId {
    analysis.module_scopes[&analysis.modules.entry]
}

fn memory_fs(files: &[(&str, &str)]) -> MemoryFs {
    let mut fs = MemoryFs::new();
    for (path, text) in files {
        fs.add(*path, *text);
    }
    fs
}

fn std_export(analysis: &NameAnalysis, name: &str) -> SymbolId {
    let target = analysis
        .symbols
        .module_exports(analysis.modules.std)
        .and_then(|exports| exports.named.get(name))
        .unwrap_or_else(|| panic!("`std` does not export `{name}`"));
    target
        .value
        .or(target.ty)
        .unwrap_or_else(|| panic!("`std` export `{name}` has no symbol"))
}

/// Re-parses a source with the same parser to recover its `NodeId`s.
///
/// `NodeId`s are allocated per source file, so the same text always yields
/// identical ids. Reference maps are keyed by `(ModuleId, NodeId)`, so
/// identical ids in different modules never collide.
fn parse_entry(text: &str) -> SourceFile {
    let result = tsp_syntax::parse(SourceId(0), text);
    assert!(
        !result.diagnostics.has_errors(),
        "test entry failed to parse: {:?}",
        result.diagnostics
    );
    result.file
}

fn find_variable<'a>(file: &'a SourceFile, name: &str) -> &'a VariableStmt {
    for item in &file.items {
        if let ModuleItem::Statement(statement) = item {
            if let StmtKind::Variable(variable) = &statement.kind {
                if let BindingPattern::Ident {
                    name: binding_name, ..
                } = &variable.pattern
                {
                    if binding_name.name == name {
                        return variable;
                    }
                }
            }
        }
    }
    panic!("no variable named `{name}` in test entry");
}

fn variable_type_ids(file: &SourceFile) -> Vec<NodeId> {
    file.items
        .iter()
        .filter_map(|item| {
            let ModuleItem::Statement(statement) = item else {
                return None;
            };
            let StmtKind::Variable(variable) = &statement.kind else {
                return None;
            };
            variable.ty.as_ref().map(|ty| ty.id)
        })
        .collect()
}

fn member_chain<'a>(expr: &'a Expr, out: &mut Vec<(NodeId, &'a str)>) {
    match &expr.kind {
        ExprKind::Member {
            object, property, ..
        } => {
            member_chain(object, out);
            out.push((expr.id, property.name.as_str()));
        }
        ExprKind::Ident(ident) => out.push((expr.id, ident.name.as_str())),
        other => panic!("unexpected expression in member chain: {other:?}"),
    }
}

// ----------------------------------------------------------------------
// Embedded standard library and Prelude
// ----------------------------------------------------------------------

#[test]
fn stdlib_all_modules_load_clean() {
    let mut text = String::new();
    for specifier in all_std_specifiers() {
        text.push_str(&format!("import \"{specifier}\"\n"));
    }
    let analysis = analyze_file("entry.tsp", &text);
    assert_clean(&analysis);
    assert_eq!(analysis.modules.len(), 11);
    assert_eq!(
        analysis
            .modules
            .iter()
            .filter(|module| module.is_stdlib)
            .count(),
        10
    );
    assert!(analysis.symbols.symbol_count() > 0);
}

#[test]
fn prelude_symbols_are_implicit_and_shared_with_explicit_imports() {
    let analysis = analyze_file("entry.tsp", "let a: Int = 0;");
    assert_clean(&analysis);
    let module = entry_scope(&analysis);
    let prelude = analysis
        .symbols
        .scope(module)
        .parent
        .expect("module scope has Prelude parent");
    assert_eq!(
        analysis.symbols.scope(prelude).kind,
        tsp_sema::ScopeKind::Prelude
    );
    for name in PRELUDE_NAMES {
        let expected = std_export(&analysis, name);
        assert_eq!(
            analysis.symbols.lookup_type(prelude, name),
            Some(expected),
            "prelude type `{name}`"
        );
        assert_eq!(
            analysis.symbols.lookup_value(prelude, name),
            Some(expected),
            "prelude value `{name}`"
        );
    }
    let file = parse_entry("let a: Int = 0;");
    let ty_id = variable_type_ids(&file)[0];
    assert_eq!(
        analysis.type_refs.get(&(analysis.modules.entry, ty_id)),
        Some(&std_export(&analysis, "Int"))
    );

    let explicit = analyze_file("entry.tsp", "import { Int } from \"std\";\nlet a: Int = 0;");
    assert_clean(&explicit);
    let scope = entry_scope(&explicit);
    let prelude = explicit
        .symbols
        .scope(scope)
        .parent
        .expect("module scope has Prelude parent");
    let imported = explicit
        .symbols
        .lookup_type(scope, "Int")
        .expect("explicit Int binding");
    assert_eq!(imported, std_export(&explicit, "Int"));
    assert_eq!(
        imported,
        explicit.symbols.lookup_type(prelude, "Int").unwrap()
    );
    assert_eq!(explicit.symbols.symbol(imported).kind, SymbolKind::Class);
}

#[test]
fn non_prelude_stdlib_names_require_imports() {
    let analysis = analyze_file(
        "entry.tsp",
        "let a: Array<Int> = 0;\n\
         function f(): Promise<Int> { return Error }\n\
         function g(): Int { return Console }\n",
    );
    assert!(analysis.diagnostics.has_errors());
    let messages = messages(&analysis);
    assert!(messages.contains("cannot find type `Array`"), "{messages}");
    assert!(
        messages.contains("cannot find type `Promise`"),
        "{messages}"
    );
    assert!(messages.contains("cannot find name `Error`"), "{messages}");
    assert!(
        messages.contains("cannot find name `Console`"),
        "{messages}"
    );
}

#[test]
fn stdlib_qualified_type_and_value_names_resolve() {
    let source = r#"
import type { Int, Float, RegExp } from "std";
import type { Promise } from "std/async";
import { Base64, TextEncoding } from "std/encoding";

let a: Int.Int32 = 0;
let b: Float.Float32 = 0.0;
let c: Promise.Executor = 0;
let d: RegExp.Match = 0;
let e: Base64.Alphabet = 0;
let f: TextEncoding.Utf8 = 0;
let g = Base64.Alphabet.Standard;
let h = TextEncoding.Utf8;
let encoded = TextEncoding.encode;
"#;
    let analysis = analyze_file("entry.tsp", source);
    assert_clean(&analysis);
    let file = parse_entry(source);
    let expected_types = ["Int32", "Float32", "Executor", "Match", "Alphabet", "Utf8"];
    let type_ids = variable_type_ids(&file);
    assert_eq!(type_ids.len(), expected_types.len());
    for (ty_id, expected) in type_ids.into_iter().zip(expected_types) {
        let symbol = analysis
            .type_refs
            .get(&(analysis.modules.entry, ty_id))
            .unwrap_or_else(|| panic!("missing type ref for `{expected}`"));
        assert_eq!(analysis.symbols.symbol(*symbol).name, expected);
    }

    let mut chain = Vec::new();
    member_chain(
        find_variable(&file, "g").default.as_ref().unwrap(),
        &mut chain,
    );
    assert_eq!(
        chain.iter().map(|(_, name)| *name).collect::<Vec<_>>(),
        ["Base64", "Alphabet", "Standard"]
    );
    for (node, expected) in chain {
        let symbol = analysis
            .value_refs
            .get(&(analysis.modules.entry, node))
            .unwrap_or_else(|| panic!("missing value ref for `{expected}`"));
        assert_eq!(analysis.symbols.symbol(*symbol).name, expected);
    }
    let standard = analysis
        .value_refs
        .get(&(analysis.modules.entry, chain_last_node(&file, "g")))
        .map(|id| analysis.symbols.symbol(*id))
        .expect("Standard member");
    assert_eq!(standard.kind, SymbolKind::EnumMember);

    let mut chain = Vec::new();
    member_chain(
        find_variable(&file, "h").default.as_ref().unwrap(),
        &mut chain,
    );
    assert_eq!(
        chain.iter().map(|(_, name)| *name).collect::<Vec<_>>(),
        ["TextEncoding", "Utf8"]
    );
    for (node, expected) in chain {
        let symbol = analysis
            .value_refs
            .get(&(analysis.modules.entry, node))
            .unwrap_or_else(|| panic!("missing value ref for `{expected}`"));
        assert_eq!(analysis.symbols.symbol(*symbol).name, expected);
    }

    let mut chain = Vec::new();
    member_chain(
        find_variable(&file, "encoded").default.as_ref().unwrap(),
        &mut chain,
    );
    assert_eq!(
        chain.iter().map(|(_, name)| *name).collect::<Vec<_>>(),
        ["TextEncoding", "encode"]
    );
    for (node, expected) in chain {
        let symbol = analysis
            .value_refs
            .get(&(analysis.modules.entry, node))
            .unwrap_or_else(|| panic!("missing value ref for `{expected}`"));
        assert_eq!(analysis.symbols.symbol(*symbol).name, expected);
    }
    let encode = analysis
        .value_refs
        .get(&(analysis.modules.entry, chain_last_node(&file, "encoded")))
        .map(|id| analysis.symbols.symbol(*id))
        .expect("encode member");
    assert_eq!(encode.kind, SymbolKind::Function);
}

/// Returns the outer `NodeId` of a variable's member-chain initializer.
fn chain_last_node(file: &SourceFile, name: &str) -> NodeId {
    let mut chain = Vec::new();
    member_chain(
        find_variable(file, name).default.as_ref().unwrap(),
        &mut chain,
    );
    chain.last().expect("non-empty chain").0
}

// ----------------------------------------------------------------------
// Multi-file ESM linking
// ----------------------------------------------------------------------

#[test]
fn relative_imports_reexports_and_default_exports_resolve() {
    let fs = memory_fs(&[
        (
            "a.tsp",
            r#"
export function foo(x: Int): Int { return x }
function secret(): Int { return 1 }
export { secret as bar }
export default class Thing { }
"#,
        ),
        (
            "b.tsp",
            r#"
export { foo, bar as qux } from "./a";
export * from "./a";
export * as ns from "./a";
"#,
        ),
        (
            "main.tsp",
            r#"
import Thing, { foo, bar as baz } from "./a";
import { qux, ns } from "./b";

let t = Thing;
let a1 = foo(1);
let a2 = baz();
let a3 = qux();
let a4 = ns.foo(1);
"#,
        ),
    ]);
    let analysis = analyze_project("main.tsp", &fs);
    assert_clean(&analysis);
    assert!(analysis.modules.module_by_path("a.tsp").is_some());
    assert!(analysis.modules.module_by_path("b.tsp").is_some());
    assert!(analysis.modules.module_by_path("main.tsp").is_some());

    let main = entry_scope(&analysis);
    let foo = analysis.symbols.lookup_value(main, "foo").unwrap();
    let baz = analysis.symbols.lookup_value(main, "baz").unwrap();
    let qux = analysis.symbols.lookup_value(main, "qux").unwrap();
    let thing = analysis.symbols.lookup_value(main, "Thing").unwrap();
    assert_eq!(analysis.symbols.symbol(foo).name, "foo");
    assert_eq!(analysis.symbols.symbol(baz).name, "secret");
    assert_eq!(baz, qux);
    assert_eq!(analysis.symbols.symbol(thing).name, "Thing");

    let resolved: Vec<SymbolId> = analysis.value_refs.values().copied().collect();
    for expected in [foo, baz, qux, thing] {
        assert!(
            resolved.contains(&expected),
            "expected a reference to `{}`",
            analysis.symbols.symbol(expected).name
        );
    }

    let ns = analysis
        .symbols
        .lookup_value(main, "ns")
        .expect("ns is imported from b");
    assert!(analysis.symbols.symbol(ns).namespace_scope.is_some());
    assert!(analysis
        .symbols
        .lookup_member_in_namespace(ns, "foo")
        .is_some());
}

#[test]
fn cyclic_imports_terminate_and_resolve() {
    let fs = memory_fs(&[
        (
            "cyc1.tsp",
            "import { two } from \"./cyc2\";\nexport function one(): Int { return two() }",
        ),
        (
            "cyc2.tsp",
            "import { one } from \"./cyc1\";\nexport function two(): Int { return one() }",
        ),
    ]);
    let analysis = analyze_project("cyc1.tsp", &fs);
    assert_clean(&analysis);
    assert!(analysis.modules.module_by_path("cyc1.tsp").is_some());
    assert!(analysis.modules.module_by_path("cyc2.tsp").is_some());
}

#[test]
fn missing_modules_and_exports_diagnose() {
    let fs = memory_fs(&[
        ("a.tsp", "export function foo(): Int { return 0 }"),
        (
            "main.tsp",
            r#"
import { missing } from "./a";
import ghost from "./a";
import { x } from "./nope";
export { absent } from "./a";
export { local };
"#,
        ),
    ]);
    let analysis = analyze_project("main.tsp", &fs);
    assert!(analysis.diagnostics.has_errors());
    let messages = messages(&analysis);
    assert!(
        messages.contains("module `./a` has no exported member `missing`"),
        "{messages}"
    );
    assert!(
        messages.contains("module `./a` has no default export"),
        "{messages}"
    );
    assert!(
        messages.contains("cannot resolve module `./nope`"),
        "{messages}"
    );
    assert!(
        messages.contains("module `./a` has no exported member `absent`"),
        "{messages}"
    );
    assert!(
        messages.contains("cannot export `local`: no local binding"),
        "{messages}"
    );
}

#[test]
fn type_only_imports_reject_value_use() {
    let fs = memory_fs(&[
        (
            "types.tsp",
            "export interface Shape { }\nexport class Box { }",
        ),
        (
            "main.tsp",
            r#"
import type { Shape } from "./types";
import { type Box as BoxType } from "./types";
let a: Shape = 0;
let b = Shape;
let c = BoxType;
"#,
        ),
    ]);
    let analysis = analyze_project("main.tsp", &fs);
    let messages = messages(&analysis);
    assert!(
        messages.contains("cannot use type-only import as a value: `Shape`"),
        "{messages}"
    );
    assert!(
        messages.contains("cannot use type-only import as a value: `BoxType`"),
        "{messages}"
    );
    assert!(!messages.contains("cannot find type `Shape`"), "{messages}");
    assert_eq!(analysis.diagnostics.len(), 2, "{messages}");
}

#[test]
fn star_reexports_are_ambiguous_only_without_explicit_export() {
    let fs = memory_fs(&[
        ("x.tsp", "export let same: Int = 0;"),
        ("y.tsp", "export let same: Int = 1;"),
        (
            "ambiguous.tsp",
            "export * from \"./x\";\nexport * from \"./y\";",
        ),
        (
            "explicit.tsp",
            "export * from \"./x\";\nexport * from \"./y\";\n\
             let same: Int = 2;\nexport { same };",
        ),
    ]);
    let ambiguous = analyze_project("ambiguous.tsp", &fs);
    let ambiguous_messages = messages(&ambiguous);
    assert!(
        ambiguous_messages.contains("ambiguous re-export of `same`"),
        "{ambiguous_messages}"
    );

    let explicit = analyze_project("explicit.tsp", &fs);
    assert_clean(&explicit);
    let entry = explicit.modules.entry;
    let local = explicit
        .symbols
        .lookup_value(entry_scope(&explicit), "same")
        .expect("local same");
    let exported = explicit
        .symbols
        .module_exports(entry)
        .and_then(|exports| exports.named.get("same"))
        .expect("exported same");
    assert_eq!(exported.value, Some(local));
}

#[test]
fn star_reexport_skips_default_export() {
    let fs = memory_fs(&[
        (
            "x.tsp",
            "export default class X { }\nexport let v: Int = 0;",
        ),
        ("main.tsp", "export * from \"./x\";"),
    ]);
    let analysis = analyze_project("main.tsp", &fs);
    assert_clean(&analysis);
    let entry = analysis.modules.entry;
    let exports = analysis
        .symbols
        .module_exports(entry)
        .expect("entry exports");
    assert!(exports.named.contains_key("v"));
    assert!(!exports.named.contains_key("default"));
    assert!(exports.default.is_none());
}

// ----------------------------------------------------------------------
// Declaration merging and conflicts
// ----------------------------------------------------------------------

#[test]
fn functions_overload_and_namespaces_merge() {
    let analysis = analyze_file(
        "entry.tsp",
        r#"
function pick(value: Int): Int { return value }
function pick(value: String): String { return value }
let chosen = pick(1);

class C { field: Int = 0; }
namespace C { export function helper(): Int { return 0 } }

interface I { m(): Int; }
namespace I { export type Alias = Int; }

enum E { A, B = 2 }
namespace E { export function f(): Int { return 0 } }

namespace Outer.Inner { export function g(): Int { return 0 } }
namespace Outer { namespace Inner { export type T = String; } }

let use1 = C.helper();
let use2 = C.field;
let use3: I.Alias = 0;
let use4 = E.A;
let use5 = E.f();
let use6 = Outer.Inner.g();
let use7: Outer.Inner.T = "text";
"#,
    );
    assert_clean(&analysis);
    let scope = entry_scope(&analysis);

    let pick = analysis.symbols.lookup_value(scope, "pick").unwrap();
    assert_eq!(analysis.symbols.symbol(pick).kind, SymbolKind::Function);
    assert_eq!(analysis.symbols.symbol(pick).overloads.len(), 2);
    assert_eq!(
        analysis
            .symbols
            .iter_symbols()
            .filter(|symbol| symbol.name == "pick")
            .count(),
        1
    );

    let c = analysis.symbols.lookup_value(scope, "C").unwrap();
    assert_eq!(analysis.symbols.symbol(c).kind, SymbolKind::Class);
    let field = analysis
        .symbols
        .lookup_member_in_namespace(c, "field")
        .expect("class field member");
    let helper = analysis
        .symbols
        .lookup_member_in_namespace(c, "helper")
        .expect("merged namespace member");
    assert_eq!(analysis.symbols.symbol(helper).kind, SymbolKind::Function);

    let i = analysis.symbols.lookup_type(scope, "I").unwrap();
    assert_eq!(analysis.symbols.symbol(i).kind, SymbolKind::Interface);
    let alias = analysis
        .symbols
        .lookup_member_in_namespace(i, "Alias")
        .expect("interface namespace alias");
    assert_eq!(analysis.symbols.symbol(alias).kind, SymbolKind::TypeAlias);

    let e = analysis.symbols.lookup_value(scope, "E").unwrap();
    assert_eq!(analysis.symbols.symbol(e).kind, SymbolKind::Enum);
    assert_eq!(analysis.symbols.lookup_type(scope, "E"), Some(e));
    let member = analysis
        .symbols
        .lookup_member_in_namespace(e, "A")
        .expect("enum member");
    assert_eq!(analysis.symbols.symbol(member).kind, SymbolKind::EnumMember);
    assert_eq!(
        analysis
            .symbols
            .lookup_member_in_namespace(e, "f")
            .map(|id| analysis.symbols.symbol(id).kind),
        Some(SymbolKind::Function)
    );

    let outer = analysis.symbols.lookup_value(scope, "Outer").unwrap();
    let inner = analysis
        .symbols
        .lookup_member_in_namespace(outer, "Inner")
        .expect("nested namespace");
    let g = analysis
        .symbols
        .lookup_member_in_namespace(inner, "g")
        .expect("nested function");
    let t = analysis
        .symbols
        .lookup_member_in_namespace(inner, "T")
        .expect("nested type alias");
    assert_eq!(analysis.symbols.symbol(g).kind, SymbolKind::Function);
    assert_eq!(analysis.symbols.symbol(t).kind, SymbolKind::TypeAlias);

    let value_refs: Vec<SymbolId> = analysis.value_refs.values().copied().collect();
    assert!(value_refs.contains(&field));
    assert!(value_refs.contains(&helper));
    let type_refs: Vec<SymbolId> = analysis.type_refs.values().copied().collect();
    assert!(type_refs.contains(&alias));
    assert!(type_refs.contains(&t));
}

#[test]
fn conflicting_declarations_and_exports_diagnose() {
    let analysis = analyze_file(
        "entry.tsp",
        r#"
class Dup { }
class Dup { }
let v: Int = 0;
let v: String = "";
interface I { m(): Int; }
class I { }
export default class A { }
export default class B { }
let x: Int = 0;
let y: Int = 0;
export { x as name };
export { y as name };
"#,
    );
    let messages = messages(&analysis);
    assert!(
        messages.contains("duplicate declaration of `Dup`"),
        "{messages}"
    );
    assert!(
        messages.contains("duplicate declaration of `v`"),
        "{messages}"
    );
    assert!(
        messages.contains("duplicate declaration of `I`"),
        "{messages}"
    );
    assert!(messages.contains("duplicate default export"), "{messages}");
    assert!(
        messages.contains("duplicate export of `name`"),
        "{messages}"
    );
}

// ----------------------------------------------------------------------
// Scopes, patterns, type-level bindings, loops
// ----------------------------------------------------------------------

#[test]
fn lexical_scopes_shadow_and_block_functions_hoist() {
    let analysis = analyze_file(
        "entry.tsp",
        r#"
let x: Int = 1;
function outer(): Int {
  let first = inner();
  let second = x;
  {
    let x: String = "shadow";
    let third = x;
  }
  return first;
  function inner(): Int { return 2 }
}
"#,
    );
    assert_clean(&analysis);
    let scope = entry_scope(&analysis);
    let outer_x = analysis.symbols.lookup_value(scope, "x").unwrap();
    let shadow_x = analysis
        .symbols
        .iter_scopes()
        .filter_map(|scope| scope.value_bindings.get("x").copied())
        .find(|symbol| *symbol != outer_x)
        .expect("shadowing binding");
    assert_ne!(outer_x, shadow_x);
    assert!(
        analysis.symbols.symbol(shadow_x).decl_span.start
            > analysis.symbols.symbol(outer_x).decl_span.start
    );

    let inner = analysis
        .symbols
        .iter_symbols()
        .find(|symbol| symbol.name == "inner")
        .expect("hoisted inner function");
    assert_eq!(inner.kind, SymbolKind::Function);

    let refs: Vec<SymbolId> = analysis.value_refs.values().copied().collect();
    assert!(refs.contains(&outer_x));
    assert!(refs.contains(&shadow_x));
    assert!(refs.contains(&inner.id));
}

#[test]
fn match_and_catch_patterns_bind_names() {
    let analysis = analyze_file(
        "entry.tsp",
        r#"
enum Shape { Circle(Int), Square(Int) }
function area(shape: Shape): Int {
  let result = match (shape) {
    Shape.Circle(radius) => radius,
    Shape.Square(side) => side,
    _ => 0
  };
  try {
    let value = result;
  } catch (error) {
    return error;
  }
  return result;
}
"#,
    );
    assert_clean(&analysis);
    let names: Vec<&str> = analysis
        .symbols
        .iter_symbols()
        .map(|symbol| symbol.name.as_str())
        .collect();
    for expected in ["Circle", "Square", "radius", "side", "error"] {
        assert!(
            names.contains(&expected),
            "missing symbol `{expected}` in {names:?}"
        );
    }
    let refs: Vec<SymbolId> = analysis.value_refs.values().copied().collect();
    for expected in ["radius", "side", "error"] {
        let symbol = analysis
            .symbols
            .iter_symbols()
            .find(|symbol| symbol.name == expected && symbol.module == analysis.modules.entry)
            .unwrap();
        assert!(
            refs.contains(&symbol.id),
            "pattern binding `{expected}` is referenced"
        );
    }
}

#[test]
fn type_blocks_and_infer_bindings_resolve() {
    let analysis = analyze_file(
        "entry.tsp",
        r#"
import type { Array } from "std/collections";

type Unwrap<T> = T extends Array<infer Item> ? Item : never;

type First<T> {
  type Local = T extends [infer Head, ...unknown[]] ? Head : never;
  return Local;
}
"#,
    );
    assert_clean(&analysis);
    let scope = entry_scope(&analysis);
    let unwrap = analysis.symbols.lookup_type(scope, "Unwrap").unwrap();
    let first = analysis.symbols.lookup_type(scope, "First").unwrap();
    assert_eq!(analysis.symbols.symbol(unwrap).kind, SymbolKind::TypeAlias);
    assert_eq!(analysis.symbols.symbol(first).kind, SymbolKind::TypeBlock);

    let names: Vec<&str> = analysis
        .symbols
        .iter_symbols()
        .map(|symbol| symbol.name.as_str())
        .collect();
    for expected in ["Item", "Head", "Local"] {
        assert!(
            names.contains(&expected),
            "missing type symbol `{expected}` in {names:?}"
        );
    }
    let refs: Vec<SymbolId> = analysis.type_refs.values().copied().collect();
    for expected in ["Item", "Head", "Local"] {
        let symbol = analysis
            .symbols
            .iter_symbols()
            .find(|symbol| symbol.name == expected)
            .unwrap();
        assert!(
            refs.contains(&symbol.id),
            "type binding `{expected}` is referenced"
        );
    }
    let array = analysis
        .symbols
        .lookup_type(scope, "Array")
        .expect("imported Array");
    assert!(refs.contains(&array), "imported `Array` is referenced");
}

#[test]
fn loop_labels_and_jumps_resolve() {
    let analysis = analyze_file(
        "entry.tsp",
        r#"
function run(): Int {
  outer: while (true) {
    for (let i = 0; i < 10; i++) {
      break outer;
      continue outer;
      break;
    }
  }
  return 0;
}
"#,
    );
    assert_clean(&analysis);
    assert_eq!(analysis.loop_targets.len(), 3);
    let mut targets: Vec<_> = analysis.loop_targets.values().copied().collect();
    targets.sort();
    targets.dedup();
    assert_eq!(
        targets.len(),
        2,
        "two loops are targeted (labeled while and inner for)"
    );
}

#[test]
fn illegal_jumps_diagnose() {
    let analysis = analyze_file(
        "entry.tsp",
        r#"
function bad(): Int {
  break;
  continue;
  while (true) { break missing; }
  while (true) { continue nowhere; }
  return 0;
}
"#,
    );
    let messages = messages(&analysis);
    assert!(messages.contains("`break` outside of a loop"), "{messages}");
    assert!(
        messages.contains("`continue` outside of a loop"),
        "{messages}"
    );
    assert!(messages.contains("unknown label `missing`"), "{messages}");
    assert!(messages.contains("unknown label `nowhere`"), "{messages}");
}

#[test]
fn disk_analysis_of_stdlib_process_module_works() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../stdlib/std/process.d.tsp");
    let analysis = analyze_disk_file(&path).expect("read stdlib process module");
    assert_clean(&analysis);
    assert!(analysis.modules.len() > 1);
}

#[test]
fn empty_module_reports_missing_export() {
    let fs = memory_fs(&[
        ("empty.tsp", "let secret: Int = 0;"),
        (
            "main.tsp",
            "import { nothing } from \"./empty\";\nlet x = nothing;",
        ),
    ]);
    let analysis = analyze_project("main.tsp", &fs);
    assert!(analysis.diagnostics.has_errors());
    let messages = messages(&analysis);
    assert!(
        messages.contains("module `./empty` has no exported member `nothing`"),
        "{messages}"
    );
}

#[test]
fn declare_global_declarations_resolve() {
    let source = r#"
declare global {
  let g: Int;
  interface G { m(): Int; }
  function helper(): Int;
}
let value: G = g;
let out = helper();
"#;
    let analysis = analyze_file("entry.tsp", source);
    assert_clean(&analysis);
    let scope = entry_scope(&analysis);
    let g = analysis.symbols.lookup_value(scope, "g").expect("global g");
    let helper = analysis
        .symbols
        .lookup_value(scope, "helper")
        .expect("global helper");
    let g_type = analysis.symbols.lookup_type(scope, "G").expect("global G");
    assert_eq!(analysis.symbols.symbol(g_type).kind, SymbolKind::Interface);
    assert!(!analysis.symbols.symbol(g).is_exported);

    let file = parse_entry(source);
    let value = find_variable(&file, "value");
    let value_ty = value.ty.as_ref().expect("value type");
    assert_eq!(
        analysis
            .type_refs
            .get(&(analysis.modules.entry, value_ty.id)),
        Some(&g_type)
    );
    let value_init = value.default.as_ref().expect("value initializer");
    assert_eq!(
        analysis
            .value_refs
            .get(&(analysis.modules.entry, value_init.id)),
        Some(&g)
    );

    let refs: Vec<SymbolId> = analysis.value_refs.values().copied().collect();
    assert!(refs.contains(&helper));
}

#[test]
fn absolute_path_graph_resolves_relative_imports() {
    let fs = memory_fs(&[
        (
            "/virtual/main.tsp",
            "import { value } from \"./lib/a\";\nlet x = value();",
        ),
        (
            "/virtual/lib/a.tsp",
            "export function value(): Int { return 1 }",
        ),
    ]);
    let analysis = analyze_project("/virtual/main.tsp", &fs);
    assert_clean(&analysis);
    assert!(analysis
        .modules
        .module_by_path("/virtual/lib/a.tsp")
        .is_some());
}

#[test]
fn module_resolution_tries_extensions_and_index_files() {
    let fs = memory_fs(&[
        ("a.tsp", "export let a: Int = 1;"),
        ("typed.d.tsp", "export let typed: Int = 1;"),
        ("pkg/index.tsp", "export let pkg: Int = 1;"),
        (
            "main.tsp",
            "import { a } from \"./a\";\n\
             import { typed } from \"./typed\";\n\
             import { pkg } from \"./pkg\";\n\
             let sum = a + typed + pkg;",
        ),
    ]);
    let analysis = analyze_project("main.tsp", &fs);
    assert_clean(&analysis);
    let typed = analysis
        .modules
        .module_by_path("typed.d.tsp")
        .expect("declaration file module");
    assert!(typed.is_declaration_file);
    assert!(analysis.modules.module_by_path("pkg/index.tsp").is_some());
}

#[test]
fn function_and_namespace_merge() {
    let analysis = analyze_file(
        "entry.tsp",
        r#"
function F(): Int { return 0 }
namespace F { export function g(): Int { return 1 } }
let a = F();
let b = F.g();
"#,
    );
    assert_clean(&analysis);
    let scope = entry_scope(&analysis);
    let f = analysis.symbols.lookup_value(scope, "F").expect("F");
    assert_eq!(analysis.symbols.symbol(f).kind, SymbolKind::Function);
    let g = analysis
        .symbols
        .lookup_member_in_namespace(f, "g")
        .expect("F.g");
    assert_eq!(analysis.symbols.symbol(g).kind, SymbolKind::Function);
    let refs: Vec<SymbolId> = analysis.value_refs.values().copied().collect();
    assert!(refs.contains(&f));
    assert!(refs.contains(&g));
}

#[test]
fn type_match_arms_bind_infer_and_block_aliases() {
    let source = r#"
import type { Array } from "std/collections";

type Elem<T> = match (T) {
  Array<infer Item> => Item,
  _ => never
};

type Resolved<T> = match (T) {
  Array<infer Item> => {
    type Alias = Item;
    return Alias;
  },
  _ => never
};
"#;
    let analysis = analyze_file("entry.tsp", source);
    assert_clean(&analysis);
    let scope = entry_scope(&analysis);
    let elem = analysis.symbols.lookup_type(scope, "Elem").unwrap();
    let resolved = analysis.symbols.lookup_type(scope, "Resolved").unwrap();
    assert_eq!(analysis.symbols.symbol(elem).kind, SymbolKind::TypeAlias);
    assert_eq!(
        analysis.symbols.symbol(resolved).kind,
        SymbolKind::TypeAlias
    );

    let refs: Vec<SymbolId> = analysis.type_refs.values().copied().collect();
    for name in ["Item", "Alias"] {
        let symbol = analysis
            .symbols
            .iter_symbols()
            .find(|symbol| symbol.name == name)
            .unwrap_or_else(|| panic!("missing type symbol `{name}`"));
        assert!(
            refs.contains(&symbol.id),
            "type binding `{name}` is referenced"
        );
    }
}

#[test]
fn colliding_node_ids_keep_references_and_loops_per_module() {
    let entry_source = r#"
import { result } from "./lib";
class LocalType {}
const marker: LocalType = new LocalType();
export const total: LocalType = marker;
function loop(): Int {
  let sum = 0;
  for (let index = 0; index < 3; index = index + 1) {
    if (index == 1) {
      break;
    }
    sum = sum + index;
  }
  return sum;
}
"#;
    let lib_source = r#"
import { Promise } from "std/async";
class LocalType {}
const marker: LocalType = new LocalType();
export const result: LocalType = marker;
function loop(): Int {
  let sum = 0;
  for (let index = 0; index < 3; index = index + 1) {
    if (index == 1) {
      break;
    }
    sum = sum + index;
  }
  return sum;
}
"#;
    let fs = memory_fs(&[("main.tsp", entry_source), ("lib.tsp", lib_source)]);
    let analysis = analyze_project("main.tsp", &fs);
    assert_clean(&analysis);

    let entry = analysis.modules.entry;
    let lib = analysis
        .modules
        .module_by_path("lib.tsp")
        .expect("library module is loaded")
        .id;
    assert_ne!(entry, lib);

    let entry_file = parse_entry(entry_source);
    let lib_file = parse_entry(lib_source);

    let entry_marker = find_variable(&entry_file, "marker");
    let lib_marker = find_variable(&lib_file, "marker");
    let entry_ty_node = entry_marker.ty.as_ref().expect("entry type annotation");
    let lib_ty_node = lib_marker.ty.as_ref().expect("lib type annotation");
    assert_eq!(
        entry_ty_node.id, lib_ty_node.id,
        "expected colliding type-annotation NodeIds"
    );
    let entry_type_ref = analysis
        .type_refs
        .get(&(entry, entry_ty_node.id))
        .copied()
        .expect("entry type reference");
    let lib_type_ref = analysis
        .type_refs
        .get(&(lib, lib_ty_node.id))
        .copied()
        .expect("lib type reference");
    assert_ne!(entry_type_ref, lib_type_ref);
    assert_eq!(analysis.symbols.symbol(entry_type_ref).name, "LocalType");
    assert_eq!(analysis.symbols.symbol(entry_type_ref).module, entry);
    assert_eq!(analysis.symbols.symbol(lib_type_ref).name, "LocalType");
    assert_eq!(analysis.symbols.symbol(lib_type_ref).module, lib);

    let entry_total = find_variable(&entry_file, "total");
    let lib_result = find_variable(&lib_file, "result");
    let entry_ref_expr = entry_total.default.as_deref().expect("entry initializer");
    let lib_ref_expr = lib_result.default.as_deref().expect("lib initializer");
    assert_eq!(
        entry_ref_expr.id, lib_ref_expr.id,
        "expected colliding reference NodeIds"
    );
    let entry_value_ref = analysis
        .value_refs
        .get(&(entry, entry_ref_expr.id))
        .copied()
        .expect("entry value reference");
    let lib_value_ref = analysis
        .value_refs
        .get(&(lib, lib_ref_expr.id))
        .copied()
        .expect("lib value reference");
    assert_ne!(entry_value_ref, lib_value_ref);
    assert_eq!(analysis.symbols.symbol(entry_value_ref).name, "marker");
    assert_eq!(analysis.symbols.symbol(entry_value_ref).module, entry);
    assert_eq!(analysis.symbols.symbol(lib_value_ref).name, "marker");
    assert_eq!(analysis.symbols.symbol(lib_value_ref).module, lib);

    let entry_break_ids: Vec<NodeId> = analysis
        .loop_targets
        .keys()
        .filter(|(module, _)| *module == entry)
        .map(|(_, node)| *node)
        .collect();
    let lib_break_ids: Vec<NodeId> = analysis
        .loop_targets
        .keys()
        .filter(|(module, _)| *module == lib)
        .map(|(_, node)| *node)
        .collect();
    assert_eq!(entry_break_ids.len(), 1);
    assert_eq!(lib_break_ids.len(), 1);
    assert_eq!(
        entry_break_ids[0], lib_break_ids[0],
        "expected colliding break NodeIds"
    );
    assert!(analysis
        .loop_targets
        .contains_key(&(entry, entry_break_ids[0])));
    assert!(analysis.loop_targets.contains_key(&(lib, lib_break_ids[0])));
}
