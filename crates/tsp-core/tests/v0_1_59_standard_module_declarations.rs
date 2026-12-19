use tsp::check;

fn diagnostics(source: &str) -> Vec<(String, String)> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| (diagnostic.code().to_owned(), diagnostic.diagnostic.message))
        .collect()
}

#[test]
fn collection_and_async_declarations_check_members_and_signatures() {
    let found = diagnostics(
        r#"
import { Array, Map } from "std/collections"
import { AbortController } from "std/async"

const values = new Array<Int>()
values.push("wrong")
values.nonexistent()

const map = new Map<String, Int>()
map.set(1, "wrong")

const controller = new AbortController()
controller.abort(1)
const aborted: Int = controller.signal.aborted
"#,
    );

    let has = |code: &str, text: &str| {
        found
            .iter()
            .any(|(actual_code, message)| actual_code == code && message.contains(text))
    };
    assert!(
        has("argument-type", "Array.push"),
        "missing Array.push argument diagnostic: {found:#?}"
    );
    assert!(
        has("member-not-found", "nonexistent"),
        "missing missing-member diagnostic: {found:#?}"
    );
    assert!(
        has("argument-type", "Map.set"),
        "missing Map.set argument diagnostic: {found:#?}"
    );
    assert!(
        has("argument-type", "AbortController.abort"),
        "missing AbortController.abort argument diagnostic: {found:#?}"
    );
    assert!(
        has("initializer-type-mismatch", "Boolean"),
        "missing AbortSignal.aborted type diagnostic: {found:#?}"
    );
}

#[test]
fn collection_and_async_declarations_accept_valid_calls() {
    let found = diagnostics(
        r#"
import { Array, Map } from "std/collections"
import { AbortController } from "std/async"

const values = new Array<Int>()
values.push(1)
const length: Int = values.length

const map = new Map<String, Int>()
map.set("key", 1)
const size: Int = map.size

const controller = new AbortController()
controller.abort()
const aborted: Boolean = controller.signal.aborted
"#,
    );

    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn std_types_utility_and_protocol_declarations_type_check() {
    let found = diagnostics(
        r#"
import type {
  Awaitable,
  Callable,
  Cloneable,
  Constructor,
  ConstructorParameters,
  Disposable,
  Exclude,
  Extract,
  Hashable,
  InstanceType,
  NonNullable,
  Nullish,
  Nullable,
  Optional,
  Parameters,
  ReturnType,
} from "std/types"
import { Error } from "std"
import { Promise } from "std/async"

class Resource implements Disposable<void>, Cloneable<Resource>, Hashable {
  dispose(): void {}
  clone(): Resource { return this }
  equals(operand: Resource): Boolean { return this === operand }
  hashCode(): Int { return 1 }
}

type Values = Exclude<Int | String, String>
type Kept = Extract<Int | String, String>
type Present = NonNullable<Optional<String>>
type Args = Parameters<Callable<[String, Int], Boolean>>
type Result = ReturnType<Callable<[String, Int], Boolean>>
type Ready = Awaitable<Int, Error>

const excluded: Values = 1
const kept: Kept = "x"
const present: Present = "x"
const args: Args = ["a", 1]
const result: Result = true
const ready: Ready = Promise.resolve(1)
const optional: Optional<Int> = undefined
const nullable: Nullable<Int> = null
const nullish: Nullish<Int> = null
declare const handler: Callable<[String, Int], Boolean>
const handlerResult: Boolean = handler("a", 1)
"#,
    );
    assert!(found.is_empty(), "{found:#?}");
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn std_prelude_object_and_primitive_rules_are_enforced() {
    let found = diagnostics(
        r#"
const pattern = new RegExp("a")
const matched: Boolean = pattern.test("a")
import type { Array } from "std/collections"
const values: Array<Int> = [1]
"#,
    );
    assert!(found.is_empty(), "{found:#?}");

    for (source, code) in [
        ("import type { Symbol } from \"std\"", "unknown-std-export"),
        (
            "import { AnnotationRetention } from \"std\"",
            "unknown-std-export",
        ),
        (
            "import type { Optional } from \"std\"",
            "unknown-std-export",
        ),
        ("const x: Int = (1).valueOf()", "member-not-found"),
        ("const x: String = \"a\".valueOf()", "member-not-found"),
        ("const x: Boolean = true.valueOf()", "member-not-found"),
        ("const x: BigInt = 1n.valueOf()", "member-not-found"),
        ("const x = Object.keys(1)", "member-not-found"),
        ("const x = new Int(1)", "not-constructible"),
    ] {
        let found = diagnostics(source);
        assert!(
            found.iter().any(|(actual, _)| actual == code)
                || found.iter().any(|(actual, _)| actual.contains(code)),
            "expected `{code}` for `{source}`: {found:#?}"
        );
    }
}
