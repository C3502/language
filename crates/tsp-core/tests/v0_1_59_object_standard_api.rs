use tsp::stdlib::{contract_member, type_contract};
use tsp::{check, CheckPhase};

fn diagnostics(source: &str) -> Vec<tsp::CheckDiagnostic> {
    check(source).diagnostics
}

fn assert_ok(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostics for:\n{source}\ngot: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected `{expected}` for:\n{source}\ngot: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

#[test]
fn object_static_api_supports_own_property_introspection() {
    assert_ok(
        r#"
import type { Array } from "std/collections"

class Settings {
  theme: String = "dark"
  size: Number = 2
}

const settings = new Settings()
const assigned: Settings = Object.assign(settings, new Settings())
const keys: Array<String> = Object.keys(settings)
const values: Array<unknown> = Object.values(settings)
const entries: Array<[String, unknown]> = Object.entries(settings)
const hasTheme: Boolean = Object.hasOwn(settings, "theme")
const hasSymbol: Boolean = Object.hasOwn(settings, Symbol("theme"))
const same: Boolean = Object.is(settings, assigned)
"#,
    );
}

#[test]
fn object_static_api_checks_arguments_and_returns() {
    assert_code(
        r#"
class Box {
  value: Number = 1
}

const box = new Box()
Object.keys(1)
Object.values("text")
Object.entries(true)
Object.hasOwn(box, 1)
Object.assign(box, 1)
"#,
        "argument-type",
    );

    assert_code(
        r#"
import type { Array } from "std/collections"

class Box {
  value: Number = 1
}

const box = new Box()
const wrongKeys: Array<Number> = Object.keys(box)
const wrongAssigned: String = Object.assign(box, new Box())
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn object_contract_exposes_applicable_static_methods_only() {
    let object = type_contract("Object").expect("Object contract");
    for (name, signature) in [
        (
            "assign",
            "assign<T extends Object>(target: T, ...sources: Object[]): T",
        ),
        (
            "entries",
            "entries(target: Object): Array<[String, unknown]>",
        ),
        (
            "hasOwn",
            "hasOwn(target: Object, key: Union<String, Symbol>): Boolean",
        ),
        ("is", "is(a: unknown, b: unknown): Boolean"),
        ("keys", "keys(target: Object): Array<String>"),
        ("values", "values(target: Object): Array<unknown>"),
    ] {
        let (_, member) =
            contract_member(object, name, true).unwrap_or_else(|| panic!("missing Object.{name}"));
        assert_eq!(member.signature, signature, "Object.{name} signature");
    }

    for removed in [
        "create",
        "defineProperties",
        "defineProperty",
        "freeze",
        "fromEntries",
        "getPrototypeOf",
        "preventExtensions",
        "seal",
        "setPrototypeOf",
    ] {
        assert!(
            contract_member(object, removed, true).is_none(),
            "Object.{removed} must remain unavailable"
        );
    }
}
