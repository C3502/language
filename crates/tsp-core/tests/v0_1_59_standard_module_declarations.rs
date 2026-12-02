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

const values = new Array<Number>()
values.push("wrong")
values.nonexistent()

const map = new Map<String, Number>()
map.set(1, "wrong")

const controller = new AbortController()
controller.abort(1)
const aborted: Number = controller.signal.aborted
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

const values = new Array<Number>()
values.push(1)
const length: Number = values.length

const map = new Map<String, Number>()
map.set("key", 1)
const size: Number = map.size

const controller = new AbortController()
controller.abort()
const aborted: Boolean = controller.signal.aborted
"#,
    );

    assert!(found.is_empty(), "{found:#?}");
}
