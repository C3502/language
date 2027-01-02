//! LSP coverage for escaping effect rows (`<T with E>` / `(): R with E`).

mod common;

use common::{
    completion_labels, definition, hover, line_of, open, position_at, request, semantic_tokens,
    server_with_stdlib, tokens_on_line,
};
use serde_json::{json, Value};

const SOURCE: &str = "\
import { Inject, Error } from \"std\"
export effect Policy {
  allow(action: String): Boolean
}
export class ParseError extends Error {
  constructor(message: String) { super(message) }
}
export interface Action<T with E> {
  (): T with E
}
export interface Box<T with E> {
  run(): T with E
}
export class LazyBox<T with E> implements Box<T with E> {
  private fn: Action<T with E>
  constructor(fn: Action<T with E>) { this.fn = fn }
  run(): T with E { return this.fn() }
}
export class UnusedRow<T with UnusedE> {
  value: T
  constructor(value: T) { this.value = value }
}
export class Plain {
  with: Int = 1
}
const plain = new Plain()
const value = plain.with
const pure: Box<Int> = new LazyBox(() => 1)
const effectful: Box<Int with Policy, ParseError> = new LazyBox(() => {
  @Inject const policy: Policy
  const flag = value > 0
  if (flag) { throw new ParseError(\"x\") }
  return policy.allow(\"save\") ? 1 : 0
})
const pureValue: Int = pure.run()
const handled: Int = try {
  effectful.run()
} catch ((e: ParseError)) {
  0
} catch (Policy.allow(_), ctx) {
  ctx.resume(true)
}
export function useOutputs(): Int { return pureValue + handled }
";

fn offset_of(source: &str, marker: &str) -> usize {
    source
        .find(marker)
        .unwrap_or_else(|| panic!("missing marker `{marker}`"))
}

fn hover_text(server: &mut tsp_lsp::LspServer, uri: &str, source: &str, index: usize) -> String {
    let response = hover(server, uri, position_at(source, index));
    response["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn open_source() -> (tsp_lsp::LspServer, &'static str, Vec<Value>) {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/effect_rows.tsp";
    let diagnostics = open(&mut server, uri, SOURCE);
    (server, uri, diagnostics)
}

#[test]
fn effect_row_source_is_type_checked_cleanly() {
    let (_server, _uri, diagnostics) = open_source();
    let errors: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic["code"]
                .as_str()
                .is_some_and(|code| code.starts_with('E'))
        })
        .collect();
    assert!(errors.is_empty(), "unexpected type errors: {errors:?}");
    let unused: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic["code"].as_str() == Some("unused-type-parameter")
                && diagnostic["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("UnusedE"))
        })
        .collect();
    assert_eq!(unused.len(), 1, "diagnostics: {diagnostics:?}");
}

#[test]
fn hover_formats_effect_rows_on_declarations_and_callables() {
    let (mut server, uri, _diagnostics) = open_source();

    let interface = hover_text(
        &mut server,
        uri,
        SOURCE,
        offset_of(SOURCE, "Action<T with E>"),
    );
    assert!(
        interface.contains("interface Action<T with E>"),
        "hover: {interface}"
    );

    let callable = hover_text(
        &mut server,
        uri,
        SOURCE,
        offset_of(SOURCE, "run(): T with E {"),
    );
    assert!(
        callable.contains("LazyBox.run(): T with E"),
        "hover: {callable}"
    );

    let interface_method = hover_text(
        &mut server,
        uri,
        SOURCE,
        offset_of(SOURCE, "run(): T with E\n}"),
    );
    assert!(
        interface_method.contains("Box.run(): T with E"),
        "hover: {interface_method}"
    );

    let type_ref = hover_text(
        &mut server,
        uri,
        SOURCE,
        offset_of(SOURCE, "Box<Int with Policy, ParseError>"),
    );
    assert!(type_ref.contains("Box<T with E>"), "hover: {type_ref}");

    let plain = hover_text(&mut server, uri, SOURCE, offset_of(SOURCE, "plain.with"));
    assert!(plain.contains("Plain"), "hover: {plain}");
}

#[test]
fn hovering_and_defining_effect_row_variables_resolves_to_the_declaration() {
    let (mut server, uri, _diagnostics) = open_source();

    let decl_index =
        offset_of(SOURCE, "interface Action<T with E>") + "interface Action<T with ".len();
    let decl_hover = hover_text(&mut server, uri, SOURCE, decl_index);
    assert!(
        decl_hover.contains("E in Action<T with E>"),
        "hover: {decl_hover}"
    );

    let use_index = offset_of(SOURCE, "(): T with E") + "(): T with ".len();
    let use_hover = hover_text(&mut server, uri, SOURCE, use_index);
    assert!(
        use_hover.contains("E in Action<T with E>"),
        "hover: {use_hover}"
    );

    let location = definition(&mut server, uri, position_at(SOURCE, use_index));
    let location = location
        .as_array()
        .and_then(|items| items.first().cloned())
        .unwrap_or(location);
    assert_eq!(location["uri"], json!(uri), "definition: {location}");
    assert_eq!(
        location["range"]["start"]["line"].as_u64(),
        Some(7),
        "definition: {location}"
    );

    let references = request(
        &mut server,
        20,
        "textDocument/references",
        json!({
            "textDocument": {"uri": uri},
            "position": position_at(SOURCE, decl_index),
            "context": {"includeDeclaration": true}
        }),
    );
    let references = references.as_array().expect("references array");
    assert_eq!(references.len(), 2, "references: {references:?}");
    assert!(
        references
            .iter()
            .any(|reference| reference["range"]["start"]["line"].as_u64() == Some(7)),
        "references: {references:?}"
    );
    assert!(
        references
            .iter()
            .any(|reference| reference["range"]["start"]["line"].as_u64() == Some(8)),
        "references: {references:?}"
    );
}

#[test]
fn defining_effect_row_arguments_resolves_types() {
    let (mut server, uri, _diagnostics) = open_source();

    let policy_index =
        offset_of(SOURCE, "Box<Int with Policy, ParseError>") + "Box<Int with ".len();
    let policy_location = definition(&mut server, uri, position_at(SOURCE, policy_index));
    let policy_location = policy_location
        .as_array()
        .and_then(|items| items.first().cloned())
        .unwrap_or(policy_location);
    assert_eq!(policy_location["uri"], json!(uri));
    assert_eq!(policy_location["range"]["start"]["line"].as_u64(), Some(1));

    let parse_index = policy_index + "Policy, ".len();
    let parse_location = definition(&mut server, uri, position_at(SOURCE, parse_index));
    let parse_location = parse_location
        .as_array()
        .and_then(|items| items.first().cloned())
        .unwrap_or(parse_location);
    assert_eq!(parse_location["uri"], json!(uri));
    assert_eq!(parse_location["range"]["start"]["line"].as_u64(), Some(4));
}

#[test]
fn semantic_tokens_keep_contextual_with_and_classify_row_parameters() {
    let (mut server, uri, _diagnostics) = open_source();
    let tokens = semantic_tokens(&mut server, uri, SOURCE);

    // Contextual `with` inside effect rows is not classified.
    let with_tokens: Vec<_> = tokens.iter().filter(|token| token.text == "with").collect();
    assert_eq!(
        with_tokens.len(),
        2,
        "only `Plain.with` positions should be tokenized: {with_tokens:?}"
    );
    for token in with_tokens {
        assert_eq!(token.token_type, "property", "token: {token:?}");
    }

    let decl_line = line_of(SOURCE, "interface Action<T with E>");
    let e_tokens = tokens_on_line(&tokens, decl_line, "E");
    assert!(
        e_tokens
            .iter()
            .any(|token| token.token_type == "typeParameter"),
        "E should be a typeParameter token: {e_tokens:?}"
    );
    let row_use_line = decl_line + 1;
    let use_e = tokens_on_line(&tokens, row_use_line, "E");
    assert!(
        use_e
            .iter()
            .any(|token| token.token_type == "typeParameter"),
        "row use E should be a typeParameter token: {use_e:?}"
    );
    assert!(
        tokens_on_line(&tokens, row_use_line, "with").is_empty(),
        "contextual with should not be classified"
    );
}

#[test]
fn unused_effect_row_parameters_are_reported_but_used_ones_are_not() {
    let (mut server, uri, _diagnostics) = open_source();
    let decl_line = line_of(SOURCE, "interface Box<T with E>");
    let tokens = semantic_tokens(&mut server, uri, SOURCE);
    let e_tokens = tokens_on_line(&tokens, decl_line, "E");
    assert!(
        e_tokens
            .iter()
            .any(|token| token.token_type == "typeParameter"),
        "E token: {e_tokens:?}"
    );

    // `UnusedE` has no row uses, so it is flagged; the used rows are not.
    let unused_line = line_of(SOURCE, "export class UnusedRow<T with UnusedE>");
    let (_, _, diagnostics) = open_source();
    let unused: Vec<_> = diagnostics
        .iter()
        .filter(|item| item["code"].as_str() == Some("unused-type-parameter"))
        .collect();
    assert_eq!(unused.len(), 1, "unused: {unused:?}");
    assert!(
        unused[0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("UnusedE")),
        "unused: {unused:?}"
    );
    assert_eq!(
        unused[0]["range"]["start"]["line"].as_u64(),
        Some(unused_line as u64)
    );
}

#[test]
fn completion_mentions_effectful_members() {
    let (mut server, uri, _diagnostics) = open_source();
    // Completing members on the pure box still lists `run`.
    let index = offset_of(SOURCE, "pure.run") + "pure.".len();
    let position = position_at(SOURCE, index);
    let labels = completion_labels(&mut server, uri, position.clone());
    assert!(
        labels.iter().any(|label| label == "run"),
        "labels: {labels:?}"
    );

    let response = request(
        &mut server,
        40,
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": position}),
    );
    let items = response["items"].as_array().expect("completion items");
    let run = items
        .iter()
        .find(|item| item["label"] == "run")
        .expect("run item");
    let detail = run["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("with E"), "detail: {detail}");
}
