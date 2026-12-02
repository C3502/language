use tsp::project::ProjectSource;
use tsp::{check, check_project_sources};

#[test]
fn operator_exports_are_private_to_their_module_until_imported() {
    let operators = tsp::stdlib::module_exports("std/operator").unwrap();
    assert_eq!(operators.len(), 21);
    for export in operators {
        assert!(tsp::stdlib::export("std", export.name).is_none());
        let source = format!("import type {{ {} }} from \"std\"", export.name);
        let result = check(&source);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|entry| entry.code() == "unknown-std-export"),
            "{source}: {:?}",
            result.diagnostics
        );
    }
    let result = check("let order: Ordering\ninterface Plain extends Addition {}");
    for name in ["Ordering", "Addition"] {
        assert!(
            result.diagnostics.iter().any(|entry| entry
                .diagnostic
                .message
                .contains(&format!("cannot find type name `{name}`"))),
            "{:?}",
            result.diagnostics
        );
    }
}

#[test]
fn operator_aliases_and_reexports_survive_an_import_free_use_site() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "operators.tsp",
            r#"
export type { Addition as Sum } from "std/operator"
export { Ordering as Order } from "std/operator"
export * as Ops from "std/operator"
"#,
        ),
        ProjectSource::new("api.tsp", r#"export * from "./operators""#),
        ProjectSource::new(
            "vector.tsp",
            r#"
import { Ops, Order } from "./api"
import type { Sum as Plus } from "./api"
export class Vector implements Plus<Number, String>, Ops.Comparable {
  add(step: Number): String { return "sum" }
  compareTo(other: Vector): Order { return Order.Equal }
}
"#,
        ),
        ProjectSource::new("facade.tsp", r#"export { Vector as V } from "./vector""#),
        ProjectSource::new(
            "use.tsp",
            r#"
import { V } from "./facade"
interface Plus {}
const vector = new V()
const sum: String = vector + 1
const ordered: Boolean = vector < vector
const primitive: Number = 1 + 2
"#,
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn ordinary_named_imports_and_reexports_keep_protocols_in_type_space() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "api.tsp",
            r#"import { Addition as Add } from "std/operator"
               export { Add as Sum }"#,
        ),
        ProjectSource::new(
            "use.tsp",
            r#"import { Sum } from "./api"
               class Counter implements Sum<Number> {
                 add(step: Number) { return this }
               }
               const counter: Counter = new Counter() + 1
               const invalid = Sum"#,
        ),
    ]);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(
        diagnostics[0].diagnostic.code.as_deref(),
        Some("type-only-import-value"),
        "{diagnostics:#?}"
    );
    assert_eq!(diagnostics[0].path.to_str(), Some("use.tsp"));
}

#[test]
fn type_only_reexports_require_type_imports_through_a_barrel() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new("types.tsp", r#"export type * from "std/operator""#),
        ProjectSource::new("api.tsp", r#"export * from "./types""#),
        ProjectSource::new(
            "use.tsp",
            r#"import { Addition } from "./api"
               import type { Addition as Sum } from "./api"
               interface Increment extends Sum<Number> {}"#,
        ),
    ]);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(
        diagnostics[0].diagnostic.code.as_deref(),
        Some("module-export-kind")
    );
    assert_eq!(diagnostics[0].path.to_str(), Some("use.tsp"));
}

#[test]
fn inherited_reexported_index_writes_require_void() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new("api.tsp", r#"export * from "std/operator""#),
        ProjectSource::new(
            "store.tsp",
            r#"import type * as Ops from "./api"
               interface Store extends Ops.IndexWritable<Number, String> {}
               class Bad implements Store {
                 set(index: Number, value: String): Number { return 1 }
               }
               class Good implements Store {
                 set(index: Number, value: String): void {}
               }"#,
        ),
    ]);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(
        diagnostics[0].diagnostic.code.as_deref(),
        Some("implements-member-type")
    );
    assert!(
        diagnostics[0].diagnostic.message.contains("`Bad`"),
        "{diagnostics:#?}"
    );
}

#[test]
fn index_writes_check_inferred_setter_returns() {
    let result = check(
        r#"import { IndexWritable } from "std/operator"
           class Good implements IndexWritable<Number, String> {
             set(index: Number, value: String) {}
           }
           class Bad implements IndexWritable<Number, String> {
             set(index: Number, value: String) { return 1 }
           }"#,
    );
    assert_eq!(result.diagnostics.len(), 1, "{:#?}", result.diagnostics);
    assert_eq!(result.diagnostics[0].code(), "implements-member-type");
    assert!(result.diagnostics[0].diagnostic.message.contains("`Bad`"));
}

#[test]
fn operators_use_the_receivers_overloads_across_modules() {
    let use_site = r#"import { Table } from "./model"
const table = new Table()
const literal: "first" = table[1]
const literalSum: "first" = table + 1
const named: "entry" = table["key"]
const label: Number = table["label"]
function update(key: String): void {
  table[key] = "ok"
  table["key"] = "ok"
  table[key] = false
  table["key"] = false
}"#;
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "model.d.tsp",
            r#"import { Addition, IndexReadable, IndexWritable } from "std/operator"
               export class Table implements Addition<Number, String>, IndexReadable<Number, String>, IndexWritable<Number, String> {
                 label: Number
                 add(key: Number): String
                 add(key: 1): "first"
                 get(key: Number): String
                 get(key: 1): "first"
                 get(key: String): "entry"
                 set(key: Number, value: String): void
                 set(key: String, value: String): void
                 set(key: String, value: Boolean): Number
               }"#,
        ),
        ProjectSource::new("use.tsp", use_site),
    ]);
    let writes = diagnostics
        .iter()
        .map(|entry| {
            assert_eq!(entry.path.to_str(), Some("use.tsp"), "{diagnostics:#?}");
            assert_eq!(
                entry.diagnostic.code.as_deref(),
                Some("operator-protocol"),
                "{diagnostics:#?}"
            );
            assert!(entry.diagnostic.message.contains("IndexWritable.set"));
            let span = entry.diagnostic.span;
            &use_site[span.start..span.end]
        })
        .collect::<Vec<_>>();
    assert_eq!(writes, ["table[key] = false", r#"table["key"] = false"#]);
}

#[test]
fn comparison_overloads_keep_the_required_result_types() {
    let source = r#"import { Comparable, Equatable, Ordering } from "std/operator"
declare class Key implements Comparable<Number>, Equatable<Number> {
  compareTo(value: Number): Ordering
  compareTo(value: String): Number
  equals(value: Number): Boolean
  equals(value: String): Number
}
const key = new Key()
const ordered: Boolean = key < 1
const equal: Boolean = key == 1
const badOrder = key < "x"
const badEquality = key == "x"
"#;
    let result = check(source);
    let errors = result
        .diagnostics
        .iter()
        .map(|entry| {
            let span = entry.diagnostic.span;
            (entry.code(), &source[span.start..span.end])
        })
        .collect::<Vec<_>>();
    assert_eq!(
        errors,
        [
            ("operator-protocol", r#"key < "x""#),
            ("operator-protocol", r#"key == "x""#),
        ]
    );
}

#[test]
fn local_protocol_and_ordering_spellings_do_not_confer_identity() {
    let result = check(
        r#"
import type { Addition as RealAddition, Comparable } from "std/operator"
interface Addition { add(other: Number): Number }
class Local implements Addition {
  add(other: Number): Number { return other }
}
enum Ordering { Equal = 1 }
class Bad implements Comparable {
  compareTo(other: Bad): Ordering { return Ordering.Equal }
}
const invalid = new Local() + 1
"#,
    );
    for code in ["operator-protocol", "implements-member-type"] {
        assert!(
            result.diagnostics.iter().any(|entry| entry.code() == code),
            "{:?}",
            result.diagnostics
        );
    }
}

#[test]
fn hashable_inherits_canonical_equality_with_a_receiver_default() {
    let use_site = r#"
import { Key } from "./key"
const key = new Key()
const valid: Boolean = key == key
const invalid = key == "other"
"#;
    let diagnostics = check_project_sources(&[
        ProjectSource::new("hash.tsp", r#"export type { Hashable as Hash } from "std""#),
        ProjectSource::new(
            "key.tsp",
            r#"
import type { Hash } from "./hash"
interface Equatable { unrelated(): void }
export class Key implements Hash {
  hashCode(): Number { return 1 }
  equals(other: Key): Boolean { return true }
}
"#,
        ),
        ProjectSource::new("use.tsp", use_site),
    ]);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(
        diagnostics[0].path.to_str(),
        Some("use.tsp"),
        "{diagnostics:#?}"
    );
    assert_eq!(
        diagnostics[0].diagnostic.code.as_deref(),
        Some("operator-protocol"),
        "{diagnostics:#?}"
    );
    let span = diagnostics[0].diagnostic.span;
    assert_eq!(&use_site[span.start..span.end], r#"key == "other""#);
}
