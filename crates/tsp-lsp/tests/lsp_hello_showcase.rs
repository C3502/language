//! End-to-end tests using an in-memory strict AST version of `showcase.tsp`.
//!
//! The suite exercises diagnostics, semantic tokens, hover, definition,
//! references, completion, and signature help against the repository's
//! standard library.

mod common;
#[path = "../../../tools/test_support/showcase.rs"]
mod showcase;

use serde_json::{json, Value};
use tsp_lsp::LspServer;

use common::{
    assert_token, completion_labels, definition, hover, line_of, open, position_at, position_in,
    repo_stdlib, request, semantic_tokens, tokens_on_line,
};

fn server_with_hello() -> (LspServer, String, String) {
    let (path, text) = showcase::strict_hello();
    let uri = format!("file://{}", path.display());
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    let capabilities = common::initialize_with_options(&mut server, json!({ "platform": "macos" }));
    assert_eq!(
        capabilities["capabilities"]["completionProvider"]["triggerCharacters"],
        json!([".", "@", "/", "\""])
    );
    (server, uri, text)
}

fn generated_macro_symbol(text: &str) -> String {
    // `definePlatformValue` appends the 1-based line of `macroSeed`'s first body statement.
    let line = line_of(text, "function macroSeed") + 2;
    format!("macroSeed{line}")
}

#[test]
fn hello_has_no_diagnostics_and_precise_semantic_tokens() {
    let (mut server, uri, text) = server_with_hello();
    let diagnostics = open(&mut server, &uri, &text);
    let blocking: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic["severity"]
                .as_u64()
                .is_some_and(|severity| severity <= 2)
        })
        .collect();
    assert!(
        blocking.is_empty(),
        "expected zero errors/warnings for showcase.tsp, got {blocking:?}"
    );

    // Only the non-host `@Platform` blocks are inactive and each is marked
    // with a `Hint` + `Unnecessary` diagnostic so editors dim them.
    let inactive: Vec<&Value> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "inactive-code")
        .collect();
    assert_eq!(
        inactive.len(),
        2,
        "expected exactly two inactive-code hints, got {diagnostics:?}"
    );
    let linux_line = line_of(&text, "@Platform(PlatformTarget.Linux)");
    let windows_line = line_of(&text, "@Platform(PlatformTarget.Windows)");
    let macos_line = line_of(&text, "@Platform(PlatformTarget.MacOS)");
    let linux_end = line_of(&text, "return \"Linux\"") + 1;
    let windows_end = line_of(&text, "return \"Windows\"") + 1;
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for diagnostic in &inactive {
        assert_eq!(diagnostic["severity"], 4, "{diagnostic:?}");
        assert_eq!(diagnostic["code"], "inactive-code", "{diagnostic:?}");
        assert_eq!(diagnostic["source"], "tsp", "{diagnostic:?}");
        assert_eq!(
            diagnostic["message"],
            "code is inactive due to conditional compilation for the active target",
            "{diagnostic:?}"
        );
        assert_eq!(diagnostic["tags"], json!([1]), "{diagnostic:?}");
        let start = &diagnostic["range"]["start"];
        let end = &diagnostic["range"]["end"];
        assert_eq!(
            start["character"], 0,
            "annotation starts at column 0: {diagnostic:?}"
        );
        assert_eq!(
            end["character"], 1,
            "range ends after the closing brace: {diagnostic:?}"
        );
        ranges.push((
            start["line"].as_u64().expect("start line"),
            end["line"].as_u64().expect("end line"),
        ));
    }
    ranges.sort();
    assert_eq!(
        ranges,
        vec![
            (linux_line as u64, linux_end as u64),
            (windows_line as u64, windows_end as u64),
        ],
        "inactive hints must cover the Linux and Windows annotations and bodies"
    );
    assert!(
        diagnostics.iter().all(|diagnostic| {
            let start = diagnostic["range"]["start"]["line"].as_u64().unwrap();
            let end = diagnostic["range"]["end"]["line"].as_u64().unwrap();
            !(start <= macos_line as u64 && macos_line as u64 <= end)
        }),
        "active macOS block must not be flagged inactive: {diagnostics:?}"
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

    let generated_name = generated_macro_symbol(&text);
    let generated_call_text = format!("{generated_name}().toString()");
    let generated_line = line_of(&text, &generated_call_text);
    assert_token(&tokens, generated_line, &generated_name, "function", None);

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
        macro_text.contains("macro definePlatformValue(fn: FunctionDeclaration, seed: Int): Node"),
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

    let generated_name = generated_macro_symbol(&text);
    let generated_call = format!("{generated_name}()");
    let generated_offset = text.rfind(&generated_call).expect("generated macro call");
    let generated = position_at(&text, generated_offset);
    let generated_hover = hover(&mut server, &uri, generated);
    let generated_text = generated_hover["contents"]["value"]
        .as_str()
        .expect("generated macro hover markdown");
    let expected_sig = format!("function {generated_name}(): Int");
    assert!(
        generated_text.contains(&expected_sig),
        "unexpected {generated_name} hover: {generated_text}"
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
    for expected in ["Platform", "definePlatformValue"] {
        assert!(
            at_labels.iter().any(|label| label == expected),
            "missing `{expected}` in @ completion: {at_labels:?}"
        );
    }
    let architecture_imported = text.lines().any(|line| {
        line.starts_with("import ")
            && line.ends_with(" from \"std\"")
            && line
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|word| word == "Architecture")
    });
    assert_eq!(
        at_labels.iter().any(|label| label == "Architecture"),
        architecture_imported,
        "Architecture should be suggested only if imported: {at_labels:?}"
    );
    assert!(!at_labels.iter().any(|label| label == "Evaluation"));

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

    let generated_name = generated_macro_symbol(&text);
    let generated_call_expr = format!("{generated_name}()");
    let generated_offset = text
        .rfind(&generated_call_expr)
        .expect("generated macro call");
    let generated_position = position_at(&text, generated_offset + "macro".len());
    let lexical = completion_labels(&mut server, &uri, generated_position);
    assert!(
        lexical.iter().any(|label| label == &generated_name),
        "missing {generated_name} in prefix-filtered lexical completion"
    );
    assert!(
        !lexical.iter().any(|label| label == "macro"),
        "declaration keyword `macro` must not leak into expression completion"
    );
    for keyword in ["annotation", "global", "infer", "never", "quote"] {
        assert!(
            !lexical.iter().any(|label| label == keyword),
            "keyword `{keyword}` must be filtered out by the `macro` prefix"
        );
    }

    let generated_call = position_at(&text, generated_offset + generated_name.len() + 1);
    let signature = request(
        &mut server,
        7,
        "textDocument/signatureHelp",
        json!({ "textDocument": { "uri": uri }, "position": generated_call }),
    );
    assert_eq!(
        signature["signatures"][0]["label"],
        format!("function {generated_name}(): Int")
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

fn assert_std_index_definition(definition: &Value, label: &str) {
    assert!(
        definition.is_object(),
        "expected a single definition location for {label}, got {definition}"
    );
    assert!(
        definition["uri"]
            .as_str()
            .is_some_and(|uri| uri.ends_with("stdlib/std/index.d.tsp")),
        "expected {label} to resolve to stdlib/std/index.d.tsp, got {definition}"
    );
}

fn hover_markdown(server: &mut LspServer, uri: &str, position: Value, label: &str) -> String {
    let response = hover(server, uri, position);
    response["contents"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("missing hover markdown for {label}: {response}"))
        .to_string()
}

#[test]
fn inactive_platform_blocks_keep_definition_and_hover() {
    let (mut server, uri, text) = server_with_hello();
    open(&mut server, &uri, &text);

    // Inactive Linux and Windows blocks: annotation names, annotation
    // argument paths, enum members, and built-in types all resolve.
    let linux_annotation = "@Platform(PlatformTarget.Linux)";
    let windows_annotation = "@Platform(PlatformTarget.Windows)";
    for (context, label) in [
        (linux_annotation, "@Platform Linux"),
        (windows_annotation, "@Platform Windows"),
    ] {
        for (needle, expected_hover) in [
            ("Platform", "macro Platform"),
            ("PlatformTarget", "enum PlatformTarget"),
            (
                if context == linux_annotation {
                    "Linux"
                } else {
                    "Windows"
                },
                "PlatformTarget.",
            ),
        ] {
            let position = position_in(&text, context, needle);
            let resolved = definition(&mut server, &uri, position.clone());
            assert_std_index_definition(&resolved, &format!("{label} {needle}"));
            let markdown =
                hover_markdown(&mut server, &uri, position, &format!("{label} {needle}"));
            assert!(
                markdown.contains(expected_hover),
                "unexpected hover for {label} {needle}: {markdown}"
            );
        }

        let body = if context == linux_annotation {
            "function platformName(): String {\n  return \"Linux\""
        } else {
            "function platformName(): String {\n  return \"Windows\""
        };
        let string_position = position_in(&text, body, "String");
        let string_definition = definition(&mut server, &uri, string_position.clone());
        assert_std_index_definition(&string_definition, &format!("{label} String"));
        let string_hover = hover_markdown(
            &mut server,
            &uri,
            string_position,
            &format!("{label} String"),
        );
        assert!(
            string_hover.contains("String"),
            "unexpected hover for {label} String: {string_hover}"
        );

        let declaration = position_in(&text, body, "platformName");
        let declaration_definition = definition(&mut server, &uri, declaration.clone());
        assert_eq!(
            declaration_definition["uri"], uri,
            "inactive declaration must resolve within the file: {declaration_definition}"
        );
        assert_eq!(
            declaration_definition["range"]["start"], declaration,
            "unexpected inactive declaration range: {declaration_definition}"
        );
        let declaration_hover = hover_markdown(
            &mut server,
            &uri,
            declaration,
            &format!("{label} platformName"),
        );
        assert!(
            declaration_hover.contains("function platformName(): String"),
            "unexpected hover for {label} platformName: {declaration_hover}"
        );
    }

    // Active macOS block: annotation arguments and declarations resolve too.
    let macos_annotation = "@Platform(PlatformTarget.MacOS)";
    for (needle, expected_hover) in [
        ("Platform", "macro Platform"),
        ("PlatformTarget", "enum PlatformTarget"),
        ("MacOS", "PlatformTarget.MacOS"),
    ] {
        let position = position_in(&text, macos_annotation, needle);
        let resolved = definition(&mut server, &uri, position.clone());
        assert_std_index_definition(&resolved, &format!("active macOS {needle}"));
        let markdown = hover_markdown(
            &mut server,
            &uri,
            position,
            &format!("active macOS {needle}"),
        );
        assert!(
            markdown.contains(expected_hover),
            "unexpected active macOS hover for {needle}: {markdown}"
        );
    }

    let macos_declaration = position_in(
        &text,
        "function platformName(): String {\n  return \"macOS\"",
        "platformName",
    );
    let active_call = position_in(&text, "platformName())", "platformName");
    let active_call_definition = definition(&mut server, &uri, active_call.clone());
    assert_eq!(
        active_call_definition["uri"], uri,
        "active call must resolve within the file: {active_call_definition}"
    );
    assert_eq!(
        active_call_definition["range"]["start"], macos_declaration,
        "active call site must still jump to the active macOS declaration: {active_call_definition}"
    );
    let active_call_hover =
        hover_markdown(&mut server, &uri, active_call, "active platformName call");
    assert!(
        active_call_hover.contains("function platformName(): String"),
        "unexpected hover for active platformName call: {active_call_hover}"
    );
}

#[test]
fn inactive_blocks_keep_locals_calls_and_import_specifiers_navigable() {
    let source = "\
import { Platform, PlatformTarget } from \"std\"

@Platform(PlatformTarget.Linux)
import { Console } from \"std/process\"

@Platform(PlatformTarget.Linux)
function linuxOnly(value: String): String {
  const local: String = value
  return local
}

@Platform(PlatformTarget.Linux)
function useLinuxOnly(): String {
  return linuxOnly(\"linux\")
}

@Platform(PlatformTarget.MacOS)
export function platformName(): String {
  return \"macOS\"
}
";
    let uri = "tsp://workspace/inactive_platform_locals.tsp";
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    common::initialize_with_options(&mut server, json!({ "platform": "macos" }));
    let diagnostics = open(&mut server, uri, source);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic["code"] == "inactive-code"),
        "expected only inactive-code hints, got {diagnostics:?}"
    );

    // Local variable declaration and reference inside an inactive function.
    let local_declaration = position_in(source, "const local: String = value", "local");
    let local_declaration_definition = definition(&mut server, uri, local_declaration.clone());
    assert_eq!(local_declaration_definition["uri"], uri);
    assert_eq!(
        local_declaration_definition["range"]["start"], local_declaration,
        "unexpected inactive local declaration: {local_declaration_definition}"
    );
    assert!(
        hover_markdown(
            &mut server,
            uri,
            local_declaration.clone(),
            "inactive local declaration"
        )
        .contains("(local var) const local: String"),
        "unexpected hover for inactive local declaration"
    );

    let local_reference = position_in(source, "return local", "local");
    let local_reference_definition = definition(&mut server, uri, local_reference.clone());
    assert_eq!(local_reference_definition["uri"], uri);
    assert_eq!(
        local_reference_definition["range"]["start"], local_declaration,
        "inactive local reference must jump to its declaration: {local_reference_definition}"
    );
    assert!(
        hover_markdown(
            &mut server,
            uri,
            local_reference,
            "inactive local reference"
        )
        .contains("(local var) const local: String"),
        "unexpected hover for inactive local reference"
    );

    // Parameter declaration and reference inside an inactive function.
    let parameter_declaration = position_in(source, "(value: String)", "value");
    let parameter_reference = position_in(source, "= value", "value");
    let parameter_definition = definition(&mut server, uri, parameter_reference.clone());
    assert_eq!(parameter_definition["uri"], uri);
    assert_eq!(
        parameter_definition["range"]["start"], parameter_declaration,
        "inactive parameter reference must jump to its declaration: {parameter_definition}"
    );
    assert!(
        hover_markdown(
            &mut server,
            uri,
            parameter_reference,
            "inactive parameter reference"
        )
        .contains("(parameter) value: String"),
        "unexpected hover for inactive parameter reference"
    );

    // Call to an inactive function from another inactive function.
    let call_position = position_in(source, "return linuxOnly(\"linux\")", "linuxOnly");
    let inactive_function_declaration = position_in(
        source,
        "function linuxOnly(value: String): String",
        "linuxOnly",
    );
    let call_definition = definition(&mut server, uri, call_position.clone());
    assert_eq!(call_definition["uri"], uri);
    assert_eq!(
        call_definition["range"]["start"], inactive_function_declaration,
        "inactive call must jump to the inactive declaration: {call_definition}"
    );
    assert!(
        hover_markdown(&mut server, uri, call_position, "inactive function call")
            .contains("function linuxOnly(value: String): String"),
        "unexpected hover for inactive function call"
    );

    // Inactive conditional import: binding name and module specifier.
    let console_binding = position_in(source, "import { Console } from \"std/process\"", "Console");
    let console_definition = definition(&mut server, uri, console_binding.clone());
    assert!(
        console_definition["uri"]
            .as_str()
            .is_some_and(|target| target.ends_with("stdlib/std/process.d.tsp")),
        "inactive Console import binding must resolve to std/process.d.tsp: {console_definition}"
    );
    assert!(
        hover_markdown(
            &mut server,
            uri,
            console_binding,
            "inactive Console binding"
        )
        .contains("namespace Console"),
        "unexpected hover for inactive Console binding"
    );

    let specifier_position = position_in(
        source,
        "import { Console } from \"std/process\"",
        "\"std/process\"",
    );
    let specifier_definition = definition(&mut server, uri, specifier_position.clone());
    let links = specifier_definition.as_array().unwrap_or_else(|| {
        panic!("expected LocationLink[] for inactive specifier: {specifier_definition}")
    });
    assert_eq!(links.len(), 1);
    assert!(
        links[0]["targetUri"]
            .as_str()
            .is_some_and(|target| target.ends_with("stdlib/std/process.d.tsp")),
        "inactive conditional import specifier must resolve to std/process.d.tsp: {specifier_definition}"
    );
    assert_eq!(
        links[0]["originSelectionRange"]["start"], specifier_position,
        "originSelectionRange must cover the specifier literal: {specifier_definition}"
    );
    let specifier_hover = hover_markdown(
        &mut server,
        uri,
        specifier_position,
        "inactive import specifier",
    );
    assert!(
        specifier_hover.contains("module \"std/process\""),
        "unexpected hover for inactive import specifier: {specifier_hover}"
    );
}

#[test]
fn switching_target_moves_inactive_platform_hints() {
    let (mut server, uri, text) = server_with_hello();
    let initial = open(&mut server, &uri, &text);
    let initial_inactive: Vec<&Value> = initial
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "inactive-code")
        .collect();
    assert_eq!(
        initial_inactive.len(),
        2,
        "expected two inactive hints: {initial:?}"
    );

    let notifications = common::notify(
        &mut server,
        "workspace/didChangeConfiguration",
        json!({ "settings": { "tsp": { "platform": "windows" } } }),
    );
    let diagnostics = notifications
        .into_iter()
        .find(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .and_then(|message| message["params"]["diagnostics"].as_array().cloned())
        .expect("publishDiagnostics after target change");
    let inactive: Vec<&Value> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "inactive-code")
        .collect();
    assert_eq!(
        inactive.len(),
        2,
        "expected two inactive hints: {diagnostics:?}"
    );
    for diagnostic in &inactive {
        assert_eq!(diagnostic["code"], "inactive-code", "{diagnostic:?}");
        assert_eq!(diagnostic["severity"], 4, "{diagnostic:?}");
        assert_eq!(diagnostic["tags"], json!([1]), "{diagnostic:?}");
    }
    let mut starts: Vec<u64> = inactive
        .iter()
        .map(|diagnostic| {
            diagnostic["range"]["start"]["line"]
                .as_u64()
                .expect("diagnostic start line")
        })
        .collect();
    starts.sort_unstable();
    let mut expected = vec![
        line_of(&text, "@Platform(PlatformTarget.MacOS)") as u64,
        line_of(&text, "@Platform(PlatformTarget.Linux)") as u64,
    ];
    expected.sort_unstable();
    assert_eq!(
        starts, expected,
        "macOS and Linux blocks must be inactive after switching to Windows"
    );

    // Navigation into the now-inactive macOS block still works.
    let now_inactive = position_in(&text, "@Platform(PlatformTarget.MacOS)", "PlatformTarget");
    let resolved = definition(&mut server, &uri, now_inactive);
    assert_std_index_definition(&resolved, "inactive macOS PlatformTarget");
}

fn assert_default_library_interface(tokens: &[common::DecodedToken], line: u32, word: &str) {
    let found = tokens_on_line(tokens, line, word);
    assert_eq!(found.len(), 1, "expected one `{word}` token on line {line}");
    assert_eq!(found[0].token_type, "interface", "`{word}` on line {line}");
    assert_eq!(
        found[0].modifiers,
        vec!["defaultLibrary"],
        "`{word}` on line {line}"
    );
}

#[test]
fn type_only_imports_and_exports_classify_stdlib_types_as_default_library() {
    let source = "\
import { type Disposable } from \"std/types\"
import type { Disposable as ExplicitType } from \"std/types\"
import { type Disposable as Disp } from \"std/types\"
import { type Cloneable } from \"std/types\"
import { type ReadonlyArray } from \"std/collections\"
export { type Disposable } from \"std/types\"
export { type Disposable as ReExported } from \"std/types\"
";
    let uri = "tsp://workspace/type_only_imports.tsp";
    let mut server = common::server_with_stdlib();
    open(&mut server, uri, source);
    let tokens = semantic_tokens(&mut server, uri, source);

    let inline_line = line_of(source, "import { type Disposable }");
    let explicit_line = line_of(source, "import type { Disposable as ExplicitType }");
    assert_default_library_interface(&tokens, inline_line, "Disposable");
    assert_default_library_interface(&tokens, explicit_line, "Disposable");

    // Both spellings must emit the exact same semantic token, with no
    // `declaration` modifier leaking in from the `type` keyword.
    let inline = tokens_on_line(&tokens, inline_line, "Disposable");
    let explicit = tokens_on_line(&tokens, explicit_line, "Disposable");
    assert_eq!(inline[0].token_type, explicit[0].token_type);
    assert_eq!(inline[0].modifiers, explicit[0].modifiers);
    assert!(
        inline
            .iter()
            .chain(explicit.iter())
            .all(|token| !token.modifiers.contains(&"declaration")),
        "type-only imports must not carry `declaration`: {inline:?} {explicit:?}"
    );

    let alias_line = line_of(source, "import { type Disposable as Disp }");
    assert_default_library_interface(&tokens, alias_line, "Disposable");
    assert_default_library_interface(&tokens, alias_line, "Disp");

    let cloneable_line = line_of(source, "import { type Cloneable }");
    assert_default_library_interface(&tokens, cloneable_line, "Cloneable");

    let readonly_array_line = line_of(source, "import { type ReadonlyArray }");
    assert_default_library_interface(&tokens, readonly_array_line, "ReadonlyArray");

    let export_line = line_of(source, "export { type Disposable }");
    assert_default_library_interface(&tokens, export_line, "Disposable");

    let export_alias_line = line_of(source, "export { type Disposable as ReExported }");
    assert_default_library_interface(&tokens, export_alias_line, "Disposable");
    assert_default_library_interface(&tokens, export_alias_line, "ReExported");
}

#[test]
fn type_only_default_import_resolves_to_the_exported_symbol() {
    let module_uri = "tsp://workspace/default_module.tsp";
    let module_source = "export default class DefaultThing { a: Int = 0 }\n";
    let source = "\
import type Foo from \"./default_module\"
export interface Holder { value: Foo }
";
    let uri = "tsp://workspace/default_import.tsp";
    let mut server = common::server_with_stdlib();
    open(&mut server, module_uri, module_source);
    open(&mut server, uri, source);
    let tokens = semantic_tokens(&mut server, uri, source);

    let import_line = line_of(source, "import type Foo from");
    let foo = tokens_on_line(&tokens, import_line, "Foo");
    assert_eq!(foo.len(), 1, "expected `Foo` on line {import_line}");
    assert_eq!(foo[0].token_type, "class");
    assert!(foo[0].modifiers.is_empty());

    let holder_line = line_of(source, "export interface Holder");
    let reference = tokens_on_line(&tokens, holder_line, "Foo");
    assert_eq!(reference.len(), 1, "expected `Foo` on line {holder_line}");
    assert_eq!(reference[0].token_type, "class");
}

#[test]
fn inactive_declarations_keep_declaration_classification_but_annotated_type_imports_do_not() {
    let source = "\
import { Platform, PlatformTarget } from \"std\"
@Platform(PlatformTarget.Linux) type InactiveAlias = Int
@Platform(PlatformTarget.Linux) import { type Disposable } from \"std/types\"
@Platform(PlatformTarget.MacOS) type ActiveAlias = Int
";
    let uri = "tsp://workspace/inactive_type_imports.tsp";
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    common::initialize_with_options(&mut server, json!({ "platform": "macos" }));
    open(&mut server, uri, source);
    let tokens = semantic_tokens(&mut server, uri, source);

    let inactive_alias_line = line_of(source, "type InactiveAlias = Int");
    let inactive_alias = tokens_on_line(&tokens, inactive_alias_line, "InactiveAlias");
    assert!(
        inactive_alias.iter().any(|token| {
            token.token_type == "type" && token.modifiers.contains(&"declaration")
        }),
        "inactive type alias must stay a declaration: {inactive_alias:?}"
    );

    let inactive_import_line = line_of(source, "import { type Disposable }");
    let disposable = tokens_on_line(&tokens, inactive_import_line, "Disposable");
    assert!(
        disposable.iter().all(|token| {
            !(token.token_type == "type" && token.modifiers.contains(&"declaration"))
        }),
        "annotated type-only import must not be classified as type.declaration: {disposable:?}"
    );
    assert!(
        disposable.iter().any(|token| {
            token.token_type == "interface" && token.modifiers == vec!["defaultLibrary"]
        }),
        "annotated type-only import must resolve to the stdlib interface: {disposable:?}"
    );

    let active_alias_line = line_of(source, "type ActiveAlias = Int");
    let active_alias = tokens_on_line(&tokens, active_alias_line, "ActiveAlias");
    assert!(
        active_alias.iter().any(|token| {
            token.token_type == "type" && token.modifiers.contains(&"declaration")
        }),
        "active type alias must stay a declaration: {active_alias:?}"
    );
}

fn position_key(position: &Value) -> (u64, u64) {
    (
        position["line"].as_u64().expect("position line"),
        position["character"].as_u64().expect("position character"),
    )
}

fn assert_definition_position(
    server: &mut LspServer,
    uri: &str,
    position: Value,
    expected: &Value,
    label: &str,
) {
    let resolved = definition(server, uri, position);
    assert_eq!(
        resolved["uri"], uri,
        "expected {label} definition in the current file: {resolved}"
    );
    assert_eq!(
        resolved["range"]["start"], *expected,
        "unexpected {label} definition: {resolved}"
    );
}

fn references_at(server: &mut LspServer, uri: &str, position: Value) -> Vec<(u64, u64)> {
    let response = request(
        server,
        201,
        "textDocument/references",
        json!({
            "textDocument": { "uri": uri },
            "position": position,
            "context": { "includeDeclaration": true },
        }),
    );
    response
        .as_array()
        .unwrap_or_else(|| panic!("expected references array, got {response}"))
        .iter()
        .map(|location| {
            assert_eq!(
                location["uri"], uri,
                "references must stay in the current file: {location}"
            );
            position_key(&location["range"]["start"])
        })
        .collect()
}

fn rename_edits_at(
    server: &mut LspServer,
    uri: &str,
    position: Value,
    new_name: &str,
) -> Vec<(u64, u64, String)> {
    let response = request(
        server,
        202,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": uri },
            "position": position,
            "newName": new_name,
        }),
    );
    response["changes"][uri]
        .as_array()
        .unwrap_or_else(|| panic!("expected rename edits for {uri}, got {response}"))
        .iter()
        .map(|edit| {
            assert_eq!(
                edit["newText"], new_name,
                "unexpected rename replacement: {edit}"
            );
            let (line, character) = position_key(&edit["range"]["start"]);
            (line, character, new_name.to_string())
        })
        .collect()
}

fn expected_edits(positions: &[(u64, u64)], new_name: &str) -> Vec<(u64, u64, String)> {
    let mut edits: Vec<(u64, u64, String)> = positions
        .iter()
        .map(|(line, character)| (*line, *character, new_name.to_string()))
        .collect();
    edits.sort();
    edits
}

#[test]
fn describe_shape_match_pattern_bindings_definition_hover_references_and_rename() {
    let (mut server, uri, text) = server_with_hello();
    open(&mut server, &uri, &text);

    let arm1_pattern = position_in(&text, "Shape.Circle(radius) if", "radius");
    let arm1_guard = position_in(&text, "if (radius > 10.0)", "radius");
    let arm1_body = position_in(&text, "\"big-circle:\" + radius.toString()", "radius");
    let arm1_line = line_of(&text, "Shape.Circle(radius) if") as u64;

    let arm2_pattern = position_in(&text, "Shape.Circle(radius) =>", "radius");
    let arm2_body = position_in(&text, "\"circle:\" + radius.toString()", "radius");
    let arm2_line = line_of(&text, "\"circle:\" + radius.toString()") as u64;

    let width_pattern = position_in(&text, "Shape.Rectangle(width, height)", "width");
    let height_pattern = position_in(&text, "Shape.Rectangle(width, height)", "height");
    let width_body = position_in(&text, "rectangleArea(width, height)", "width");
    let height_body = position_in(&text, "rectangleArea(width, height)", "height");
    let arm3_line = line_of(&text, "Shape.Rectangle(width, height)") as u64;

    // Arm 1: the pattern, guard, and body all resolve to Arm 1's binding.
    for (label, position) in [
        ("arm 1 pattern radius", arm1_pattern.clone()),
        ("arm 1 guard radius", arm1_guard.clone()),
        ("arm 1 body radius", arm1_body.clone()),
    ] {
        assert_definition_position(&mut server, &uri, position.clone(), &arm1_pattern, label);
        let markdown = hover_markdown(&mut server, &uri, position, label);
        assert!(
            markdown.contains("const radius: Float"),
            "unexpected {label} hover: {markdown}"
        );
    }

    let mut arm1_positions = vec![
        position_key(&arm1_pattern),
        position_key(&arm1_guard),
        position_key(&arm1_body),
    ];
    arm1_positions.sort();
    for position in [arm1_pattern.clone(), arm1_guard.clone(), arm1_body.clone()] {
        let mut found = references_at(&mut server, &uri, position);
        found.sort();
        assert_eq!(
            found, arm1_positions,
            "Arm 1 radius references must stay within Arm 1"
        );
        assert!(
            found.iter().all(|(line, _)| *line == arm1_line),
            "Arm 1 radius references leaked to another line: {found:?}"
        );
    }

    let mut arm1_edits = rename_edits_at(&mut server, &uri, arm1_body.clone(), "r");
    arm1_edits.sort();
    assert_eq!(arm1_edits, expected_edits(&arm1_positions, "r"));
    assert!(
        arm1_edits.iter().all(|(line, _, _)| *line == arm1_line),
        "Arm 1 radius rename must stay on Arm 1: {arm1_edits:?}"
    );

    // Arm 2: its own `radius` binding is distinct from Arm 1's.
    assert_definition_position(
        &mut server,
        &uri,
        arm2_body.clone(),
        &arm2_pattern,
        "arm 2 body radius",
    );
    let arm2_hover = hover_markdown(&mut server, &uri, arm2_body.clone(), "arm 2 body radius");
    assert!(
        arm2_hover.contains("const radius: Float"),
        "unexpected arm 2 radius hover: {arm2_hover}"
    );
    let mut arm2_positions = vec![position_key(&arm2_pattern), position_key(&arm2_body)];
    arm2_positions.sort();
    for position in [arm2_pattern.clone(), arm2_body.clone()] {
        let mut found = references_at(&mut server, &uri, position);
        found.sort();
        assert_eq!(
            found, arm2_positions,
            "Arm 2 radius references must stay within Arm 2"
        );
    }
    assert!(
        arm2_positions.iter().all(|(line, _)| *line == arm2_line)
            && !arm2_positions.contains(&position_key(&arm1_pattern)),
        "Arm 2 radius must not include Arm 1: {arm2_positions:?}"
    );
    let mut arm2_edits = rename_edits_at(&mut server, &uri, arm2_pattern.clone(), "r2");
    arm2_edits.sort();
    assert_eq!(arm2_edits, expected_edits(&arm2_positions, "r2"));
    assert!(
        arm2_edits.iter().all(|(line, _, _)| *line == arm2_line),
        "Arm 2 radius rename must stay on Arm 2: {arm2_edits:?}"
    );

    // Arm 3: `width` and `height` bindings.
    for (label, body, pattern, expected_hover) in [
        (
            "arm 3 width",
            width_body.clone(),
            width_pattern.clone(),
            "const width: Float",
        ),
        (
            "arm 3 height",
            height_body.clone(),
            height_pattern.clone(),
            "const height: Float",
        ),
    ] {
        assert_definition_position(&mut server, &uri, body.clone(), &pattern, label);
        let markdown = hover_markdown(&mut server, &uri, body.clone(), label);
        assert!(
            markdown.contains(expected_hover),
            "unexpected {label} hover: {markdown}"
        );
        let mut positions = vec![position_key(&pattern), position_key(&body)];
        positions.sort();
        for position in [pattern, body] {
            let mut found = references_at(&mut server, &uri, position);
            found.sort();
            assert_eq!(found, positions, "{label} references must stay in Arm 3");
        }
    }
    let mut width_positions = vec![position_key(&width_pattern), position_key(&width_body)];
    width_positions.sort();
    let mut width_edits = rename_edits_at(&mut server, &uri, width_body, "w");
    width_edits.sort();
    assert_eq!(width_edits, expected_edits(&width_positions, "w"));
    assert!(
        width_edits.iter().all(|(line, _, _)| *line == arm3_line),
        "Arm 3 width rename must stay on Arm 3: {width_edits:?}"
    );

    // Pattern bindings classify as const-like declarations.
    let tokens = semantic_tokens(&mut server, &uri, &text);
    let radius_tokens = tokens_on_line(&tokens, arm1_line as u32, "radius");
    assert_eq!(
        radius_tokens.len(),
        3,
        "expected three radius tokens on Arm 1: {radius_tokens:?}"
    );
    assert_eq!(
        radius_tokens
            .iter()
            .filter(|token| token.modifiers.contains(&"declaration"))
            .count(),
        1,
        "only the pattern binding is a declaration: {radius_tokens:?}"
    );
    assert!(
        radius_tokens
            .iter()
            .all(|token| token.token_type == "variable" && token.modifiers.contains(&"readonly")),
        "pattern bindings should be readonly variables: {radius_tokens:?}"
    );
    let pattern_token = tokens_on_line(&tokens, arm1_line as u32, "radius")
        .into_iter()
        .find(|token| token.modifiers.contains(&"declaration"))
        .expect("Arm 1 radius declaration token");
    assert_eq!(pattern_token.token_type, "variable");
    assert!(
        pattern_token.modifiers.contains(&"readonly"),
        "const pattern binding must be readonly: {pattern_token:?}"
    );
}

#[test]
fn describe_shape_enum_variant_patterns_resolve_to_enum_and_variants() {
    let (mut server, uri, text) = server_with_hello();
    open(&mut server, &uri, &text);

    let enum_shape = position_in(&text, "enum Shape", "Shape");
    let circle_variant = position_in(&text, "Circle(radius: Float),", "Circle");
    let rectangle_variant = position_in(
        &text,
        "Rectangle(width: Float, height: Float),",
        "Rectangle",
    );
    let empty_variant = position_in(&text, "Empty()\n}", "Empty");

    let arm1_line = line_of(&text, "Shape.Circle(radius) if");
    let arm2_line = line_of(&text, "Shape.Circle(radius) =>");
    let arm3_line = line_of(&text, "Shape.Rectangle(width, height)");
    let arm4_line = line_of(&text, "Shape.Empty => \"empty\"");

    let shape_arms = [
        ("Shape.Circle(radius) if", arm1_line),
        ("Shape.Circle(radius) =>", arm2_line),
        ("Shape.Rectangle(width, height)", arm3_line),
        ("Shape.Empty =>", arm4_line),
    ];
    let shape_positions: Vec<Value> = shape_arms
        .iter()
        .map(|(context, _)| position_in(&text, context, "Shape"))
        .collect();

    for (index, (_, _)) in shape_arms.iter().enumerate() {
        let position = shape_positions[index].clone();
        assert_definition_position(
            &mut server,
            &uri,
            position.clone(),
            &enum_shape,
            "enum Shape pattern path",
        );
        let markdown = hover_markdown(&mut server, &uri, position, "enum Shape pattern path");
        assert!(
            markdown.contains("enum Shape"),
            "unexpected enum Shape hover: {markdown}"
        );
    }

    let mut shape_refs = references_at(&mut server, &uri, shape_positions[0].clone());
    shape_refs.sort();
    assert!(
        shape_refs.contains(&position_key(&enum_shape)),
        "Shape references must include the enum declaration: {shape_refs:?}"
    );
    for position in &shape_positions {
        assert!(
            shape_refs.contains(&position_key(position)),
            "Shape references must include every pattern path: {shape_refs:?}"
        );
    }

    for (context, variant, expected_decl, expected_hover) in [
        (
            "Shape.Circle(radius) if",
            "Circle",
            &circle_variant,
            "(enum member) Shape.Circle(radius: Float)",
        ),
        (
            "Shape.Circle(radius) =>",
            "Circle",
            &circle_variant,
            "(enum member) Shape.Circle(radius: Float)",
        ),
        (
            "Shape.Rectangle(width, height)",
            "Rectangle",
            &rectangle_variant,
            "(enum member) Shape.Rectangle(width: Float, height: Float)",
        ),
        (
            "Shape.Empty =>",
            "Empty",
            &empty_variant,
            "(enum member) Shape.Empty()",
        ),
    ] {
        let position = position_in(&text, context, variant);
        assert_definition_position(
            &mut server,
            &uri,
            position.clone(),
            expected_decl,
            "enum variant pattern",
        );
        let markdown = hover_markdown(&mut server, &uri, position, "enum variant pattern");
        assert!(
            markdown.contains(expected_hover),
            "unexpected {variant} hover: {markdown}"
        );
    }

    let tokens = semantic_tokens(&mut server, &uri, &text);
    assert_token(&tokens, arm1_line, "Shape", "enum", None);
    assert_token(&tokens, arm1_line, "Circle", "enumMember", None);
    assert_token(&tokens, arm3_line, "Rectangle", "enumMember", None);
    assert_token(&tokens, arm4_line, "Empty", "enumMember", None);
}

#[test]
fn catch_binding_definition_hover_references_and_rename() {
    let (mut server, uri, text) = server_with_hello();
    open(&mut server, &uri, &text);

    let catch_decl = position_in(&text, "} catch (error) {", "error");
    let catch_body = position_in(&text, "\"[11] caught=\" + error.message", "error");
    let catch_line = line_of(&text, "} catch (error) {") as u64;
    let catch_body_line = line_of(&text, "\"[11] caught=\" + error.message") as u64;

    for (label, position) in [
        ("catch declaration", catch_decl.clone()),
        ("catch body", catch_body.clone()),
    ] {
        assert_definition_position(&mut server, &uri, position.clone(), &catch_decl, label);
        let markdown = hover_markdown(&mut server, &uri, position, label);
        assert!(
            markdown.contains("(parameter) error: Error"),
            "unexpected {label} hover: {markdown}"
        );
    }

    let mut catch_positions = vec![position_key(&catch_decl), position_key(&catch_body)];
    catch_positions.sort();
    for position in [catch_decl.clone(), catch_body.clone()] {
        let mut found = references_at(&mut server, &uri, position);
        found.sort();
        assert_eq!(
            found, catch_positions,
            "catch references must stay scoped to the catch clause"
        );
        assert!(
            found
                .iter()
                .all(|(line, _)| *line == catch_line || *line == catch_body_line),
            "catch references leaked outside the catch clause: {found:?}"
        );
    }

    let mut catch_edits = rename_edits_at(&mut server, &uri, catch_body.clone(), "err");
    catch_edits.sort();
    assert_eq!(catch_edits, expected_edits(&catch_positions, "err"));
    assert!(
        catch_edits
            .iter()
            .all(|(line, _, _)| *line == catch_line || *line == catch_body_line),
        "catch rename leaked outside the catch clause: {catch_edits:?}"
    );

    // The recovery handler's own `error` parameter is a separate binding.
    let recover_param = position_in(&text, "(error: Error): Int =>", "error");
    let recover_body = position_in(&text, "\"[11] recovered from=\" + error.message", "error");
    let recover_line = line_of(&text, "(error: Error): Int =>") as u64;
    let recover_body_line = line_of(&text, "\"[11] recovered from=\" + error.message") as u64;
    assert_definition_position(
        &mut server,
        &uri,
        recover_body.clone(),
        &recover_param,
        "recover handler error",
    );
    let recover_hover = hover_markdown(
        &mut server,
        &uri,
        recover_body.clone(),
        "recover handler error",
    );
    assert!(
        recover_hover.contains("error: Error"),
        "unexpected recover handler hover: {recover_hover}"
    );
    let mut recover_positions = vec![position_key(&recover_param), position_key(&recover_body)];
    recover_positions.sort();
    let mut recover_refs = references_at(&mut server, &uri, recover_body);
    recover_refs.sort();
    assert_eq!(
        recover_refs, recover_positions,
        "recover handler references must not include the catch binding"
    );
    assert!(
        recover_refs
            .iter()
            .all(|(line, _)| *line == recover_line || *line == recover_body_line),
        "recover handler references leaked into the catch clause: {recover_refs:?}"
    );
}

#[test]
fn typed_array_destructured_and_or_pattern_bindings() {
    let source = "import { Array, Map } from \"std/collections\"\n\n\
function label(value: Int | String): String {\n\
  return match (value) {\n\
    (n: Int) => n.toString(),\n\
    (s: String) => s\n\
  }\n\
}\n\n\
function mutableLabel(value: Int | String): String {\n\
  return match (value) {\n\
    (let m: Int) => m.toString(),\n\
    (s: String) => s\n\
  }\n\
}\n\n\
function sumPair(pair: [Int, Int]): Int {\n\
  return match (pair) {\n\
    [a, b] => a + b\n\
  }\n\
}\n\n\
function destructure(values: Array<Int>): Int {\n\
  const [first, ...rest] = values\n\
  return first + rest.length\n\
}\n\n\
function iterate(counts: Map<String, Int>): Int {\n\
  let total = 0\n\
  for (const [k, v] of counts) {\n\
    total = total + v\n\
  }\n\
  return total\n\
}\n\n\
function choose(flag: Boolean): Boolean {\n\
  return match (flag) {\n\
    (x || x) => x\n\
  }\n\
}\n";
    let uri = "tsp://workspace/pattern_bindings.tsp";
    let mut server = common::server_with_stdlib();
    let diagnostics = open(&mut server, uri, source);
    let blocking: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["severity"] != 4)
        .collect();
    assert!(
        blocking.is_empty(),
        "pattern fixture must have no blocking diagnostics, got {blocking:?}"
    );

    // Typed pattern binding `(n: Int)`.
    let n_pattern = position_in(source, "(n: Int)", "n");
    let n_body = position_in(source, "=> n.toString()", "n");
    let n_line = line_of(source, "(n: Int) => n.toString()") as u64;
    assert_definition_position(
        &mut server,
        uri,
        n_body.clone(),
        &n_pattern,
        "typed pattern n",
    );
    let n_hover = hover_markdown(&mut server, uri, n_body.clone(), "typed pattern n");
    assert!(
        n_hover.contains("const n: Int"),
        "unexpected typed pattern hover: {n_hover}"
    );
    let mut n_positions = vec![position_key(&n_pattern), position_key(&n_body)];
    n_positions.sort();
    for position in [n_pattern.clone(), n_body.clone()] {
        let mut found = references_at(&mut server, uri, position);
        found.sort();
        assert_eq!(
            found, n_positions,
            "typed pattern references must stay in arm"
        );
    }
    let mut n_edits = rename_edits_at(&mut server, uri, n_body.clone(), "value");
    n_edits.sort();
    assert_eq!(n_edits, expected_edits(&n_positions, "value"));
    assert!(
        n_edits.iter().all(|(line, _, _)| *line == n_line),
        "typed pattern rename must stay on its arm: {n_edits:?}"
    );

    // Typed pattern binding `(s: String)`.
    let s_pattern = position_in(source, "(s: String) => s", "s");
    let s_body = position_in(source, "=> s\n", "s");
    assert_definition_position(
        &mut server,
        uri,
        s_body.clone(),
        &s_pattern,
        "typed pattern s",
    );
    let s_hover = hover_markdown(&mut server, uri, s_body, "typed pattern s");
    assert!(
        s_hover.contains("const s: String"),
        "unexpected typed pattern hover: {s_hover}"
    );

    // Mutable typed pattern binding `(let m: Int)`.
    let m_pattern = position_in(source, "(let m: Int)", "m");
    let m_body = position_in(source, "=> m.toString()", "m");
    let m_line = line_of(source, "(let m: Int) => m.toString()");
    assert_definition_position(
        &mut server,
        uri,
        m_body.clone(),
        &m_pattern,
        "mutable typed pattern m",
    );
    let m_hover = hover_markdown(&mut server, uri, m_body.clone(), "mutable typed pattern m");
    assert!(
        m_hover.contains("let m: Int"),
        "unexpected mutable typed pattern hover: {m_hover}"
    );
    let tokens = semantic_tokens(&mut server, uri, source);
    let m_tokens = tokens_on_line(&tokens, m_line, "m");
    assert!(
        m_tokens.iter().any(|token| {
            token.token_type == "variable"
                && token.modifiers.contains(&"declaration")
                && !token.modifiers.contains(&"readonly")
        }),
        "mutable pattern declaration must not be readonly: {m_tokens:?}"
    );
    let n_tokens = tokens_on_line(&tokens, n_line as u32, "n");
    assert!(
        n_tokens.iter().any(|token| {
            token.token_type == "variable"
                && token.modifiers.contains(&"declaration")
                && token.modifiers.contains(&"readonly")
        }),
        "immutable pattern declaration must be readonly: {n_tokens:?}"
    );

    // Array pattern `[a, b]`.
    let a_pattern = position_in(source, "[a, b] => a + b", "a");
    let b_pattern = position_in(source, "[a, b] => a + b", "b");
    let a_body = position_in(source, "=> a + b", "a");
    let b_body = position_in(source, "=> a + b", "b");
    let array_line = line_of(source, "[a, b] => a + b") as u64;
    for (label, body, pattern, expected_hover) in [
        (
            "array pattern a",
            a_body.clone(),
            a_pattern.clone(),
            "const a: Int",
        ),
        (
            "array pattern b",
            b_body.clone(),
            b_pattern.clone(),
            "const b: Int",
        ),
    ] {
        assert_definition_position(&mut server, uri, body.clone(), &pattern, label);
        let markdown = hover_markdown(&mut server, uri, body.clone(), label);
        assert!(
            markdown.contains(expected_hover),
            "unexpected {label} hover: {markdown}"
        );
        let mut positions = vec![position_key(&pattern), position_key(&body)];
        positions.sort();
        let mut found = references_at(&mut server, uri, body.clone());
        found.sort();
        assert_eq!(found, positions, "{label} references must stay in its arm");
        let mut edits = rename_edits_at(&mut server, uri, body, "item");
        edits.sort();
        assert_eq!(edits, expected_edits(&positions, "item"));
        assert!(
            edits.iter().all(|(line, _, _)| *line == array_line),
            "{label} rename must stay on its arm: {edits:?}"
        );
    }

    // Destructured variable binding `const [first, ...rest] = values`.
    let first_pattern = position_in(source, "const [first, ...rest]", "first");
    let rest_pattern = position_in(source, "const [first, ...rest]", "rest");
    let first_body = position_in(source, "return first + rest.length", "first");
    let rest_body = position_in(source, "return first + rest.length", "rest");
    assert_definition_position(
        &mut server,
        uri,
        first_body.clone(),
        &first_pattern,
        "destructured first",
    );
    let first_hover = hover_markdown(&mut server, uri, first_body.clone(), "destructured first");
    assert!(
        first_hover.contains("const first: Int"),
        "unexpected destructured first hover: {first_hover}"
    );
    assert_definition_position(
        &mut server,
        uri,
        rest_body.clone(),
        &rest_pattern,
        "destructured rest",
    );
    let rest_hover = hover_markdown(&mut server, uri, rest_body.clone(), "destructured rest");
    assert!(
        rest_hover.contains("const rest: Array<Int>"),
        "unexpected destructured rest hover: {rest_hover}"
    );
    let mut first_positions = vec![position_key(&first_pattern), position_key(&first_body)];
    first_positions.sort();
    let mut first_refs = references_at(&mut server, uri, first_body);
    first_refs.sort();
    assert_eq!(first_refs, first_positions);
    let mut first_edits = rename_edits_at(&mut server, uri, first_pattern, "head");
    first_edits.sort();
    assert_eq!(first_edits, expected_edits(&first_positions, "head"));

    // `for (const [k, v] of counts)` destructured loop binding.
    let k_pattern = position_in(source, "for (const [k, v] of counts)", "k");
    let v_pattern = position_in(source, "for (const [k, v] of counts)", "v");
    let v_body = position_in(source, "total = total + v", "v");
    assert_definition_position(&mut server, uri, k_pattern.clone(), &k_pattern, "loop k");
    let k_hover = hover_markdown(&mut server, uri, k_pattern, "loop k");
    assert!(
        k_hover.contains("const k: String"),
        "unexpected loop key hover: {k_hover}"
    );
    assert_definition_position(&mut server, uri, v_body.clone(), &v_pattern, "loop v");
    let v_hover = hover_markdown(&mut server, uri, v_body.clone(), "loop v");
    assert!(
        v_hover.contains("const v: Int"),
        "unexpected loop value hover: {v_hover}"
    );
    let mut v_positions = vec![position_key(&v_pattern), position_key(&v_body)];
    v_positions.sort();
    let mut v_refs = references_at(&mut server, uri, v_body);
    v_refs.sort();
    assert_eq!(v_refs, v_positions);

    // Or-pattern `(x || x) => x` shares one binding across both alternatives.
    let or_arm = source.find("(x || x) => x").expect("or-pattern arm");
    let or_first = position_at(source, or_arm + 1);
    let or_second = position_at(source, or_arm + "(x || ".len());
    let or_body = position_at(source, or_arm + "(x || x) => ".len());
    assert_definition_position(&mut server, uri, or_body.clone(), &or_first, "or-pattern x");
    let or_hover = hover_markdown(&mut server, uri, or_body.clone(), "or-pattern x");
    assert!(
        or_hover.contains("const x: Boolean"),
        "unexpected or-pattern hover: {or_hover}"
    );
    let mut or_positions = vec![
        position_key(&or_first),
        position_key(&or_second),
        position_key(&or_body),
    ];
    or_positions.sort();
    for position in [or_first, or_second.clone(), or_body] {
        let mut found = references_at(&mut server, uri, position);
        found.sort();
        assert_eq!(
            found, or_positions,
            "or-pattern references must include both alternatives and the body"
        );
    }
    let mut or_edits = rename_edits_at(&mut server, uri, or_second, "y");
    or_edits.sort();
    assert_eq!(or_edits, expected_edits(&or_positions, "y"));
    assert!(
        or_edits
            .iter()
            .all(|(line, _, _)| *line == line_of(source, "(x || x) => x") as u64),
        "or-pattern rename must stay on its arm: {or_edits:?}"
    );
}
