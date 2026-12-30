//! Regression coverage for keyword spellings used as member names.

mod common;

use common::{open, semantic_tokens, server_with_stdlib, tokens_on_line};

#[test]
fn keyword_named_members_are_semantic_tokens_but_real_keywords_are_not() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/keyword-members.tsp";
    let source = "\
class String {
  match(pattern: RegExp): void {}
  constructor() {}
  static get foo(): Int { return 1 }
}
let s: String
s.match(re)
match (x) { _ => 1 }
";

    let _diagnostics = open(&mut server, uri, source);
    let tokens = semantic_tokens(&mut server, uri, source);

    let declaration = tokens_on_line(&tokens, 1, "match");
    assert!(
        declaration
            .iter()
            .any(|token| token.token_type == "method" && token.modifiers.contains(&"declaration")),
        "member declaration `match` should be a declared method: {declaration:?}"
    );

    let access = tokens_on_line(&tokens, 6, "match");
    assert!(
        access.iter().any(|token| token.token_type == "method"),
        "member access `match` should be a method: {access:?}"
    );

    for keyword in ["constructor", "static", "get"] {
        assert!(
            tokens_on_line(&tokens, 2, keyword).is_empty()
                && tokens_on_line(&tokens, 3, keyword).is_empty(),
            "`{keyword}` should remain a lexical keyword: {tokens:?}"
        );
    }

    let control_match = tokens_on_line(&tokens, 7, "match");
    assert!(
        control_match.is_empty(),
        "control-flow `match` must not receive a member semantic token: {control_match:?}"
    );
}
