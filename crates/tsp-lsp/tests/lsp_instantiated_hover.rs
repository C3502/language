//! Hover presentation of call-site instantiated generic and overloaded
//! signatures.

mod common;

use common::{hover, open, position_at, server_with_stdlib};
use serde_json::Value;
use tsp_lsp::LspServer;

fn hover_text_at(server: &mut LspServer, uri: &str, position: Value) -> String {
    hover(server, uri, position)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn hover_text(server: &mut LspServer, uri: &str, source: &str, needle: &str) -> String {
    let index = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}`"));
    hover_text_at(server, uri, position_at(source, index))
}

const SOURCE: &str = "\
import { Array } from \"std/collections\"
import { Inject, Forward } from \"std\"

effect AskConfirm {
  confirm(prompt: String): Boolean
}

@Inject(AskConfirm)
interface ConfirmAction<T> {
  (): T
}

interface Action<T with E> {
  (): T with E
}

function withAutoConfirm<T>(@Forward fn: ConfirmAction<T>): T {
  return try {
    fn()
  } catch (AskConfirm.confirm(_), ctx) {
    ctx.resume(true)
  }
}

function identity<T>(value: T): T {
  return value
}

function runAction<T with E>(action: Action<T with E>): T with E {
  return action()
}

function confirmAndRead(): Int {
  @Inject const ui: AskConfirm
  ui.confirm(\"continue?\")
  return 42
}

export function demo(): Int {
  const doubled: Array<Int> = Array.from([1, 2], (x: Int) => x * 2)
  const value = identity(42)
  const confirmed = withAutoConfirm(() => confirmAndRead())
  const action: Action<Int> = () => doubled.length + value + confirmed
  return runAction(action)
}
";

#[test]
fn hover_shows_instantiated_signature_for_overloaded_method_call() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/overloaded-hover.tsp";
    let diagnostics = open(&mut server, uri, SOURCE);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );

    let hover = hover_text(&mut server, uri, SOURCE, "from([1, 2]");
    assert!(
        hover.contains("(method) Array.from<T, U, R = void>("),
        "overloaded method hover must keep the method label and head: {hover}"
    );
    assert!(
        hover.contains("items: ") && hover.contains("Int"),
        "overloaded method hover must instantiate parameter types: {hover}"
    );
    assert!(
        hover.contains("IndexedCallback<Int, Int>"),
        "overloaded method hover must substitute the mapper type argument: {hover}"
    );
    assert!(
        hover.contains("): Array<Int>"),
        "overloaded method hover must show the instantiated return type: {hover}"
    );
    assert!(
        !hover.contains("Array<T>"),
        "overloaded method hover must not keep the uninstantiated return type: {hover}"
    );
}

#[test]
fn hover_shows_instantiated_signature_for_standalone_generic_calls() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/generic-call-hover.tsp";
    let diagnostics = open(&mut server, uri, SOURCE);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );

    let identity = hover_text(&mut server, uri, SOURCE, "identity(42)");
    assert!(
        identity.contains("function identity<T>(value: Int): Int"),
        "standalone generic hover must instantiate parameters and return type: {identity}"
    );

    let forwarded = hover_text(
        &mut server,
        uri,
        SOURCE,
        "withAutoConfirm(() => confirmAndRead())",
    );
    assert!(
        forwarded.contains("function withAutoConfirm<T>(@Forward fn: ConfirmAction<Int>): Int"),
        "standalone generic hover must preserve @Forward and declared parameter names: {forwarded}"
    );

    let with_effects = hover_text(&mut server, uri, SOURCE, "runAction(action)");
    assert!(
        with_effects.contains("function runAction<T with E>(action: Action<Int>): Int with E"),
        "standalone generic hover must preserve the declared with clause: {with_effects}"
    );
}
