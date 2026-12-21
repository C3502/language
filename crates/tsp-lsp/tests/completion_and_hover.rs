use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tsp_lsp::server::Server;
use tsp_lsp::{analysis, stdlib_files};

const URI: &str = "file:///completion-and-hover.tsp";

fn open(source: &str) -> Server {
    open_at(URI, source)
}

fn open_at(uri: &str, source: &str) -> Server {
    open_at_with_definition_links(uri, source, false)
}

fn open_at_with_definition_links(uri: &str, source: &str, link_support: bool) -> Server {
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "capabilities": {
                "textDocument": {
                    "definition": {
                        "linkSupport": link_support
                    }
                }
            }
        }
    }));
    let _ = open_existing(&mut server, uri, source);
    server
}

fn open_existing(server: &mut Server, uri: &str, source: &str) -> Vec<Value> {
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": uri,
                "version": 1,
                "languageId": "tsp",
                "text": source
            }
        }
    }))
}

fn position(source: &str, offset: usize) -> (usize, usize) {
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count();
    let character = prefix.rfind('\n').map(|index| index + 1).unwrap_or(0);
    (line, offset - character)
}

fn request(server: &mut Server, method: &str, source: &str, offset: usize) -> Value {
    request_at(server, URI, method, source, offset)
}

fn request_at(server: &mut Server, uri: &str, method: &str, source: &str, offset: usize) -> Value {
    let (line, character) = position(source, offset);
    server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": method,
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
                "context": {"triggerKind": 1}
            }
        }))
        .into_iter()
        .next()
        .unwrap_or(Value::Null)
}

fn completion_labels(server: &mut Server, source: &str, offset: usize) -> Vec<String> {
    request(server, "textDocument/completion", source, offset)
        .pointer("/result/items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("label").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn completion_labels_at(
    server: &mut Server,
    uri: &str,
    source: &str,
    offset: usize,
) -> Vec<String> {
    request_at(server, uri, "textDocument/completion", source, offset)
        .pointer("/result/items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("label").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn hover_text(server: &mut Server, source: &str, offset: usize) -> String {
    request(server, "textDocument/hover", source, offset)
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn assert_contains(labels: &[String], expected: &[&str]) {
    for name in expected {
        assert!(
            labels.iter().any(|label| label == name),
            "missing `{name}` in {labels:?}"
        );
    }
}

fn assert_missing(labels: &[String], unexpected: &[&str]) {
    for name in unexpected {
        assert!(
            !labels.iter().any(|label| label == name),
            "unexpected `{name}` in {labels:?}"
        );
    }
}

fn assert_definition_in_std(server: &mut Server, source: &str, marker: &str) {
    let start = source.find(marker).expect("definition marker");
    let offset = start + marker.rfind('.').map_or(0, |index| index + 1);
    let definition = request(server, "textDocument/definition", source, offset);
    let uri = definition
        .pointer("/result/uri")
        .and_then(Value::as_str)
        .expect("definition URI");
    assert!(
        uri.contains("/stdlib/") && uri.ends_with("/std/index.d.tsp"),
        "unexpected standard-library definition URI for {marker}: {definition}"
    );
    assert!(
        definition.pointer("/result/range/start").is_some(),
        "definition range missing for {marker}: {definition}"
    );
}

fn assert_std_member_definition(
    server: &mut Server,
    source: &str,
    marker: &str,
    module: &str,
    owner: &str,
    member: &str,
) {
    let start = source.find(marker).expect("definition marker");
    let offset = start + marker.rfind('.').expect("member marker") + 1;
    let definition = request(server, "textDocument/definition", source, offset);
    let expected_uri = stdlib_files::file_uri(module).expect("standard-library URI");
    assert_eq!(
        definition.pointer("/result/uri").and_then(Value::as_str),
        Some(expected_uri.as_str()),
        "unexpected definition URI for {marker}: {definition}"
    );
    let file = stdlib_files::file(module).expect("standard-library file");
    let span = file
        .member_span(owner, member)
        .expect("standard-library member span");
    let expected_range = stdlib_files::range_json(module, span).expect("standard-library range");
    assert_eq!(
        definition.pointer("/result/range"),
        Some(&expected_range),
        "unexpected definition range for {marker}: {definition}"
    );
}

fn assert_std_completion(source: &str, marker: &str, expected: &[&str]) {
    let mut server = open(source);
    let offset = source.find(marker).expect("completion marker") + marker.len();
    let labels = completion_labels(&mut server, source, offset);
    assert_contains(&labels, expected);
}

fn signature_labels(server: &mut Server, source: &str, marker: &str) -> Vec<String> {
    request(
        server,
        "textDocument/signatureHelp",
        source,
        source.find(marker).expect("signature marker") + marker.len(),
    )
    .pointer("/result/signatures")
    .and_then(Value::as_array)
    .map(|signatures| {
        signatures
            .iter()
            .filter_map(|signature| signature.get("label").and_then(Value::as_str))
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

#[test]
fn core_std_contract_members_complete_for_collections_text_errors_and_promises() {
    let collection_imports = concat!(
        "import { Array, ReadonlyArray, Map, ReadonlyMap, Set, ReadonlySet, Iterator, Generator } ",
        "from \"std/collections\"\n"
    );

    assert_std_completion(
        &format!("{collection_imports}let arr: Array<Int> = Array.of(1)\narr."),
        "arr.",
        &[
            "at",
            "concat",
            "copyWithin",
            "entries",
            "every",
            "fill",
            "filter",
            "find",
            "findIndex",
            "findLast",
            "findLastIndex",
            "flat",
            "flatMap",
            "forEach",
            "get",
            "includes",
            "indexOf",
            "iterator",
            "join",
            "keys",
            "lastIndexOf",
            "length",
            "map",
            "pop",
            "push",
            "reduce",
            "reduceRight",
            "reverse",
            "set",
            "shift",
            "slice",
            "some",
            "sort",
            "splice",
            "toReversed",
            "toSorted",
            "toSpliced",
            "toString",
            "unshift",
            "values",
            "with",
        ],
    );
    assert_std_completion(
        &format!("{collection_imports}let map: Map<String, Int> = new Map()\nmap."),
        "map.",
        &[
            "clear",
            "delete",
            "entries",
            "forEach",
            "get",
            "getOrInsert",
            "getOrInsertComputed",
            "has",
            "iterator",
            "keys",
            "set",
            "size",
            "values",
        ],
    );
    assert_std_completion(
        &format!("{collection_imports}let set: Set<Int> = new Set()\nset."),
        "set.",
        &[
            "add",
            "clear",
            "delete",
            "difference",
            "entries",
            "forEach",
            "has",
            "intersection",
            "isDisjointFrom",
            "isSubsetOf",
            "isSupersetOf",
            "iterator",
            "keys",
            "size",
            "symmetricDifference",
            "union",
            "values",
        ],
    );
    assert_std_completion(
        &format!("{collection_imports}let roArr: ReadonlyArray<Int> = Array.of(1)\nroArr."),
        "roArr.",
        &[
            "at", "entries", "filter", "get", "iterator", "length", "map", "toString",
        ],
    );
    assert_std_completion(
        &format!("{collection_imports}let roMap: ReadonlyMap<String, Int> = new Map()\nroMap."),
        "roMap.",
        &[
            "entries", "forEach", "get", "has", "iterator", "keys", "size", "values",
        ],
    );
    assert_std_completion(
        &format!("{collection_imports}let roSet: ReadonlySet<Int> = new Set()\nroSet."),
        "roSet.",
        &[
            "difference",
            "entries",
            "forEach",
            "has",
            "intersection",
            "isDisjointFrom",
            "isSubsetOf",
            "isSupersetOf",
            "iterator",
            "keys",
            "size",
            "symmetricDifference",
            "union",
            "values",
        ],
    );
    assert_std_completion(
        &format!(
            "{collection_imports}let iterator: Iterator<Int> = Array.of(1).iterator()\niterator."
        ),
        "iterator.",
        &["next"],
    );
    assert_std_completion(
        &format!("{collection_imports}let generator: Generator<Int>\ngenerator."),
        "generator.",
        &["dispose", "iterator", "next"],
    );
    assert_std_completion(
        "const str: String = \"text\"\nstr.",
        "str.",
        &[
            "at",
            "charAt",
            "charCodeAt",
            "codePointAt",
            "concat",
            "endsWith",
            "includes",
            "indexOf",
            "isWellFormed",
            "lastIndexOf",
            "normalize",
            "padEnd",
            "padStart",
            "repeat",
            "slice",
            "split",
            "startsWith",
            "substring",
            "toLowerCase",
            "toUpperCase",
            "toString",
            "toWellFormed",
            "trim",
            "trimEnd",
            "trimStart",
        ],
    );
    assert_std_completion(
        "const error = new Error()\nerror.",
        "error.",
        &["cause", "message", "name", "stack", "toString"],
    );
    assert_std_completion(
        "import { Promise } from \"std/async\"\nPromise.",
        "Promise.",
        &[
            "all",
            "allSettled",
            "any",
            "race",
            "reject",
            "resolve",
            "try",
            "withResolvers",
        ],
    );
    assert_std_completion(
        "import { Promise } from \"std/async\"\nlet promise: Promise<Int> = Promise.resolve(1)\npromise.",
        "promise.",
        &["catch", "finally", "then"],
    );
}

#[test]
fn core_std_member_hover_and_definition_use_declared_members() {
    let source = concat!(
        "import { Array, Map, Iterator, Generator } from \"std/collections\"\n",
        "import { Promise } from \"std/async\"\n",
        "let arr: Array<Int> = Array.of(1)\n",
        "let map: Map<String, Int> = new Map()\n",
        "let iterator: Iterator<Int> = arr.iterator()\n",
        "let generator: Generator<Int>\n",
        "let promise: Promise<Int> = Promise.resolve(1)\n",
        "const str: String = \"text\"\n",
        "const error = new Error()\n",
        "arr.push\n",
        "map.get\n",
        "iterator.next\n",
        "generator.dispose\n",
        "str.toUpperCase\n",
        "error.message\n",
        "Promise.all\n",
        "Promise.try\n",
        "Promise.withResolvers\n",
        "promise.then\n",
        "promise.catch\n",
        "promise.finally\n",
    );
    let mut server = open(source);

    for (marker, expected) in [
        ("arr.push", "push(...items: T[]): Int"),
        ("map.get", "get(key: K): Optional<V>"),
        ("iterator.next", "next(): Output"),
        ("generator.dispose", "dispose(): void"),
        ("str.toUpperCase", "toUpperCase(): String"),
        ("error.message", "message: String"),
        (
            "Promise.all",
            "all<T, R = void>(values: Iterable<T, R>): Promise<Array<Awaited<T>>, Error & AwaitedError<T>>",
        ),
        (
            "Promise.try",
            "try<T, Args = []>(callback: PromiseCallback<T, Args>, ...args: Args): Promise<Awaited<T>, Error & AwaitedError<T>>",
        ),
        (
            "Promise.withResolvers",
            "withResolvers<T = unknown, E extends Error = never>(): PromiseWithResolvers<T, E>",
        ),
        ("promise.then", "then<U, V>"),
        ("promise.catch", "catch(onRejected?: Nullable<never>): Promise<T, E>"),
        (
            "promise.finally",
            "finally<U = never>(onFinally?: Nullable<PromiseFinallyHandler<U>>): Promise<T, E | AwaitedError<U>>",
        ),
    ] {
        let offset = source.find(marker).expect("hover marker") + marker.rfind('.').unwrap() + 1;
        let hover = hover_text(&mut server, source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }

    for (marker, module, owner, member) in [
        ("arr.push", "std/collections", "Array", "push"),
        ("map.get", "std/collections", "Map", "get"),
        ("iterator.next", "std/collections", "Iterator", "next"),
        (
            "generator.dispose",
            "std/collections",
            "Generator",
            "dispose",
        ),
        ("str.toUpperCase", "std", "String", "toUpperCase"),
        ("error.message", "std", "Error", "message"),
        ("Promise.all", "std/async", "Promise", "all"),
        ("Promise.try", "std/async", "Promise", "try"),
        (
            "Promise.withResolvers",
            "std/async",
            "Promise",
            "withResolvers",
        ),
    ] {
        assert_std_member_definition(&mut server, source, marker, module, owner, member);
    }
}

#[test]
fn core_std_signature_help_includes_declared_overloads() {
    let cases = [
        (
            "import { Promise } from \"std/async\"\nPromise.resolve(",
            "Promise.resolve(",
            2usize,
            "Promise.resolve",
        ),
        (
            "import { Promise } from \"std/async\"\nPromise.all(",
            "Promise.all(",
            2usize,
            "Promise.all",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.of(1)\narr.flat(",
            "arr.flat(",
            2usize,
            "Array.flat",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.of(1)\narr.reduce(",
            "arr.reduce(",
            2usize,
            "Array.reduce",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.of(1)\narr.reduceRight(",
            "arr.reduceRight(",
            2usize,
            "Array.reduceRight",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.of(1)\narr.splice(",
            "arr.splice(",
            2usize,
            "Array.splice",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.of(1)\narr.toSpliced(",
            "arr.toSpliced(",
            2usize,
            "Array.toSpliced",
        ),
        (
            "import { Map } from \"std/collections\"\nMap.groupBy(",
            "Map.groupBy(",
            2usize,
            "Map.groupBy",
        ),
        (
            "import { Promise } from \"std/async\"\nlet promise: Promise<Int> = Promise.resolve(1)\npromise.then(",
            "promise.then(",
            4usize,
            "Promise.then",
        ),
        (
            "import { Promise } from \"std/async\"\nlet promise: Promise<Int> = Promise.resolve(1)\npromise.catch(",
            "promise.catch(",
            3usize,
            "Promise.catch",
        ),
        (
            "import { Promise } from \"std/async\"\nlet promise: Promise<Int> = Promise.resolve(1)\npromise.finally(",
            "promise.finally(",
            1usize,
            "Promise.finally",
        ),
        (
            "import { Promise } from \"std/async\"\nPromise.try(",
            "Promise.try(",
            1usize,
            "Promise.try",
        ),
        (
            "import { Promise } from \"std/async\"\nPromise.withResolvers(",
            "Promise.withResolvers(",
            1usize,
            "Promise.withResolvers",
        ),
        (
            "const str: String = \"text\"\nstr.toUpperCase(",
            "str.toUpperCase(",
            1usize,
            "String.toUpperCase",
        ),
        (
            "const error = new Error()\nerror.toString(",
            "error.toString(",
            1usize,
            "Error.toString",
        ),
    ];

    for (source, marker, expected_count, label_prefix) in cases {
        let mut server = open(source);
        let labels = signature_labels(&mut server, source, marker);
        assert_eq!(
            labels.len(),
            expected_count,
            "{label_prefix} signatures: {labels:?}"
        );
        assert!(
            labels.iter().all(|label| label.starts_with(label_prefix)),
            "{label_prefix} signature labels: {labels:?}"
        );
    }
}

#[test]
fn core_std_member_diagnostics_use_existing_checker_rules() {
    let source = concat!(
        "import { Array, Map } from \"std/collections\"\n",
        "import { Promise } from \"std/async\"\n",
        "let arr: Array<Int> = Array.of(1)\n",
        "let map: Map<String, Int> = new Map()\n",
        "arr.nope()\n",
        "arr.at()\n",
        "map.get()\n",
        "Promise.all()\n",
        "Promise.nope()\n",
    );
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    }));
    let notifications = open_existing(&mut server, URI, source);
    let diagnostics = notifications
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .flat_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .collect::<Vec<_>>();
    let codes = diagnostics
        .iter()
        .filter_map(|diagnostic| diagnostic["code"].as_str())
        .collect::<Vec<_>>();
    assert!(
        codes.contains(&"member-not-found"),
        "expected member-not-found diagnostics, got {diagnostics:?}"
    );
    assert!(
        codes.contains(&"argument-count"),
        "expected argument-count diagnostics, got {diagnostics:?}"
    );
}

#[test]
fn module_completion_triggers_after_quotes_and_ignores_ordinary_strings() {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-module-completion-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create module completion directory");
    let main_path = directory.join("main.tsp");
    let dep_path = directory.join("dep.tsp");
    let uri = format!("file://{}", main_path.to_string_lossy());
    let source = concat!(
        "import xxx from \"\"\n",
        "import {} from ''\n",
        "const msg = \"\""
    );
    fs::write(&main_path, source).expect("write main module");
    fs::write(
        &dep_path,
        "/** Local dependency documentation. */\n\nexport const value = 1\n",
    )
    .expect("write dependency module");

    let mut server = open_at(&uri, source);
    let double_quote_offset = source.find("\"\"").expect("double quote string") + 1;
    let double_quote_labels = completion_labels_at(&mut server, &uri, source, double_quote_offset);
    assert_contains(&double_quote_labels, &["std", "std/process", "./dep"]);
    let double_quote_completion = request_at(
        &mut server,
        &uri,
        "textDocument/completion",
        source,
        double_quote_offset,
    );
    let dep_item = double_quote_completion
        .pointer("/result/items")
        .and_then(Value::as_array)
        .and_then(|items| items.iter().find(|item| item["label"] == "./dep"))
        .expect("relative module completion");
    assert_eq!(
        dep_item
            .pointer("/documentation/value")
            .and_then(Value::as_str),
        Some("Local dependency documentation.")
    );
    assert_eq!(
        dep_item
            .pointer("/textEdit/newText")
            .and_then(Value::as_str),
        Some("./dep")
    );

    let single_quote_offset = source.find("''").expect("single quote string") + 1;
    let single_quote_labels = completion_labels_at(&mut server, &uri, source, single_quote_offset);
    assert_contains(&single_quote_labels, &["std", "std/process", "./dep"]);

    let ordinary_string_offset = source.rfind("\"\"").expect("ordinary string") + 1;
    assert!(completion_labels_at(&mut server, &uri, source, ordinary_string_offset).is_empty());

    fs::remove_dir_all(directory).expect("remove module completion directory");
}

#[test]
fn module_definition_and_hover_cover_the_complete_quoted_specifier() {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-module-definition-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create module definition directory");
    let main_path = directory.join("main.tsp");
    let dependency_path = directory.join("cli-smoke.tsp");
    let uri = format!("file://{}", main_path.to_string_lossy());
    let source = "import value from './cli-smoke'";
    fs::write(&main_path, source).expect("write main module");
    fs::write(&dependency_path, "export const value = 1\n").expect("write dependency module");

    let mut server = open_at_with_definition_links(&uri, source, true);
    let quote_start = source.find('\'').expect("opening quote");
    let quote_end = source.rfind('\'').expect("closing quote");
    let specifier = "'./cli-smoke'";
    let expected_range = json!({
        "start": {"line": 0, "character": quote_start},
        "end": {"line": 0, "character": quote_end + 1}
    });
    for offset in [
        quote_start,
        source.find("./cli-smoke").expect("specifier"),
        source.find('/').expect("slash"),
        source.find("cli").expect("cli"),
        source.find('-').expect("hyphen"),
        source.find("smoke").expect("smoke"),
        quote_end,
    ] {
        let definition = request_at(&mut server, &uri, "textDocument/definition", source, offset);
        assert_eq!(
            definition.pointer("/result/0/originSelectionRange"),
            Some(&expected_range),
            "definition did not return a complete LocationLink for {specifier}: {definition}"
        );
        assert_eq!(
            definition.pointer("/result/0/targetUri"),
            Some(&Value::String(format!(
                "file://{}",
                dependency_path.to_string_lossy()
            )))
        );
        assert!(definition.pointer("/result/0/targetRange").is_some());
        assert!(definition
            .pointer("/result/0/targetSelectionRange")
            .is_some());
    }

    for offset in [
        quote_start,
        source.find("./cli-smoke").expect("specifier"),
        source.find('/').expect("slash"),
        source.find("cli").expect("cli"),
        source.find('-').expect("hyphen"),
        source.find("smoke").expect("smoke"),
        quote_end,
    ] {
        let hover = request_at(&mut server, &uri, "textDocument/hover", source, offset);
        assert_eq!(hover.pointer("/result/range"), Some(&expected_range));
    }

    fs::remove_dir_all(directory).expect("remove module definition directory");
}

#[test]
fn annotation_at_sign_is_not_navigable_or_hoverable() {
    let source = "annotation Test {}\n@Test class Example {}";
    let mut server = open(source);
    let at_offset = source.rfind('@').expect("annotation at sign");
    let name_offset = at_offset + 1;
    for method in [
        "textDocument/definition",
        "textDocument/typeDefinition",
        "textDocument/hover",
    ] {
        let result = request(&mut server, method, source, at_offset);
        assert_eq!(
            result.pointer("/result"),
            Some(&Value::Null),
            "{method} at @ should return null: {result}"
        );
    }

    let definition = request(&mut server, "textDocument/definition", source, name_offset);
    assert_eq!(
        definition.pointer("/result/uri").and_then(Value::as_str),
        Some(URI)
    );

    let hover = request(&mut server, "textDocument/hover", source, name_offset);
    assert!(hover.pointer("/result/contents").is_some(), "{hover}");
}

#[test]
fn annotation_name_definition_links_exclude_the_at_sign() {
    let source = "annotation Test {}\n@Test class Example {}";
    let mut server = open_at_with_definition_links(URI, source, true);
    let name_offset = source.rfind('@').expect("annotation at sign") + 1;
    let definition = request(&mut server, "textDocument/definition", source, name_offset);
    assert_eq!(
        definition.pointer("/result/0/originSelectionRange/start/character"),
        Some(&json!(1))
    );
    assert_eq!(
        definition.pointer("/result/0/originSelectionRange/end/character"),
        Some(&json!(5))
    );
}

#[test]
fn value_position_namespace_receiver_completes_only_namespace_members() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id = Identifier."
    );
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(&labels, &["create"]);
    assert_missing(
        &labels,
        &[
            "getName",
            "setName",
            "clone",
            "toString",
            "getSourcePosition",
        ],
    );
}

#[test]
fn instance_receiver_completes_interface_members() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id: Identifier = Identifier.create(\"test\");\n",
        "id."
    );
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(
        &labels,
        &[
            "getName",
            "setName",
            "getSourcePosition",
            "clone",
            "toString",
        ],
    );
    assert_missing(&labels, &["create"]);
}

#[test]
fn class_members_complete_for_inherited_instances_and_chained_factory_calls() {
    let source = concat!(
        "class Base {\n",
        "  baseValue: Int;\n",
        "  baseMethod(): String { return \"base\" }\n",
        "}\n",
        "class Value extends Base {\n",
        "  value: Int;\n",
        "  next(): Value { return this }\n",
        "}\n",
        "class Factory {\n",
        "  static create(): Value { return new Value() }\n",
        "}\n",
        "const value = Factory.create().next()\n",
        "Factory.create().next().\n",
        "value.baseMethod()",
    );
    let mut server = open(source);
    let marker = "Factory.create().next().";
    let offset = source.find(marker).expect("chain marker") + marker.len();
    let labels = completion_labels(&mut server, source, offset);
    assert_contains(&labels, &["baseMethod", "baseValue", "next", "value"]);
    assert_missing(&labels, &["create", "constructor"]);
}

#[test]
fn chained_member_completion_works_inside_class_methods() {
    let source = concat!(
        "class Nested {\n",
        "  next(): Nested { return this }\n",
        "  visible(): String { return \"visible\" }\n",
        "}\n",
        "class Chain {\n",
        "  field: Nested = new Nested()\n",
        "  next(): Chain { return this }\n",
        "  visible(): String { return \"visible\" }\n",
        "  read(): String { return this.next(). }\n",
        "  readField(): String { return this.field.next(). }\n",
        "}\n",
    );
    let mut server = open(source);
    for marker in ["this.next().", "this.field.next()."] {
        let offset = source.find(marker).expect("method chain") + marker.len();
        let labels = completion_labels(&mut server, source, offset);
        assert_contains(&labels, &["next", "visible"]);
        assert_missing(&labels, &["constructor"]);
    }
}

#[test]
fn chained_completion_works_for_imported_factory_members() {
    let source = concat!(
        "import { Identifier } from \"std/ast\"\n",
        "Identifier.create(\"name\").",
    );
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(&labels, &["getName", "getSourcePosition", "toString"]);
    assert_missing(&labels, &["create", "constructor"]);
}

#[test]
fn class_static_and_instance_completion_are_separated_for_parse_factories() {
    let source = concat!(
        "class MyInt extends Int {\n",
        "  private constructor() {}\n",
        "  static parse(value: String): MyInt { return MyInt.parse(value) as MyInt }\n",
        "}\n",
        "Console.log(MyInt.parse(\"1\").)",
    );
    let mut server = open(source);
    let offset = source.rfind('.').expect("member dot") + 1;
    let labels = completion_labels(&mut server, source, offset);
    assert_contains(&labels, &["toString", "toFloat", "toInt32"]);
    assert_missing(&labels, &["parse", "constructor"]);
}

#[test]
fn class_private_constructor_diagnostics_reach_lsp_clients() {
    let source = concat!(
        "class Base {\n",
        "  private constructor() {}\n",
        "}\n",
        "class Child extends Base {}\n",
        "new Child()\n",
    );
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    }));
    let notifications = open_existing(&mut server, URI, source);
    let diagnostics = notifications
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .flat_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .collect::<Vec<_>>();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "inaccessible-constructor"),
        "expected inaccessible constructor diagnostic, got {diagnostics:?}"
    );
}

#[test]
fn class_member_completion_respects_private_and_protected_visibility() {
    let source = concat!(
        "class Base {\n",
        "  private secret(): String { return \"secret\" }\n",
        "  protected inherited(): String { return \"inherited\" }\n",
        "  public visible(): String { return \"visible\" }\n",
        "}\n",
        "class Child extends Base {\n",
        "  read(): String { return this. }\n",
        "}\n",
        "const child: Child = new Child()\n",
        "child.",
    );
    let mut server = open(source);

    let inside_offset = source.find("this.").expect("this member marker") + "this.".len();
    let inside_labels = completion_labels(&mut server, source, inside_offset);
    assert_contains(&inside_labels, &["inherited", "visible"]);
    assert_missing(&inside_labels, &["secret", "constructor"]);

    let outside_offset = source.rfind("child.").expect("child member marker") + "child.".len();
    let outside_labels = completion_labels(&mut server, source, outside_offset);
    assert_contains(&outside_labels, &["visible"]);
    assert_missing(&outside_labels, &["secret", "inherited", "constructor"]);
}

#[test]
fn class_members_support_hover_definition_signature_references_and_rename() {
    let source = concat!(
        "class Base {\n",
        "  visible(): String { return \"visible\" }\n",
        "}\n",
        "class Child extends Base {\n",
        "  read(): String { return this.visible() }\n",
        "}\n",
        "const child: Child = new Child()\n",
        "child.visible()\n",
    );
    let mut server = open(source);

    let call_offset = source.rfind("child.visible").expect("child member call") + "child.".len();
    let hover = hover_text(&mut server, source, call_offset);
    assert!(hover.contains("visible(): String"), "{hover}");

    let definition = request(&mut server, "textDocument/definition", source, call_offset);
    assert_eq!(
        definition.pointer("/result/range/start"),
        Some(&json!({ "line": 1, "character": 2 }))
    );

    let signature = request(
        &mut server,
        "textDocument/signatureHelp",
        source,
        source.rfind("child.visible(").expect("signature call") + "child.visible(".len(),
    );
    assert!(
        signature
            .pointer("/result/signatures/0/label")
            .and_then(Value::as_str)
            .is_some_and(|label| label.contains("visible(): String")),
        "{signature}"
    );

    let declaration_offset = source.find("visible").expect("member declaration");
    let references = request(
        &mut server,
        "textDocument/references",
        source,
        declaration_offset,
    );
    assert_eq!(
        references
            .pointer("/result")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(3)
    );

    let rename = server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": URI},
                "position": {
                    "line": position(source, declaration_offset).0,
                    "character": position(source, declaration_offset).1
                },
                "newName": "shown"
            }
        }))
        .into_iter()
        .next()
        .expect("rename response");
    assert_eq!(
        rename
            .pointer("/result/changes")
            .and_then(|changes| changes.get(URI))
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(3)
    );
}

#[test]
fn chained_class_members_support_navigation_and_signature_help() {
    let source = concat!(
        "class Base {\n",
        "  visible(value: String): String { return value }\n",
        "}\n",
        "class Value extends Base {\n",
        "  next(): Value { return this }\n",
        "  readSuper(): String { return super.visible(\"super\") }\n",
        "}\n",
        "class Factory {\n",
        "  static create(): Value { return new Value() }\n",
        "}\n",
        "Factory.create().next().visible(\"value\")\n",
    );
    let mut server = open(source);

    let visible = source.rfind("visible(").expect("chained visible member");
    let hover = hover_text(&mut server, source, visible);
    assert!(hover.contains("visible(value: String): String"), "{hover}");

    let definition = request(&mut server, "textDocument/definition", source, visible);
    assert_eq!(
        definition.pointer("/result/range/start"),
        Some(&json!({ "line": 1, "character": 2 }))
    );

    let signature = request(
        &mut server,
        "textDocument/signatureHelp",
        source,
        visible + "visible(".len(),
    );
    assert!(
        signature
            .pointer("/result/signatures/0/label")
            .and_then(Value::as_str)
            .is_some_and(|label| label.contains("visible(value: String): String")),
        "{signature}"
    );

    let declaration = source.find("visible(").expect("visible declaration");
    let references = request(&mut server, "textDocument/references", source, declaration);
    assert_eq!(
        references
            .pointer("/result")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(3)
    );

    let rename = server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": URI},
                "position": {
                    "line": position(source, declaration).0,
                    "character": position(source, declaration).1
                },
                "newName": "shown"
            }
        }))
        .into_iter()
        .next()
        .expect("rename response");
    assert_eq!(
        rename
            .pointer("/result/changes")
            .and_then(|changes| changes.get(URI))
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(3)
    );

    let super_offset = source.find("super.visible").expect("super member marker") + "super.".len();
    let super_labels = completion_labels(&mut server, source, super_offset);
    assert_contains(&super_labels, &["visible"]);
    assert_missing(&super_labels, &["constructor", "next"]);
}

#[test]
fn class_lsp_matrix_covers_types_hierarchies_highlights_and_call_hierarchy() {
    let source = concat!(
        "class Base {\n",
        "  visible(): String { return \"visible\" }\n",
        "}\n",
        "class Child extends Base {\n",
        "  read(): String { return this.visible() }\n",
        "}\n",
        "const child: Child = new Child()\n",
        "function run(): String { return child.read() }\n",
        "run()\n",
        "child.visible()\n",
    );
    let mut server = open(source);

    let type_definition = request(
        &mut server,
        "textDocument/typeDefinition",
        source,
        source.find("child.read").expect("child read"),
    );
    assert_eq!(
        type_definition.pointer("/result/range/start"),
        Some(&json!({ "line": 3, "character": 6 }))
    );

    let highlights = request(
        &mut server,
        "textDocument/documentHighlight",
        source,
        source.rfind("visible").expect("visible call"),
    );
    assert!(
        highlights
            .pointer("/result")
            .and_then(Value::as_array)
            .is_some_and(|items| items.len() >= 3),
        "{highlights}"
    );

    let prepare_rename = request(
        &mut server,
        "textDocument/prepareRename",
        source,
        source.find("visible").expect("visible declaration"),
    );
    assert_eq!(
        prepare_rename.pointer("/result/placeholder"),
        Some(&json!("visible"))
    );

    let implementation = request(
        &mut server,
        "textDocument/implementation",
        source,
        source.find("Base").expect("base declaration"),
    );
    assert_eq!(
        implementation.pointer("/result/0/range/start/line"),
        Some(&json!(3))
    );

    let type_hierarchy = request(
        &mut server,
        "textDocument/prepareTypeHierarchy",
        source,
        source.find("Child").expect("child declaration"),
    );
    let type_hierarchy_item = type_hierarchy
        .pointer("/result/0")
        .cloned()
        .expect("type hierarchy item");
    assert_eq!(type_hierarchy_item.get("name"), Some(&json!("Child")));
    let supertypes = server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "typeHierarchy/supertypes",
            "params": {"item": type_hierarchy_item}
        }))
        .into_iter()
        .next()
        .expect("supertype response");
    assert_eq!(supertypes.pointer("/result/0/name"), Some(&json!("Base")));

    let call_hierarchy = request(
        &mut server,
        "textDocument/prepareCallHierarchy",
        source,
        source.find("read").expect("read declaration"),
    );
    let call_hierarchy_item = call_hierarchy
        .pointer("/result/0")
        .cloned()
        .expect("call hierarchy item");
    assert_eq!(call_hierarchy_item.get("name"), Some(&json!("read")));

    let outgoing = server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "callHierarchy/outgoingCalls",
            "params": {"item": call_hierarchy_item}
        }))
        .into_iter()
        .next()
        .expect("outgoing call response");
    assert_eq!(
        outgoing.pointer("/result/0/to/name"),
        Some(&json!("visible"))
    );

    let folding = request(
        &mut server,
        "textDocument/foldingRange",
        source,
        source.len(),
    );
    assert!(
        folding
            .pointer("/result")
            .and_then(Value::as_array)
            .is_some_and(|items| items.len() >= 2),
        "{folding}"
    );

    let semantic_tokens = request(&mut server, "textDocument/semanticTokens/full", source, 0);
    assert!(
        semantic_tokens
            .pointer("/result/data")
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty()),
        "{semantic_tokens}"
    );
}

#[test]
fn readonly_instance_receiver_completes_readonly_members_only() {
    let source = concat!(
        "import { ReadonlyIdentifier } from \"std/ast\";\n",
        "const id: ReadonlyIdentifier = ReadonlyIdentifier.create(\"test\");\n",
        "id."
    );
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(
        &labels,
        &["getName", "getSourcePosition", "clone", "toString"],
    );
    assert_missing(&labels, &["setName", "create"]);
}

#[test]
fn type_position_namespace_receiver_completes_type_members() {
    let source = concat!("import { Type } from \"std/ast\";\n", "let value: Type.");
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(
        &labels,
        &[
            "Class",
            "Interface",
            "Enum",
            "Function",
            "Union",
            "Intersection",
            "Tuple",
            "Keyword",
            "Literal",
            "Member",
            "TypeParameter",
        ],
    );
    assert_missing(&labels, &["create"]);
}

#[test]
fn type_alias_position_namespace_receiver_completes_type_members() {
    let source = concat!("import { Type } from \"std/ast\";\n", "type Alias = Type.");
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(&labels, &["Class", "Interface", "Keyword"]);
}

#[test]
fn completes_std_imports_and_module_specifiers() {
    let import_source = "import { } from \"std/ast\"";
    let mut server = open(import_source);
    let labels = completion_labels(&mut server, import_source, 8);
    assert_contains(&labels, &["Identifier", "Node", "Type"]);

    let types_source = "import { } from \"std/types\"";
    let mut server = open(types_source);
    let labels = completion_labels(&mut server, types_source, 8);
    assert_contains(&labels, &["Optional"]);

    let module_source = "import { Node } from \"std/";
    let mut server = open(module_source);
    let labels = completion_labels(&mut server, module_source, module_source.len());
    assert_contains(&labels, &["std/ast", "std/types", "std/async"]);
}

#[test]
fn completes_local_variables_and_parameters() {
    let local_source = concat!(
        "function visit(node: Identifier) {\n",
        "  const local = node;\n",
        "}\n",
        "const copy = visit;"
    );
    let mut server = open(local_source);
    let labels = completion_labels(&mut server, local_source, local_source.len());
    assert_contains(&labels, &["visit"]);
}

#[test]
fn hover_in_value_position_shows_the_namespace_declaration() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id = Identifier.create(\"test\");"
    );
    let offset = source.rfind("Identifier").unwrap();
    let mut server = open(source);
    let hover = hover_text(&mut server, source, offset);
    assert!(hover.contains("namespace Identifier"), "{hover}");
    assert!(!hover.contains("standard type and value export"), "{hover}");
    assert!(!hover.contains("standard type export"), "{hover}");
    assert!(!hover.contains("standard value export"), "{hover}");
}

#[test]
fn hover_in_type_position_shows_the_interface_declaration() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "type Alias = Identifier;"
    );
    let offset = source.rfind("Identifier").unwrap();
    let mut server = open(source);
    let hover = hover_text(&mut server, source, offset);
    assert!(hover.contains("interface Identifier"), "{hover}");
    assert!(!hover.contains("standard type and value export"), "{hover}");
}

#[test]
fn hover_at_the_import_site_shows_the_merged_declarations() {
    let source = "import { Identifier } from \"std/ast\";";
    let offset = source.find("Identifier").unwrap();
    let mut server = open(source);
    let hover = hover_text(&mut server, source, offset);
    assert!(hover.contains("(alias) interface Identifier"), "{hover}");
    assert!(hover.contains("(alias) namespace Identifier"), "{hover}");
    assert_eq!(
        hover
            .matches("Expression node referencing a source-level identifier.")
            .count(),
        1,
        "{hover}"
    );
}

#[test]
fn hover_for_type_computation_shows_an_inferred_return_bound() {
    let source = concat!(
        "type Hello {\n",
        "  return String\n",
        "}\n",
        "type Branch {\n",
        "  if (true) {\n",
        "    return String\n",
        "  } else {\n",
        "    return Int\n",
        "  }\n",
        "}\n",
        "type Explicit: Error {\n",
        "  return Error\n",
        "}\n",
    );
    let mut server = open(source);

    let hello_hover = hover_text(
        &mut server,
        source,
        source.find("Hello").expect("Hello declaration"),
    );
    assert!(
        hello_hover.contains("type Hello: String { ... }"),
        "{hello_hover}"
    );

    let branch_hover = hover_text(
        &mut server,
        source,
        source.find("Branch").expect("Branch declaration"),
    );
    assert!(
        branch_hover.contains("type Branch: String | Int { ... }"),
        "{branch_hover}"
    );

    let explicit_hover = hover_text(
        &mut server,
        source,
        source.find("Explicit").expect("Explicit declaration"),
    );
    assert!(
        explicit_hover.contains("type Explicit: Error { ... }"),
        "{explicit_hover}"
    );
}

#[test]
fn hover_for_a_namespace_member_shows_the_function_signature() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id = Identifier.create(\"test\");"
    );
    let offset = source.find("create").unwrap();
    let mut server = open(source);
    let hover = hover_text(&mut server, source, offset);
    assert!(
        hover.contains("function Identifier.create(name: String, unique?: Boolean): Identifier"),
        "{hover}"
    );
    assert_eq!(
        hover.matches("Creates an identifier node.").count(),
        1,
        "{hover}"
    );
}

#[test]
fn definition_follows_the_value_and_type_position() {
    let value_source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id = Identifier.create(\"test\");"
    );
    let value_offset = value_source.rfind("Identifier").unwrap();
    let mut server = open(value_source);
    let definition = request(
        &mut server,
        "textDocument/definition",
        value_source,
        value_offset,
    );
    let value_line = definition
        .pointer("/result/range/start/line")
        .and_then(Value::as_u64)
        .expect("value definition line");

    let type_source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "type Alias = Identifier;"
    );
    let type_offset = type_source.rfind("Identifier").unwrap();
    let mut server = open(type_source);
    let definition = request(
        &mut server,
        "textDocument/definition",
        type_source,
        type_offset,
    );
    let type_line = definition
        .pointer("/result/range/start/line")
        .and_then(Value::as_u64)
        .expect("type definition line");

    assert_ne!(value_line, type_line);
    assert!(value_line > type_line);
}

#[test]
fn definition_for_this_targets_the_enclosing_class_or_interface() {
    let class_source = concat!(
        "class Box {\n",
        "  value: Int;\n",
        "  read(): Int {\n",
        "    return this.value;\n",
        "  }\n",
        "}\n",
    );
    let this_offset = class_source.find("this").expect("class this");
    let mut server = open(class_source);
    let definition = request(
        &mut server,
        "textDocument/definition",
        class_source,
        this_offset,
    );
    assert_eq!(
        definition.pointer("/result/uri").and_then(Value::as_str),
        Some(URI)
    );
    assert_eq!(
        definition.pointer("/result/range/start"),
        Some(&json!({ "line": 0, "character": 6 }))
    );
    assert_eq!(
        definition.pointer("/result/range/end"),
        Some(&json!({ "line": 0, "character": 9 }))
    );

    let member_offset = class_source
        .find("this.value")
        .map(|offset| offset + "this.".len())
        .expect("class member");
    let member_definition = request(
        &mut server,
        "textDocument/definition",
        class_source,
        member_offset,
    );
    assert_eq!(
        member_definition.pointer("/result/range/start"),
        Some(&json!({ "line": 1, "character": 2 }))
    );

    let interface_source = concat!(
        "interface Contract {\n",
        "  read(): Contract {\n",
        "    return this;\n",
        "  }\n",
        "}\n",
    );
    let this_offset = interface_source.find("this").expect("interface this");
    let mut server = open(interface_source);
    let definition = request(
        &mut server,
        "textDocument/definition",
        interface_source,
        this_offset,
    );
    assert_eq!(
        definition.pointer("/result/range/start"),
        Some(&json!({ "line": 0, "character": 10 }))
    );
    assert_eq!(
        definition.pointer("/result/range/end"),
        Some(&json!({ "line": 0, "character": 18 }))
    );
}

#[test]
fn prelude_static_members_complete_for_int_float_regexp_and_string() {
    let int_namespace_members = tsp_lsp::stdlib_files::file("std")
        .expect("std file")
        .namespace_members("Int");
    assert!(
        int_namespace_members
            .iter()
            .any(|member| member.name == "Int8"),
        "{int_namespace_members:?}"
    );
    for (name, expected) in [
        (
            "Int",
            &[
                "Int8",
                "Int16",
                "Int32",
                "UInt8",
                "UInt16",
                "UInt32",
                "UInt64",
                "getMinValue",
                "getMaxValue",
                "parse",
            ][..],
        ),
        (
            "Float",
            &[
                "Float32",
                "getEpsilon",
                "getMinValue",
                "getMaxValue",
                "getNaN",
                "getPositiveInfinity",
                "getNegativeInfinity",
                "parse",
            ][..],
        ),
        ("RegExp", &["parse", "escape", "Match"][..]),
        ("String", &["fromCharCode", "fromCodePoint", "raw"][..]),
    ] {
        let source = format!("const value = {name}.");
        let mut server = open(&source);
        let labels = completion_labels(&mut server, &source, source.len());
        assert_contains(&labels, expected);
    }
}

#[test]
fn prelude_instance_members_complete_for_int_and_float() {
    let int_source = "const value: Int = 1\nvalue.";
    let mut int_server = open(int_source);
    let int_labels = completion_labels(&mut int_server, int_source, int_source.len());
    assert_contains(
        &int_labels,
        &[
            "toString", "toFloat", "toInt8", "toInt16", "toInt32", "toUInt8", "toUInt16",
            "toUInt32", "toUInt64",
        ],
    );

    let float_source = "const value: Float = 1.25\nvalue.";
    let mut float_server = open(float_source);
    let float_labels = completion_labels(&mut float_server, float_source, float_source.len());
    assert_contains(
        &float_labels,
        &[
            "isFinite",
            "isNaN",
            "isInteger",
            "toString",
            "toInt",
            "toFloat32",
        ],
    );
}

#[test]
fn prelude_member_hover_uses_tsp_signatures_and_definitions() {
    let source = concat!(
        "const integer: Int = 1\n",
        "const floating: Float = 1.25\n",
        "integer.toFloat()\n",
        "floating.isNaN()\n",
        "Int.parse(\"10\")\n",
        "Float.getNaN()\n",
        "RegExp.escape(\".\")\n",
        "let matched: RegExp.Match\n",
        "let fixed: Int.Int8\n",
        "let narrow: Float.Float32\n",
    );
    let mut server = open(source);

    for (marker, signature) in [
        ("toFloat", "toFloat(): Float"),
        ("isNaN", "isNaN(): Boolean"),
        (
            "Int.parse",
            "static parse(text: String, radix?: Int): Promise<Int, Error>",
        ),
        ("Float.getNaN", "static getNaN(): Float"),
        ("RegExp.escape", "static escape(text: String): String"),
    ] {
        let start = source.find(marker).expect("hover marker");
        let offset = start + marker.rfind('.').map_or(0, |index| index + 1);
        let hover = hover_text(&mut server, source, offset);
        assert!(hover.starts_with("```tsp\n"), "{marker}: {hover}");
        assert!(hover.contains(signature), "{marker}: {hover}");
        assert!(
            !hover.contains("standard type and value export"),
            "{marker}: {hover}"
        );
        assert_definition_in_std(&mut server, source, marker);
    }

    assert_definition_in_std(&mut server, source, "Int.Int8");
    assert_definition_in_std(&mut server, source, "Float.Float32");
    assert_definition_in_std(&mut server, source, "RegExp.Match");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repository root")
        .to_path_buf()
}

fn completion_duration(server: &mut Server, source: &str, offset: usize) -> Duration {
    let start = Instant::now();
    let _ = completion_labels(server, source, offset);
    start.elapsed()
}

#[test]
fn completion_performance_stays_within_the_millisecond_budget() {
    let root = repo_root();
    let test_path = root.join("crates/tsp-core/examples/test.tsp");
    let ast_path = root.join("stdlib/std/ast.d.tsp");
    let test_source = fs::read_to_string(&test_path).expect("read examples/test.tsp");
    let ast_source = fs::read_to_string(&ast_path).expect("read ast.d.tsp");

    for source in [&test_source, &ast_source] {
        let member_source = format!(
            "{source}\ninterface Probe {{ getName(): String }}\n\
             function probe(node: Probe): void {{}}\nconst value = node."
        );
        let mut server = open(&member_source);
        let member = completion_duration(&mut server, &member_source, member_source.len());
        assert!(
            member < Duration::from_millis(500),
            "member completion took {member:?}"
        );

        let top_level_source = format!("{source}\n");
        let mut server = open(&top_level_source);
        let top_level = completion_duration(&mut server, &top_level_source, top_level_source.len());
        assert!(
            top_level < Duration::from_millis(500),
            "top level completion took {top_level:?}"
        );

        let import_source = String::from("import { Node } from \"std/");
        let mut server = open(&import_source);
        let import = completion_duration(&mut server, &import_source, import_source.len());
        assert!(
            import < Duration::from_millis(500),
            "import completion took {import:?}"
        );
    }
}

#[test]
fn fallback_prelude_completion_survives_other_incomplete_member_lines() {
    let source = concat!(
        "const integer: Int = 1\n",
        "const floating: Float = 1.25\n",
        "const expression: RegExp = null as RegExp\n",
        "Int.\n",
        "Float.\n",
        "RegExp.\n",
    );
    let offset = source.find("Float.").unwrap() + "Float.".len();
    let labels = analysis::prelude_member_completions(source, offset)
        .unwrap()
        .into_iter()
        .map(|completion| completion.label)
        .collect::<Vec<_>>();
    assert!(
        labels.iter().any(|label| label == "getEpsilon"),
        "{labels:?}"
    );
}

#[test]
fn module_specifiers_hover_define_and_have_document_links() {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-module-hover-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create module test directory");
    let main_path = directory.join("main.tsp");
    let doc_path = directory.join("doc.tsp");
    let plain_path = directory.join("plain.tsp");
    let main_uri = format!("file://{}", main_path.to_string_lossy());
    let doc_uri = format!("file://{}", doc_path.to_string_lossy());
    let plain_uri = format!("file://{}", plain_path.to_string_lossy());
    let source = concat!(
        "import \"std/process\";\n",
        "import \"std\";\n",
        "import { value } from \"./doc\";\n",
        "import { plain } from \"./plain\";\n",
    );
    let doc_source = "/**\n * Local module documentation.\n */\n\nexport const value = 1;\n";
    let plain_source = "// ordinary module comment\nexport const plain = 1;\n";
    fs::write(&main_path, source).expect("write main module");
    fs::write(&doc_path, doc_source).expect("write documented module");
    fs::write(&plain_path, plain_source).expect("write ordinary-comment module");

    let mut server = open_at(&main_uri, source);
    open_existing(&mut server, &doc_uri, doc_source);
    open_existing(&mut server, &plain_uri, plain_source);

    for (specifier, expected_uri) in [
        ("std/process", "/std/process.d.tsp"),
        ("std", "/std/index.d.tsp"),
    ] {
        let offset = source
            .find(&format!("\"{specifier}\""))
            .map(|offset| offset + 1)
            .expect("standard module specifier");
        let hover = request_at(&mut server, &main_uri, "textDocument/hover", source, offset);
        let hover_text = hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .expect("standard module hover");
        assert!(hover_text.starts_with(&format!("```tsp\nmodule \"{specifier}\"\n```")));
        let definition = request_at(
            &mut server,
            &main_uri,
            "textDocument/definition",
            source,
            offset,
        );
        let uri = definition
            .pointer("/result/uri")
            .and_then(Value::as_str)
            .expect("standard module definition");
        assert!(uri.ends_with(expected_uri), "{definition}");
    }

    for (specifier, expected_uri, expected_doc) in [
        (
            "./doc",
            doc_uri.as_str(),
            Some("Local module documentation."),
        ),
        ("./plain", plain_uri.as_str(), None),
    ] {
        let offset = source.find(specifier).expect("local module specifier");
        let hover = request_at(&mut server, &main_uri, "textDocument/hover", source, offset);
        let hover_text = hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .expect("local module hover");
        assert!(hover_text.starts_with(&format!("```tsp\nmodule \"{specifier}\"\n```")));
        if let Some(expected_doc) = expected_doc {
            assert!(hover_text.contains(expected_doc), "{hover_text}");
        } else {
            assert!(
                !hover_text.contains("ordinary module comment"),
                "{hover_text}"
            );
        }
        let definition = request_at(
            &mut server,
            &main_uri,
            "textDocument/definition",
            source,
            offset,
        );
        assert_eq!(
            definition.pointer("/result/uri").and_then(Value::as_str),
            Some(expected_uri)
        );
    }

    let links = request_at(
        &mut server,
        &main_uri,
        "textDocument/documentLink",
        source,
        0,
    );
    let link_array = links
        .pointer("/result")
        .and_then(Value::as_array)
        .expect("document links");
    assert_eq!(link_array.len(), 4, "{links:?}");
    let targets: Vec<&str> = link_array
        .iter()
        .filter_map(|link| link["target"].as_str())
        .collect();
    assert!(
        targets
            .iter()
            .any(|target| target.ends_with("std/process.d.tsp")),
        "{targets:?}"
    );
    assert!(
        targets
            .iter()
            .any(|target| target.ends_with("std/index.d.tsp")),
        "{targets:?}"
    );
    assert!(targets.contains(&doc_uri.as_str()), "{targets:?}");
    assert!(targets.contains(&plain_uri.as_str()), "{targets:?}");
    fs::remove_dir_all(directory).expect("remove module test directory");
}

#[test]
fn unused_imports_report_hints_for_only_unread_bindings() {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-unused-imports-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create unused import test directory");
    let dependency_path = directory.join("dependency.tsp");
    let main_path = directory.join("main.tsp");
    let dependency_uri = format!("file://{}", dependency_path.to_string_lossy());
    let main_uri = format!("file://{}", main_path.to_string_lossy());
    let dependency = concat!(
        "export const UsedValue = 1;\n",
        "export interface UsedType {}\n",
        "export const UnusedValue = 2;\n",
    );
    let source = concat!(
        "import { UsedValue } from \"./dependency\";\n",
        "import type { UsedType } from \"./dependency\";\n",
        "import { UnusedValue } from \"./dependency\";\n",
        "const value = UsedValue;\n",
        "type Alias = UsedType;\n",
        "export { UsedValue };\n",
    );
    fs::write(&dependency_path, dependency).expect("write dependency");
    fs::write(&main_path, source).expect("write main");
    let mut server = open_at(&main_uri, source);
    open_existing(&mut server, &dependency_uri, dependency);
    let opened = open_existing(&mut server, &main_uri, source);
    let diagnostics = opened
        .iter()
        .find(|message| {
            message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
                && message.pointer("/params/uri") == Some(&json!(main_uri))
        })
        .and_then(|message| message.pointer("/params/diagnostics"))
        .and_then(Value::as_array)
        .expect("unused import diagnostics");
    let unused = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.get("code") == Some(&json!("unused-import")))
        .collect::<Vec<_>>();
    assert_eq!(unused.len(), 1, "{diagnostics:?}");
    assert_eq!(unused[0]["severity"], 4);
    assert_eq!(unused[0]["tags"], json!([1]));
    assert_eq!(
        unused[0]["message"],
        "`UnusedValue` is declared but its value is never read"
    );
    fs::remove_dir_all(directory).expect("remove unused import test directory");
}

#[test]
fn inactive_target_spans_report_hints_for_platform_and_architecture() {
    let source = concat!(
        "import { Architecture, ArchitectureTarget, Platform, PlatformTarget } from \"std\";\n",
        "@Platform(PlatformTarget.Windows)\n",
        "export function windowsOnly() {}\n",
        "@Architecture(ArchitectureTarget.ARM64)\n",
        "export function armOnly() {}\n",
        "@Platform(PlatformTarget.MacOS)\n",
        "export function macOnly() {}\n",
        "@Architecture(ArchitectureTarget.X64)\n",
        "export function x64Only() {}\n",
    );
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "initializationOptions": {
                "platform": "macos",
                "architecture": "x64",
                "evaluation": "runtime"
            }
        }
    }));
    let opened = server.handle_message(json!({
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
    let diagnostics = opened
        .iter()
        .find(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .and_then(|message| message.pointer("/params/diagnostics"))
        .and_then(Value::as_array)
        .expect("inactive target diagnostics");
    let inactive = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.get("code") == Some(&json!("inactive-target")))
        .collect::<Vec<_>>();
    assert_eq!(inactive.len(), 2, "{diagnostics:?}");
    for diagnostic in inactive {
        assert_eq!(diagnostic["severity"], 4);
        assert_eq!(diagnostic["tags"], json!([1]));
        assert!(diagnostic["message"]
            .as_str()
            .is_some_and(|message| message.contains("macos/x64")));
    }
    let inactive_lines = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.get("code") == Some(&json!("inactive-target")))
        .filter_map(|diagnostic| {
            diagnostic
                .pointer("/range/start/line")
                .and_then(Value::as_u64)
        })
        .collect::<Vec<_>>();
    assert_eq!(inactive_lines, [1, 3], "{diagnostics:?}");
}

#[test]
fn member_completion_uses_inferred_function_return_type() {
    let source = concat!(
        "class Box { count: Number = 0 }\n",
        "function choose(flag: Boolean) {\n",
        "  if (flag) { return new Box() }\n",
        "  return new Box()\n",
        "}\n",
        "const count = choose(true).count\n",
    );
    let offset = source.find("choose(true).").expect("member access") + "choose(true).".len();
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, offset);
    assert_contains(&labels, &["count"]);

    let incomplete = concat!(
        "class Box { count: Number = 0 }\n",
        "function choose(flag: Boolean) {\n",
        "  if (flag) { return new Box() }\n",
        "  return new Box()\n",
        "}\n",
        "const value = choose(true).\n",
    );
    let mut server = open(incomplete);
    let labels = completion_labels(&mut server, incomplete, incomplete.len() - 1);
    assert_contains(&labels, &["count"]);
}

#[test]
fn hover_shows_keyword_documentation() {
    let source = "function choose(flag: Boolean): void {}\n";
    let mut server = open(source);
    let text = hover_text(
        &mut server,
        source,
        source.find("function").expect("keyword"),
    );
    assert!(
        text.contains("声明函数"),
        "unexpected keyword hover: {text}"
    );
    let class_source = "class Box {}\n";
    let mut server = open(class_source);
    let text = hover_text(&mut server, class_source, 0);
    assert!(
        text.contains("声明具有构造器"),
        "unexpected keyword hover: {text}"
    );
}

#[test]
fn workspace_symbol_completion_includes_auto_import_edit() {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-auto-import-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create auto import test directory");
    let source_path = directory.join("workspace-symbol-source.tsp");
    let main_path = directory.join("editor-assistance.tsp");
    let source_uri = format!("file://{}", source_path.to_string_lossy());
    let main_uri = format!("file://{}", main_path.to_string_lossy());
    let source = "/** Returns the **workspace** marker. */\nexport function CrossFileWorkspaceSymbol(): String {\n  return \"workspace-symbol\";\n}\n";
    let main = "const marker = CrossFileWorkspaceSymbol()\n";
    fs::write(&source_path, source).expect("write source");
    fs::write(&main_path, main).expect("write main");
    let mut server = open_at(&main_uri, main);
    open_existing(&mut server, &source_uri, source);
    let offset =
        main.find("CrossFileWorkspaceSymbol").expect("name") + "CrossFileWorkspaceSymbol".len();
    let response = request_at(
        &mut server,
        &main_uri,
        "textDocument/completion",
        main,
        offset,
    );
    let items = response
        .pointer("/result/items")
        .and_then(Value::as_array)
        .expect("completion items");
    let item = items
        .iter()
        .find(|item| item.get("label") == Some(&json!("CrossFileWorkspaceSymbol")))
        .unwrap_or_else(|| panic!("missing workspace symbol completion: {items:?}"));
    assert!(
        item.pointer("/detail")
            .and_then(Value::as_str)
            .is_some_and(|detail| detail.contains("Auto import from")),
        "unexpected detail: {item:?}"
    );
    let edits = item
        .get("additionalTextEdits")
        .and_then(Value::as_array)
        .expect("additional text edits");
    assert_eq!(edits.len(), 1);
    let new_text = edits[0]["newText"].as_str().expect("new text");
    assert!(
        new_text.contains("workspace-symbol-source"),
        "unexpected import edit: {new_text}"
    );
    assert!(
        new_text.contains("import { CrossFileWorkspaceSymbol }"),
        "unexpected import edit: {new_text}"
    );
    assert_eq!(edits[0]["range"]["start"]["line"], 0);
    assert_eq!(edits[0]["range"]["start"]["character"], 0);

    let prefix_offset = main.find("CrossFile").expect("prefix") + "CrossFile".len();
    let response = request_at(
        &mut server,
        &main_uri,
        "textDocument/completion",
        main,
        prefix_offset,
    );
    let items = response
        .pointer("/result/items")
        .and_then(Value::as_array)
        .expect("completion items");
    assert!(
        items
            .iter()
            .any(|item| item.get("label") == Some(&json!("CrossFileWorkspaceSymbol"))),
        "prefix completion should include workspace symbol: {items:?}"
    );
    fs::remove_dir_all(&directory).expect("remove auto import test directory");
}

#[test]
fn hover_shows_workspace_declaration_doc_comment() {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-doc-hover-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create doc hover test directory");
    let source_path = directory.join("workspace-symbol-source.tsp");
    let main_path = directory.join("main.tsp");
    let source_uri = format!("file://{}", source_path.to_string_lossy());
    let main_uri = format!("file://{}", main_path.to_string_lossy());
    let source = "/** Returns the **workspace** marker. */\nexport function CrossFileWorkspaceSymbol(): String {\n  return \"workspace-symbol\";\n}\n";
    let main = "import { CrossFileWorkspaceSymbol } from \"./workspace-symbol-source\"\nconst marker = CrossFileWorkspaceSymbol()\n";
    fs::write(&source_path, source).expect("write source");
    fs::write(&main_path, main).expect("write main");
    let mut server = open_at(&main_uri, main);
    open_existing(&mut server, &source_uri, source);
    let offset = main.find("CrossFileWorkspaceSymbol()").expect("usage");
    let response = request_at(&mut server, &main_uri, "textDocument/hover", main, offset);
    let text = response
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        text.contains("**workspace**"),
        "hover should include declaration doc comment: {text}"
    );
    fs::remove_dir_all(&directory).expect("remove doc hover test directory");
}
