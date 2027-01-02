//! Hover, navigation, completion, and symbol coverage for `effect`
//! declarations, `Eff.op` handlers, `resume`, and `TryExpression`.

mod common;

use common::{
    assert_token, completion_labels, definition, hover, line_of, open, position_at, position_in,
    semantic_tokens, server_with_stdlib, tokens_on_line,
};
use serde_json::Value;
use tsp_lsp::LspServer;

fn hover_text_at(server: &mut LspServer, uri: &str, position: Value) -> String {
    let response = hover(server, uri, position);
    response["contents"]["value"]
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
import { Inject, Error } from \"std\"
class Denied extends Error {}
effect AskConfirm {
  confirm(prompt: String): Boolean
}
effect State<T> {
  get(): T
  put(value: T): void
}
function ask(): Boolean {
  @Inject const ui: AskConfirm
  return try {
    ui.confirm(\"ready\")
  } catch (AskConfirm.confirm(prompt), ctx) {
    ctx.resume(true)
  }
}
async function askAsync(): Promise<Boolean, void> {
  @Inject const ui: AskConfirm
  return try {
    ui.confirm(\"ready\")
  } catch (AskConfirm.confirm(prompt), ctx) {
    return await ctx.resume(true)
  }
}
function stateful(): Int {
  @Inject const state: State<Int>
  const value = try {
    state.get()
  } catch (State<Int>.get(), ctx) {
    ctx.resume(1)
  }
  return value
}
function fallback(): Int {
  @Inject const state: State<Int>
  return try {
    state.get()
  } catch (State.get(), ctx) {
    ctx.resume(2)
  }
}
";

#[test]
fn hover_shows_effect_declarations_and_operations() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/effect-hover.tsp";
    let _ = open(&mut server, uri, SOURCE);

    let declaration = hover_text(&mut server, uri, SOURCE, "AskConfirm {");
    assert!(
        declaration.contains("effect AskConfirm"),
        "hover: {declaration}"
    );

    let generic = hover_text(&mut server, uri, SOURCE, "State<T> {");
    assert!(generic.contains("effect State<T>"), "hover: {generic}");

    let catch_target = hover_text(&mut server, uri, SOURCE, "AskConfirm.confirm(prompt), ctx)");
    assert!(
        catch_target.contains("effect AskConfirm"),
        "catch target hover: {catch_target}"
    );

    let operation = hover_text(&mut server, uri, SOURCE, "confirm(prompt), ctx)");
    assert!(
        operation.contains("confirm(prompt: String): Boolean"),
        "operation hover: {operation}"
    );

    let call_at = SOURCE.find("ui.confirm(\"ready\")").unwrap() + "ui.".len();
    let call_site = hover_text_at(&mut server, uri, position_at(SOURCE, call_at));
    assert!(
        call_site.contains("confirm(prompt: String): Boolean"),
        "call site hover: {call_site}"
    );
}

#[test]
fn hover_shows_catch_context_signatures() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/effect-resume-hover.tsp";
    let _ = open(&mut server, uri, SOURCE);

    let sync_ctx = hover_text(&mut server, uri, SOURCE, "ctx.resume(true)");
    assert!(
        sync_ctx.contains("(parameter) ctx: CatchContext<")
            && sync_ctx.contains("Boolean, Boolean"),
        "sync ctx hover: {sync_ctx}"
    );

    let prompt_at =
        SOURCE.find("AskConfirm.confirm(prompt)").unwrap() + "AskConfirm.confirm(".len();
    let prompt_hover = hover_text_at(&mut server, uri, position_at(SOURCE, prompt_at));
    assert!(
        prompt_hover.contains("(parameter) prompt: String"),
        "effect catch arg hover: {prompt_hover}"
    );

    let async_at = SOURCE.find("await ctx.resume(true)").unwrap() + "await ".len();
    let async_ctx = hover_text_at(&mut server, uri, position_at(SOURCE, async_at));
    assert!(
        async_ctx.contains("CatchContext<") && async_ctx.contains("Promise<Boolean"),
        "async ctx hover: {async_ctx}"
    );

    let generic_ctx = hover_text(&mut server, uri, SOURCE, "ctx.resume(1)");
    assert!(
        generic_ctx.contains("(parameter) ctx: CatchContext<") && generic_ctx.contains("Int, Int"),
        "generic ctx hover: {generic_ctx}"
    );

    let method_at = SOURCE.find("ctx.resume(true)").unwrap() + "ctx.".len();
    let method_hover = hover_text_at(&mut server, uri, position_at(SOURCE, method_at));
    assert!(
        method_hover.contains("CatchContext.resume(value: Boolean): Boolean")
            && !method_hover.contains("ResumeValue")
            && !method_hover.contains("@Throws("),
        "resume method hover: {method_hover}"
    );
}

#[test]
fn effect_navigation_completion_and_symbols() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/effect-nav.tsp";
    let _ = open(&mut server, uri, SOURCE);

    let target = definition(
        &mut server,
        uri,
        position_in(SOURCE, "catch (AskConfirm.confirm", "AskConfirm"),
    );
    let text = target.to_string();
    assert!(
        text.contains("effect-nav.tsp") && text.contains("range"),
        "definition: {target}"
    );

    let after_dot = SOURCE.find("ui.confirm(\"ready\")").unwrap() + "ui.".len();
    let labels = completion_labels(&mut server, uri, position_at(SOURCE, after_dot));
    assert!(
        labels.iter().any(|label| label == "confirm"),
        "completion missing `confirm`: {labels:?}"
    );

    let symbols = common::request(
        &mut server,
        9,
        "textDocument/documentSymbol",
        serde_json::json!({ "textDocument": { "uri": uri } }),
    );
    let names: Vec<String> = symbols
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|symbol| symbol["name"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        names.iter().any(|name| name == "AskConfirm"),
        "document symbols: {names:?}"
    );
    assert!(
        names.iter().any(|name| name == "State"),
        "document symbols: {names:?}"
    );
}

#[test]
fn hover_covers_try_expressions_and_handler_pattern_bindings() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/effect-try-hover.tsp";
    let _ = open(&mut server, uri, SOURCE);

    let try_at = SOURCE.find("const value = try {").unwrap() + "const value = ".len();
    let try_hover = hover_text_at(&mut server, uri, position_at(SOURCE, try_at));
    assert!(
        try_hover.contains("try expression: Int"),
        "try expression hover: {try_hover}"
    );

    let pattern = hover_text(&mut server, uri, SOURCE, "prompt), ctx)");
    assert!(
        pattern.contains("prompt") && pattern.contains("String"),
        "handler pattern hover: {pattern}"
    );
}

#[test]
fn resume_binding_is_classified_as_a_parameter_token() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/effect-resume-tokens.tsp";
    let _ = open(&mut server, uri, SOURCE);

    let tokens = semantic_tokens(&mut server, uri, SOURCE);
    let catch_line = line_of(SOURCE, "AskConfirm.confirm(prompt), ctx)");
    assert_token(&tokens, catch_line, "ctx", "parameter", Some("declaration"));
}

#[test]
fn effect_keyword_uses_textmate_and_operations_are_functions() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/effect-semantic-tokens.tsp";
    let source = "\
export effect AskConfirm {
  confirm(): Boolean
}
export effect State<T> {
  get(): T
}
const effect = 1
";
    let _ = open(&mut server, uri, source);

    let tokens = semantic_tokens(&mut server, uri, source);
    let ask_line = line_of(source, "export effect AskConfirm");
    let state_line = line_of(source, "export effect State<T>");
    assert!(
        tokens_on_line(&tokens, ask_line, "effect").is_empty(),
        "the contextual `effect` keyword must not receive a semantic token"
    );
    assert!(
        tokens_on_line(&tokens, state_line, "effect").is_empty(),
        "the contextual `effect` keyword must not receive a semantic token"
    );
    assert_token(&tokens, ask_line, "AskConfirm", "interface", None);
    assert_token(&tokens, state_line, "State", "interface", None);
    assert_token(
        &tokens,
        line_of(source, "get(): T"),
        "get",
        "function",
        None,
    );
    assert_token(
        &tokens,
        line_of(source, "const effect = 1"),
        "effect",
        "variable",
        None,
    );
}
