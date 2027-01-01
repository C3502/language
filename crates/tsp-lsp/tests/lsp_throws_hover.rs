//! Hover coverage for `@Throws` declarations and first-class function types.

mod common;

use common::{hover, open, server_with_stdlib};
use serde_json::json;

#[test]
fn hover_shows_throws_on_declarations_and_callback_variables() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/throws-hover.tsp";
    let source = "\
import { Throws, Error } from \"std\"
class ParseError extends Error {}
@Throws(ParseError)
function parse(value: Int): Int { throw new ParseError() }
let cb: @Throws(ParseError) (value: Int) => Int = parse
cb(1)
";
    let _ = open(&mut server, uri, source);
    let callback = hover(&mut server, uri, json!({ "line": 4, "character": 5 }));
    let text = callback["contents"]["value"].as_str().unwrap_or_default();
    assert!(text.contains("@Throws(ParseError)"), "hover: {callback}");
    assert!(text.contains("(value: Int) => Int"), "hover: {callback}");

    let declaration = hover(&mut server, uri, json!({ "line": 3, "character": 10 }));
    let text = declaration["contents"]["value"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("function parse"), "hover: {declaration}");
    assert!(!text.is_empty());
}

#[test]
fn hover_shows_inferred_throws_for_omitted_contracts() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/inferred-throws-hover.tsp";
    let source = "\
import { Throws, Error } from \"std\"
class ParseError extends Error {}
class IoError extends Error {}
function parse(): Int { throw new ParseError() }
class Service {
  value: Int = 0
  constructor() { throw new ParseError() }
  run(): Int { throw new ParseError() }
  get current(): Int { throw new IoError() }
  set current(value: Int) { throw new IoError() }
}
class Implicit {
  value: Int = parse()
}
const instance = new Implicit()
";
    let _ = open(&mut server, uri, source);

    let function = hover_at(&mut server, uri, source, "parse(): Int {");
    assert!(
        function.contains("@Throws(ParseError)\nfunction parse(): Int"),
        "function hover: {function}"
    );

    let constructor = hover_at(&mut server, uri, source, "constructor() {");
    assert!(
        constructor.contains("@Throws(ParseError)\n(constructor) Service.constructor()"),
        "constructor hover: {constructor}"
    );

    let method = hover_at(&mut server, uri, source, "run(): Int {");
    assert!(
        method.contains("@Throws(ParseError)\n(method) Service.run(): Int"),
        "method hover: {method}"
    );

    let getter = hover_at(&mut server, uri, source, "current(): Int");
    assert!(
        getter.contains("@Throws(IoError)\n(property) Service.current: Int"),
        "getter hover: {getter}"
    );

    let setter = hover_at(&mut server, uri, source, "current(value: Int)");
    assert!(
        setter.contains("@Throws(IoError)") && setter.contains("Service.current"),
        "setter hover: {setter}"
    );

    let implicit = hover_at(&mut server, uri, source, "Implicit()");
    assert!(
        implicit.contains("@Throws(ParseError)")
            && implicit.contains("(constructor) Implicit.constructor()"),
        "implicit constructor hover: {implicit}"
    );
}

fn hover_at(server: &mut tsp_lsp::LspServer, uri: &str, source: &str, needle: &str) -> String {
    let index = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}`"));
    let response = hover(server, uri, common::position_at(source, index));
    response["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}
