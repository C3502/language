use tsp::check;
use tsp::stdlib::export;

fn diagnostic_codes(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code().to_owned())
        .collect()
}

#[test]
fn union_and_intersection_are_not_std_exports() {
    for name in ["Union", "Intersection"] {
        assert!(
            export("std", name).is_none(),
            "std must not export `{name}`"
        );
    }
}

#[test]
fn removed_utility_types_cannot_be_imported_from_std() {
    for name in ["Union", "Intersection"] {
        for keyword in ["", "type "] {
            let source = format!(
                "import {{ {keyword}{name} }} from \"std\"\nclass Named {{ name: String = \"named\" }}\nclass Aged {{ age: Number = 1 }}\nconst value: unknown = new Named()\nif (value instanceof {name}<Named, Aged>) {{}}\n"
            );
            let result = check(&source);
            assert!(
                result.diagnostics.iter().any(|entry| entry
                    .diagnostic
                    .message
                    .contains(&format!("does not export `{name}`"))),
                "importing `{name}` from std must fail: {:#?}",
                result.diagnostics
            );
        }
    }
}

#[test]
fn collection_members_are_checked_against_standard_contracts() {
    let codes = diagnostic_codes(
        r#"
import type { Hashable } from "std"
import type { Equatable } from "std/operator"
import { Array, Map, Set } from "std/collections"

class Key implements Hashable {
  equals(operand: Equatable): Boolean { return operand === this }
  hashCode(): Number { return 1 }
}

const values: Array<Number> = [1]

const map = new Map<Key, Number>()
map.set(1, "wrong")
map.nonexistent()

const set = new Set<Key>()
set.add("wrong")
set.nonexistent()
"#,
    );
    for expected in ["argument-type", "member-not-found"] {
        assert!(
            codes.iter().any(|code| code == expected),
            "missing {expected}: {codes:?}"
        );
    }
}

#[test]
fn async_and_weakref_members_are_checked_against_standard_contracts() {
    let codes = diagnostic_codes(
        r#"
import { AbortController, setTimeout, clearTimeout } from "std/async"
import { WeakRef } from "std"

class Box { value: Number = 1 }

setTimeout(1, "wrong")
clearTimeout("wrong")

const controller = new AbortController()
controller.abort(1)
const aborted: Number = controller.signal.aborted
const reason: String = controller.signal.reason

const reference = new WeakRef<Box>(new Box())
reference.deref(1)
new WeakRef<Box>("wrong")
"#,
    );
    assert!(
        codes.iter().any(|code| code == "argument-type"),
        "missing argument checking for async/WeakRef members: {codes:?}"
    );
    assert!(
        codes.iter().any(|code| code == "initializer-type-mismatch"),
        "missing return/property checking for async members: {codes:?}"
    );
}

#[test]
fn array_members_are_checked_against_standard_contracts() {
    let codes = diagnostic_codes(
        r#"
import { Array } from "std/collections"

const values: Array<Number> = [1]
values.push("wrong")
const popped: String = values.pop()
values.nonexistent()
"#,
    );
    for expected in [
        "argument-type",
        "initializer-type-mismatch",
        "member-not-found",
    ] {
        assert!(
            codes.iter().any(|code| code == expected),
            "missing {expected}: {codes:?}"
        );
    }
}

#[test]
fn primitive_and_ordinary_reference_collection_keys_are_accepted() {
    let codes = diagnostic_codes(
        r#"
import { Map, Set } from "std/collections"

class Box { value: Number = 1 }

const text = new Map<String, Number>()
const boxes = new Map<Box, Number>()
const numbers = new Set<Number>()
const moreBoxes = new Set<Box>()
"#,
    );
    assert!(
        codes.is_empty(),
        "primitive and ordinary-reference keys should be valid: {codes:?}"
    );
}
