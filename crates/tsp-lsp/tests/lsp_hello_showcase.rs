//! End-to-end showcase tests driven by the real `examples/hello.tsp` file.
//!
//! The suite exercises diagnostics, semantic tokens, hover, definition,
//! references, completion, and signature help against the repository's
//! standard library.

mod common;

use std::path::PathBuf;

use serde_json::json;
use tsp_lsp::LspServer;

use common::{
    assert_token, completion_labels, definition, hover, line_of, open, position_at, position_in,
    repo_root, repo_stdlib, request, semantic_tokens, tokens_on_line,
};

fn hello_path() -> PathBuf {
    std::fs::canonicalize(repo_root().join("examples/hello.tsp")).expect("canonical hello.tsp")
}

fn hello_uri() -> String {
    format!("file://{}", hello_path().display())
}

fn hello_source() -> String {
    std::fs::read_to_string(hello_path()).expect("read hello.tsp")
}

fn server_with_hello() -> (LspServer, String, String) {
    let text = hello_source();
    let uri = hello_uri();
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    let capabilities = common::initialize(&mut server);
    assert_eq!(
        capabilities["capabilities"]["completionProvider"]["triggerCharacters"],
        json!([".", "@"])
    );
    (server, uri, text)
}

#[test]
fn hello_has_no_diagnostics_and_precise_semantic_tokens() {
    let (mut server, uri, text) = server_with_hello();
    let diagnostics = open(&mut server, &uri, &text);
    assert!(
        diagnostics.is_empty(),
        "expected zero diagnostics for hello.tsp, got {diagnostics:?}"
    );

    let tokens = semantic_tokens(&mut server, &uri, &text);

    // Keywords, literals, and operators must stay with TextMate: coarse
    // semantic tokens for them would flatten its fine-grained scopes.
    for keyword in ["async", "function", "void", "const"] {
        assert!(
            tokens.iter().all(|token| token.text != keyword),
            "keyword `{keyword}` must not be emitted as a semantic token"
        );
    }
    for operator in ["=", "+", "-", "*", "/", "%", "===", ">", "=>"] {
        assert!(
            tokens.iter().all(|token| token.text != operator),
            "operator `{operator}` must not be emitted as a semantic token"
        );
    }
    for token in &tokens {
        assert!(
            !matches!(
                token.token_type,
                "keyword" | "number" | "string" | "operator"
            ),
            "lexical token `{}` must not be emitted as `{}`",
            token.text,
            token.token_type
        );
        assert!(
            !token.text.starts_with('"')
                && !token.text.starts_with('`')
                && !token
                    .text
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_digit()),
            "literal `{}` must not be emitted as a semantic token",
            token.text
        );
    }

    let demo_async_line = line_of(&text, "async function demoAsync(): Promise<void>");
    assert_token(
        &tokens,
        demo_async_line,
        "demoAsync",
        "function",
        Some("declaration"),
    );
    assert_token(
        &tokens,
        demo_async_line,
        "Promise",
        "class",
        Some("defaultLibrary"),
    );

    let describe_lines = [
        line_of(&text, "function describe(value: Int)"),
        line_of(&text, "function describe(value: Float)"),
        line_of(&text, "function describe(value: String)"),
    ];
    for line in describe_lines {
        assert_token(&tokens, line, "describe", "function", Some("declaration"));
    }

    let extends_line = line_of(&text, "class TaggedVec2 extends Vec2");
    assert_token(&tokens, extends_line, "Vec2", "class", None);

    let console_line = line_of(
        &text,
        "Console.info(\"=== 2. Static function overloads ===\")",
    );
    assert_token(
        &tokens,
        console_line,
        "Console",
        "namespace",
        Some("defaultLibrary"),
    );
    assert_token(
        &tokens,
        console_line,
        "info",
        "function",
        Some("defaultLibrary"),
    );

    let method_line = line_of(&text, "sum.label()");
    assert_token(&tokens, method_line, "label", "method", None);
    assert_token(&tokens, method_line, "describe", "method", None);
    let to_string_line = line_of(&text, "value.toString()");
    assert_token(&tokens, to_string_line, "toString", "method", None);

    let this_line = line_of(&text, "this.x + other.x");
    assert_token(&tokens, this_line, "x", "property", None);
    let tagged_line = line_of(&text, "tagged.x + tagged.y");
    assert_token(&tokens, tagged_line, "x", "property", None);
    assert_token(&tokens, tagged_line, "y", "property", None);

    let platform_line = line_of(&text, "@Platform(PlatformTarget.MacOS)");
    assert_token(&tokens, platform_line, "@", "macro", None);
    assert_token(&tokens, platform_line, "Platform", "macro", None);
    assert_token(
        &tokens,
        platform_line,
        "MacOS",
        "enumMember",
        Some("defaultLibrary"),
    );
    let linux_line = line_of(&text, "@Platform(PlatformTarget.Linux)");
    assert_token(
        &tokens,
        linux_line,
        "Linux",
        "enumMember",
        Some("defaultLibrary"),
    );
    let windows_line = line_of(&text, "@Platform(PlatformTarget.Windows)");
    assert_token(
        &tokens,
        windows_line,
        "Windows",
        "enumMember",
        Some("defaultLibrary"),
    );

    let generated_line = line_of(&text, "macroSeedValue().toString()");
    assert_token(&tokens, generated_line, "macroSeedValue", "function", None);

    let macro_decl_line = line_of(&text, "macro definePlatformValue");
    assert_token(
        &tokens,
        macro_decl_line,
        "definePlatformValue",
        "macro",
        Some("declaration"),
    );
    let macro_call_line = line_of(&text, "@definePlatformValue(41)");
    assert_token(&tokens, macro_call_line, "@", "macro", None);
    assert_token(
        &tokens,
        macro_call_line,
        "definePlatformValue",
        "macro",
        None,
    );
}

#[test]
fn hello_hover_definition_and_references_cover_macros_and_inheritance() {
    let (mut server, uri, text) = server_with_hello();
    open(&mut server, &uri, &text);

    let platform = position_in(&text, "@Platform(PlatformTarget.MacOS)", "Platform");
    let platform_hover = hover(&mut server, &uri, platform.clone());
    let platform_text = platform_hover["contents"]["value"]
        .as_str()
        .expect("Platform hover markdown");
    assert!(
        platform_text.contains("macro Platform<T extends Node>"),
        "unexpected Platform hover: {platform_text}"
    );
    assert!(
        platform_text.contains("Restricts a declaration"),
        "missing Platform JSDoc: {platform_text}"
    );
    let platform_definition = definition(&mut server, &uri, platform);
    assert!(
        platform_definition["uri"]
            .as_str()
            .expect("Platform definition uri")
            .ends_with("stdlib/std/index.d.tsp"),
        "expected stdlib definition, got {platform_definition}"
    );

    let macro_decl = position_in(&text, "macro definePlatformValue", "definePlatformValue");
    let macro_call = position_in(&text, "@definePlatformValue(41)", "definePlatformValue");
    let macro_hover = hover(&mut server, &uri, macro_call.clone());
    let macro_text = macro_hover["contents"]["value"]
        .as_str()
        .expect("macro hover markdown");
    assert!(
        macro_text.contains("macro definePlatformValue(fn: Node, seed: Int): Node"),
        "unexpected macro hover: {macro_text}"
    );
    let macro_definition = definition(&mut server, &uri, macro_call);
    assert_eq!(macro_definition["uri"], uri);
    assert_eq!(macro_definition["range"]["start"], macro_decl);

    let extends = position_in(&text, "extends Vec2", "Vec2");
    let extends_hover = hover(&mut server, &uri, extends.clone());
    assert!(
        extends_hover["contents"]["value"]
            .as_str()
            .expect("Vec2 hover markdown")
            .contains("class Vec2"),
        "unexpected Vec2 hover: {extends_hover}"
    );
    let extends_definition = definition(&mut server, &uri, extends);
    assert_eq!(extends_definition["uri"], uri);
    assert_eq!(
        extends_definition["range"]["start"],
        position_in(&text, "class Vec2", "Vec2")
    );

    let generated_offset = text.rfind("macroSeedValue()").expect("macroSeedValue call");
    let generated = position_at(&text, generated_offset);
    let generated_hover = hover(&mut server, &uri, generated);
    let generated_text = generated_hover["contents"]["value"]
        .as_str()
        .expect("macroSeedValue hover markdown");
    assert!(
        generated_text.contains("function macroSeedValue(): Int"),
        "unexpected macroSeedValue hover: {generated_text}"
    );
    assert!(
        generated_text.contains("Generated by compile-time macro"),
        "missing generated marker: {generated_text}"
    );

    let references = request(
        &mut server,
        6,
        "textDocument/references",
        json!({
            "textDocument": { "uri": uri },
            "position": macro_decl,
            "context": { "includeDeclaration": true },
        }),
    );
    let locations = references.as_array().expect("references array");
    assert!(
        locations.len() >= 2,
        "expected declaration and @-call references, got {locations:?}"
    );
    assert!(
        locations.iter().any(|location| {
            location["range"]["start"]["line"] == line_of(&text, "@definePlatformValue(41)")
        }),
        "missing @definePlatformValue call reference in {locations:?}"
    );
}

#[test]
fn hello_completion_and_signature_help_cover_macros_and_generated_symbols() {
    let (mut server, uri, text) = server_with_hello();
    open(&mut server, &uri, &text);

    let at_offset = text
        .find("@Platform(PlatformTarget.MacOS)")
        .expect("@Platform")
        + 1;
    let at_labels = completion_labels(&mut server, &uri, position_at(&text, at_offset));
    for expected in [
        "Platform",
        "Architecture",
        "Evaluation",
        "definePlatformValue",
    ] {
        assert!(
            at_labels.iter().any(|label| label == expected),
            "missing `{expected}` in @ completion: {at_labels:?}"
        );
    }

    let prefix_offset = text
        .find("@Platform(PlatformTarget.MacOS)")
        .expect("@Platform")
        + "@Pla".len();
    let prefix_labels = completion_labels(&mut server, &uri, position_at(&text, prefix_offset));
    assert!(
        prefix_labels.iter().any(|label| label == "Platform"),
        "missing Platform in @Pla completion: {prefix_labels:?}"
    );

    let console_offset =
        text.find("Console.info(\"=== 10").expect("Console.info") + "Console.in".len();
    let console_labels = completion_labels(&mut server, &uri, position_at(&text, console_offset));
    assert!(
        console_labels.iter().any(|label| label == "info"),
        "missing info in Console.in completion: {console_labels:?}"
    );

    let generated_offset = text.rfind("macroSeedValue()").expect("macroSeedValue call");
    let generated_position = position_at(&text, generated_offset + "macroSeedValue".len());
    let lexical = completion_labels(&mut server, &uri, generated_position);
    assert!(
        lexical.iter().any(|label| label == "macroSeedValue"),
        "missing macroSeedValue in lexical completion"
    );
    for keyword in ["annotation", "global", "infer", "macro", "never", "quote"] {
        assert!(
            lexical.iter().any(|label| label == keyword),
            "missing keyword `{keyword}` in lexical completion"
        );
    }

    let generated_call = position_at(&text, generated_offset + "macroSeedValue(".len());
    let signature = request(
        &mut server,
        7,
        "textDocument/signatureHelp",
        json!({ "textDocument": { "uri": uri }, "position": generated_call }),
    );
    assert_eq!(
        signature["signatures"][0]["label"],
        "function macroSeedValue(): Int"
    );

    let platform_call = position_at(
        &text,
        text.find("@Platform(").expect("@Platform(") + "@Platform(".len(),
    );
    let platform_signature = request(
        &mut server,
        8,
        "textDocument/signatureHelp",
        json!({ "textDocument": { "uri": uri }, "position": platform_call }),
    );
    assert!(
        platform_signature["signatures"][0]["label"]
            .as_str()
            .expect("Platform signature")
            .contains("macro Platform<T extends Node>"),
        "unexpected Platform signature help: {platform_signature}"
    );
}

#[test]
fn opening_disk_stdlib_marks_same_file_declarations_as_default_library() {
    let stdlib = repo_stdlib();
    let path = std::fs::canonicalize(stdlib.join("std/index.d.tsp")).expect("canonical index");
    let text = std::fs::read_to_string(&path).expect("read index.d.tsp");
    let uri = format!("file://{}", path.display());
    let mut server = LspServer::with_stdlib_dir(Some(stdlib));
    open(&mut server, &uri, &text);
    let tokens = semantic_tokens(&mut server, &uri, &text);

    let boolean_line = line_of(
        &text,
        "export class Boolean implements LogicalNot, Equatable, Hashable",
    );
    let boolean = tokens_on_line(&tokens, boolean_line, "Boolean");
    assert!(
        boolean.iter().any(|token| {
            token.token_type == "class" && token.modifiers == vec!["declaration", "defaultLibrary"]
        }),
        "expected Boolean declaration to be a default-library class, got {boolean:?}"
    );

    let boolean_offset = text
        .find("export class Boolean implements LogicalNot, Equatable, Hashable")
        .expect("Boolean declaration");
    let to_string_offset = boolean_offset
        + text[boolean_offset..]
            .find("toString(): String")
            .expect("Boolean.toString declaration");
    let to_string_line = text[..to_string_offset].matches('\n').count() as u32;

    let to_string = tokens_on_line(&tokens, to_string_line, "toString");
    assert!(
        to_string.iter().any(|token| {
            token.token_type == "method" && token.modifiers == vec!["declaration", "defaultLibrary"]
        }),
        "expected Boolean.toString declaration to be a default-library method, got {to_string:?}"
    );
    let return_type = tokens_on_line(&tokens, to_string_line, "String");
    assert!(
        return_type
            .iter()
            .any(|token| token.token_type == "class" && token.modifiers == vec!["defaultLibrary"]),
        "expected Boolean.toString result type String to be a default-library class, got {return_type:?}"
    );
}

#[test]
fn stdlib_interface_this_definition_and_hover() {
    let stdlib = repo_stdlib();
    let path =
        std::fs::canonicalize(stdlib.join("std/operator.d.tsp")).expect("canonical operator.d.tsp");
    let text = std::fs::read_to_string(&path).expect("read operator.d.tsp");
    let uri = format!("file://{}", path.display());
    let mut server = LspServer::with_stdlib_dir(Some(stdlib));
    common::initialize(&mut server);
    open(&mut server, &uri, &text);

    let context = "export interface Comparable<Operand = this>";
    let this_position = position_in(&text, context, "this");

    let this_definition = definition(&mut server, &uri, this_position.clone());
    assert_eq!(this_definition["uri"], uri);
    assert_eq!(
        this_definition["range"]["start"],
        position_in(&text, context, "Comparable"),
        "unexpected Comparable definition: {this_definition}"
    );

    let this_hover = hover(&mut server, &uri, this_position);
    let hover_text = this_hover["contents"]["value"]
        .as_str()
        .expect("this hover markdown");
    assert!(
        hover_text.contains("this: Comparable"),
        "missing owner binding in hover: {hover_text}"
    );
    assert!(
        hover_text.contains("interface Comparable<Operand = this>"),
        "missing host signature in hover: {hover_text}"
    );
    assert!(
        hover_text.contains("Relational comparison protocol"),
        "missing host JSDoc in hover: {hover_text}"
    );
}

#[test]
fn hello_this_and_super_definition_and_hover() {
    let (mut server, uri, text) = server_with_hello();
    open(&mut server, &uri, &text);

    // Interface default method: `this` resolves to `Labeled`.
    let labeled_this = position_in(&text, "return \"labeled(\" + this.label() + \")\"", "this");
    let labeled_definition = definition(&mut server, &uri, labeled_this.clone());
    assert_eq!(labeled_definition["uri"], uri);
    assert_eq!(
        labeled_definition["range"]["start"],
        position_in(&text, "interface Labeled", "Labeled"),
        "unexpected interface this definition: {labeled_definition}"
    );
    let labeled_hover = hover(&mut server, &uri, labeled_this);
    let labeled_text = labeled_hover["contents"]["value"]
        .as_str()
        .expect("Labeled this hover");
    assert!(
        labeled_text.contains("this: Labeled") && labeled_text.contains("interface Labeled"),
        "unexpected Labeled this hover: {labeled_text}"
    );

    // Class method: `this.x` resolves to the innermost class `Vec2`.
    let vec2_this = position_in(
        &text,
        "return Vec2(this.x + other.x, this.y + other.y)",
        "this",
    );
    let vec2_definition = definition(&mut server, &uri, vec2_this.clone());
    assert_eq!(vec2_definition["uri"], uri);
    assert_eq!(
        vec2_definition["range"]["start"],
        position_in(&text, "class Vec2 implements", "Vec2"),
        "unexpected Vec2 this definition: {vec2_definition}"
    );
    let vec2_hover = hover(&mut server, &uri, vec2_this);
    let vec2_text = vec2_hover["contents"]["value"]
        .as_str()
        .expect("Vec2 this hover");
    assert!(
        vec2_text.contains("this: Vec2")
            && vec2_text.contains("class Vec2 implements Addition<Vec2, Vec2>, Labeled"),
        "unexpected Vec2 this hover: {vec2_text}"
    );

    // Subclass method: `this` resolves to `TaggedVec2`, not the parent `Vec2`.
    let tagged_this = position_in(&text, "return this.tag + \":\"", "this");
    let tagged_definition = definition(&mut server, &uri, tagged_this.clone());
    assert_eq!(tagged_definition["uri"], uri);
    assert_eq!(
        tagged_definition["range"]["start"],
        position_in(&text, "class TaggedVec2 extends Vec2", "TaggedVec2"),
        "unexpected TaggedVec2 this definition: {tagged_definition}"
    );
    let tagged_hover = hover(&mut server, &uri, tagged_this);
    let tagged_text = tagged_hover["contents"]["value"]
        .as_str()
        .expect("TaggedVec2 this hover");
    assert!(
        tagged_text.contains("this: TaggedVec2")
            && tagged_text.contains("class TaggedVec2 extends Vec2"),
        "unexpected TaggedVec2 this hover: {tagged_text}"
    );

    // Constructor `super(x, y)` resolves to the parent class declaration.
    let super_position = position_in(&text, "super(x, y)", "super");
    let super_definition = definition(&mut server, &uri, super_position.clone());
    assert_eq!(super_definition["uri"], uri);
    assert_eq!(
        super_definition["range"]["start"],
        position_in(&text, "class Vec2 implements", "Vec2"),
        "unexpected super definition: {super_definition}"
    );
    let super_hover = hover(&mut server, &uri, super_position);
    let super_text = super_hover["contents"]["value"]
        .as_str()
        .expect("super hover");
    assert!(
        super_text.contains("class Vec2 implements Addition<Vec2, Vec2>, Labeled"),
        "unexpected super hover: {super_text}"
    );
}

#[test]
fn comments_and_strings_do_not_trigger_this_or_super_navigation() {
    let text = "\
// this in a line comment and super too
/* block comment mentions this and super */
class Base {
  clone(): this {
    return this
  }

  label(): String {
    return \"base\"
  }
}

class Child extends Base {
  text: String = \"this string mentions super\"

  label(): String {
    // this comment also mentions super
    return super.label() + this.text
  }
}
";
    let uri = "tsp://workspace/this_super_comments.tsp";
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    common::initialize(&mut server);
    open(&mut server, uri, text);

    for (context, needle) in [
        ("// this in a line comment and super too", "this"),
        ("// this in a line comment and super too", "super"),
        ("/* block comment mentions this and super */", "this"),
        ("/* block comment mentions this and super */", "super"),
        ("\"this string mentions super\"", "this"),
        ("\"this string mentions super\"", "super"),
        ("// this comment also mentions super", "this"),
        ("// this comment also mentions super", "super"),
    ] {
        let position = position_in(text, context, needle);
        assert!(
            definition(&mut server, uri, position.clone()).is_null(),
            "`{needle}` in `{context}` must not resolve"
        );
        assert!(
            hover(&mut server, uri, position).is_null(),
            "`{needle}` in `{context}` must not hover"
        );
    }

    // Real `super` as a member receiver resolves to the parent class.
    let super_position = position_in(text, "return super.label() + this.text", "super");
    let super_definition = definition(&mut server, uri, super_position.clone());
    assert_eq!(super_definition["uri"], uri);
    assert_eq!(
        super_definition["range"]["start"],
        position_in(text, "class Base", "Base"),
        "unexpected super definition: {super_definition}"
    );
    let super_hover = hover(&mut server, uri, super_position);
    assert!(
        super_hover["contents"]["value"]
            .as_str()
            .is_some_and(|value| value.contains("class Base")),
        "unexpected super hover: {super_hover}"
    );

    // Real `this` still resolves to the innermost enclosing class.
    let this_position = position_in(text, "return super.label() + this.text", "this");
    let this_definition = definition(&mut server, uri, this_position.clone());
    assert_eq!(this_definition["uri"], uri);
    assert_eq!(
        this_definition["range"]["start"],
        position_in(text, "class Child extends Base", "Child"),
        "unexpected this definition: {this_definition}"
    );
    let this_hover = hover(&mut server, uri, this_position);
    assert!(
        this_hover["contents"]["value"]
            .as_str()
            .is_some_and(|value| value.contains("class Child extends Base")),
        "unexpected this hover: {this_hover}"
    );

    // Type-position `this` in a method return type resolves to its host class.
    let type_this = position_in(text, "clone(): this", "this");
    let type_definition = definition(&mut server, uri, type_this.clone());
    assert_eq!(type_definition["uri"], uri);
    assert_eq!(
        type_definition["range"]["start"],
        position_in(text, "class Base", "Base"),
        "unexpected type-position this definition: {type_definition}"
    );
    let type_hover = hover(&mut server, uri, type_this);
    let type_hover_text = type_hover["contents"]["value"]
        .as_str()
        .expect("type-position this hover");
    assert!(
        type_hover_text.contains("this: Base") && type_hover_text.contains("class Base"),
        "unexpected type-position this hover: {type_hover_text}"
    );
}
