use serde_json::{json, Value};
use tsp_lsp::server::Server;

const URI: &str = "file:///qualified-semantic-tokens.tsp";

fn open(source: &str) -> Server {
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    }));
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": URI,
                "version": 1,
                "languageId": "tsp",
                "text": source
            }
        }
    }));
    server
}

fn decode_semantic_tokens(response: &Value) -> Vec<(usize, usize, usize, usize)> {
    let data = response
        .pointer("/result/data")
        .and_then(Value::as_array)
        .expect("semantic token data");
    let mut line = 0usize;
    let mut character = 0usize;
    let mut tokens = Vec::new();
    for chunk in data.as_chunks::<5>().0 {
        let delta_line = chunk[0].as_u64().expect("delta line") as usize;
        let delta_start = chunk[1].as_u64().expect("delta start") as usize;
        let length = chunk[2].as_u64().expect("length") as usize;
        let token_type = chunk[3].as_u64().expect("token type") as usize;
        if delta_line > 0 {
            line += delta_line;
            character = delta_start;
        } else {
            character += delta_start;
        }
        tokens.push((line, character, length, token_type));
    }
    tokens
}

fn semantic_tokens(server: &mut Server) -> Vec<(usize, usize, usize, usize)> {
    let response = server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/semanticTokens/full",
            "params": {"textDocument": {"uri": URI}}
        }))
        .into_iter()
        .next()
        .expect("semantic token response");
    decode_semantic_tokens(&response)
}

fn assert_dots_uncolored(tokens: &[(usize, usize, usize, usize)], source: &str) {
    for (line_index, line) in source.lines().enumerate() {
        for (byte_index, _) in line.match_indices('.') {
            let character = line[..byte_index].encode_utf16().count();
            assert!(
                tokens.iter().all(|&(line, start, length, _)| {
                    line != line_index || character < start || character >= start + length
                }),
                "dot at ({line_index}, {character}) must not receive a semantic token: {tokens:?}"
            );
        }
    }
}

fn assert_token(
    tokens: &[(usize, usize, usize, usize)],
    source: &str,
    line: usize,
    needle: &str,
    token_type: usize,
) {
    let text = source.lines().nth(line).expect("source line");
    let character = text.find(needle).expect("token text");
    let length = needle.encode_utf16().count();
    assert!(
        tokens.contains(&(line, character, length, token_type)),
        "missing ({line}, {character}, {length}, {token_type}) for `{needle}` in {tokens:?}"
    );
}

#[test]
fn colors_qualified_std_type_references_segment_by_segment() {
    let source = concat!(
        "import { Promise } from \"std/async\"\n",
        "import { Iterator } from \"std/collections\"\n",
        "import { Base64 } from \"std/encoding\"\n",
        "import { ReadonlyArray } from \"std/collections\"\n",
        "\n",
        "let bytes: ReadonlyArray<Int.UInt8> = []\n",
        "type Settled = Promise.SettledResult<Int, Error>\n",
        "let iter: Iterator.Object<Int> = bytes.values()\n",
        "let alphabet: Base64.Alphabet = Base64.Alphabet.Standard\n",
    );
    let mut server = open(source);
    let tokens = semantic_tokens(&mut server);
    assert_dots_uncolored(&tokens, source);

    // `Int.UInt8` is a prelude class merged with a namespace; both segments are classes.
    assert_token(&tokens, source, 5, "Int", 1);
    assert_token(&tokens, source, 5, "UInt8", 1);
    // Nested enum type in a class+namespace declaration.
    assert_token(&tokens, source, 6, "Promise", 1);
    assert_token(&tokens, source, 6, "SettledResult", 3);

    // Nested interface in an interface+namespace declaration.
    assert_token(&tokens, source, 7, "Iterator", 2);
    assert_token(&tokens, source, 7, "Object", 2);

    // Nested enum in a namespace declaration.
    assert_token(&tokens, source, 8, "Base64", 0);
    assert_token(&tokens, source, 8, "Alphabet", 3);
    // The trailing enum member keeps its enum-member token.
    assert_token(&tokens, source, 8, "Standard", 11);
}

#[test]
fn colors_user_defined_qualified_type_references() {
    let source = concat!(
        "namespace Foo {\n",
        "  export class Bar {}\n",
        "}\n",
        "namespace A.B {\n",
        "  export class C {}\n",
        "}\n",
        "let foo: Foo.Bar = new Foo.Bar()\n",
        "let deep: A.B.C = new A.B.C()\n",
    );
    let mut server = open(source);
    let tokens = semantic_tokens(&mut server);
    assert_dots_uncolored(&tokens, source);

    assert_token(&tokens, source, 6, "Foo", 0);
    assert_token(&tokens, source, 6, "Bar", 1);
    assert_token(&tokens, source, 7, "A", 0);
    assert_token(&tokens, source, 7, "B", 0);
    assert_token(&tokens, source, 7, "C", 1);
}
