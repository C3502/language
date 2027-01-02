//! Synthetic fixture tests for user macros, annotations, and generic enums.
//!
//! These cover language-server behaviour that `tools/fixtures/showcase.tsp` does not
//! exercise directly: `macro withSeed`, `annotation Marker`, `enum Maybe<T>`,
//! and `Maybe.Some` member access.

mod common;

use common::{
    assert_token, completion_labels, definition, hover, line_of, open, position_at, position_in,
    semantic_tokens, server_with_stdlib,
};

#[test]
fn macro_annotation_and_generic_enum_fixture_round_trip() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/macros.tsp";
    let source = "\
import { Node } from \"std/ast\"

/** Seeds a function. */
macro withSeed(fn: Node): Node {
  return fn
}

@withSeed
function seeded(): Int {
  return 1
}

annotation Marker {}

@Marker
class Marked {
  x: Int = 0;
}

enum Maybe<T> {
  Some(value: T),
  None(value: void)
}

const value: Maybe<Int> = Maybe.Some(1);
";
    let diagnostics = open(&mut server, uri, source);
    let blocking: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["severity"] != 4)
        .collect();
    assert!(
        blocking.is_empty(),
        "expected no blocking diagnostics for fixture, got {blocking:?}"
    );

    let tokens = semantic_tokens(&mut server, uri, source);
    let macro_line = line_of(source, "macro withSeed");
    assert_token(
        &tokens,
        macro_line,
        "withSeed",
        "macro",
        Some("declaration"),
    );
    let call_line = line_of(source, "@withSeed");
    assert_token(&tokens, call_line, "@", "macro", None);
    assert_token(&tokens, call_line, "withSeed", "macro", None);
    let annotation_line = line_of(source, "annotation Marker");
    assert_token(
        &tokens,
        annotation_line,
        "Marker",
        "decorator",
        Some("declaration"),
    );
    let marker_line = line_of(source, "@Marker");
    assert_token(&tokens, marker_line, "@", "decorator", None);
    assert_token(&tokens, marker_line, "Marker", "decorator", None);
    let enum_line = line_of(source, "enum Maybe<T>");
    assert_token(&tokens, enum_line, "Maybe", "enum", Some("declaration"));
    assert_token(&tokens, enum_line, "T", "typeParameter", None);
    let some_line = line_of(source, "Some(value: T)");
    assert_token(
        &tokens,
        some_line,
        "Some",
        "enumMember",
        Some("declaration"),
    );
    assert_token(&tokens, some_line, "T", "typeParameter", None);
    let usage_line = line_of(source, "Maybe.Some(1)");
    assert_token(&tokens, usage_line, "Some", "enumMember", None);

    let with_seed = position_in(source, "@withSeed", "withSeed");
    let hover = hover(&mut server, uri, with_seed.clone());
    let hover_text = hover["contents"]["value"]
        .as_str()
        .expect("withSeed hover markdown")
        .to_string();
    assert!(
        hover_text.contains("macro withSeed(fn: Node): Node"),
        "unexpected withSeed hover: {hover_text}"
    );
    assert!(
        hover_text.contains("Seeds a function."),
        "missing withSeed JSDoc: {hover_text}"
    );
    let definition = definition(&mut server, uri, with_seed);
    assert_eq!(definition["uri"], uri);
    assert_eq!(
        definition["range"]["start"],
        position_in(source, "macro withSeed", "withSeed")
    );

    let at_offset = source.find("@withSeed").expect("@withSeed") + 1;
    let at_labels = completion_labels(&mut server, uri, position_at(source, at_offset));
    for expected in ["withSeed", "Marker"] {
        assert!(
            at_labels.iter().any(|label| label == expected),
            "missing `{expected}` in fixture @ completion: {at_labels:?}"
        );
    }
    assert!(
        !at_labels.iter().any(|label| label == "Platform"),
        "unimported built-in Platform must not appear in @ completion: {at_labels:?}"
    );
}
