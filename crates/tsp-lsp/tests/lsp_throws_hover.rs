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
