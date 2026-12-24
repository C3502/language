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

fn open_at_with_locale(uri: &str, source: &str, locale: Option<&str>) -> Server {
    let mut server = Server::new();
    let mut params = json!({
        "capabilities": {
            "textDocument": {
                "definition": {
                    "linkSupport": false
                }
            }
        }
    });
    if let Some(locale) = locale {
        params["locale"] = json!(locale);
    }
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": params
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

fn assert_std_export_definition(
    server: &mut Server,
    source: &str,
    marker: &str,
    module: &str,
    export: &str,
) {
    let offset = source.find(marker).expect("definition marker");
    let definition = request(server, "textDocument/definition", source, offset);
    let expected_uri = stdlib_files::file_uri(module).expect("standard-library URI");
    assert_eq!(
        definition.pointer("/result/uri").and_then(Value::as_str),
        Some(expected_uri.as_str()),
        "unexpected definition URI for {marker}: {definition}"
    );
    let file = stdlib_files::file(module).expect("standard-library file");
    let span = file
        .declaration_span(export)
        .expect("standard-library export span");
    let expected_range = stdlib_files::range_json(module, span).expect("standard-library range");
    assert_eq!(
        definition.pointer("/result/range"),
        Some(&expected_range),
        "unexpected definition range for {marker}: {definition}"
    );
}

fn assert_std_namespace_member_definition(
    server: &mut Server,
    source: &str,
    marker: &str,
    module: &str,
    namespace: &str,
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
        .namespace_member(namespace, member)
        .expect("standard-library namespace member span")
        .span;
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
        &format!("{collection_imports}let arr: Array<Int> = Array.from([1])\narr."),
        "arr.",
        &[
            "at",
            "clone",
            "concat",
            "copyWithin",
            "entries",
            "every",
            "fill",
            "filter",
            "findFirst",
            "findFirstIndex",
            "findLast",
            "findLastIndex",
            "firstIndexOf",
            "flat",
            "flatMap",
            "forEach",
            "get",
            "includes",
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
            "clone",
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
            "clone",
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
        &format!("{collection_imports}let roArr: ReadonlyArray<Int> = Array.from([1])\nroArr."),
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
            "{collection_imports}let iterator: Iterator<Int> = Array.from([1]).iterator()\niterator."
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
            "Executor",
            "FinallyHandler",
            "Handler",
            "Reject",
            "Resolve",
            "SettledResult",
            "WithResolvers",
            "all",
            "any",
            "race",
            "reject",
            "resolve",
            "withResolvers",
        ],
    );
    let promise_source = "import { Promise } from \"std/async\"\nPromise.";
    let mut server = open(promise_source);
    let promise_labels = completion_labels(&mut server, promise_source, promise_source.len());
    assert_missing(
        &promise_labels,
        &[
            "allSettled",
            "try",
            "PromiseSettledResult",
            "PromiseCallback",
            "PromiseWithResolvers",
            "PromiseFinallyHandler",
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
        "let arr: Array<Int> = Array.from([1])\n",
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
        "Promise.reject\n",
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
        ("Promise.all", "all<T, R = void>("),
        (
            "Promise.reject",
            "reject<T = never, E extends Error = never>(reason: E): Promise<T, E>",
        ),
        (
            "Promise.withResolvers",
            "withResolvers<T = unknown, E extends Error = never>(): Promise.WithResolvers<T, E>",
        ),
        ("promise.then", "then<U, V>("),
        (
            "promise.catch",
            "catch<U>(onRejected: Promise.Handler<E, U>): Promise<T | Awaited<U>, AwaitedError<U>>",
        ),
        (
            "promise.finally",
            "finally<U = never>(onFinally?: Promise.FinallyHandler<U>): Promise<T, E | AwaitedError<U>>",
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
        ("Promise.reject", "std/async", "Promise", "reject"),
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
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\narr.flat(",
            "arr.flat(",
            2usize,
            "Array.flat",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\narr.reduce(",
            "arr.reduce(",
            2usize,
            "Array.reduce",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\narr.reduceRight(",
            "arr.reduceRight(",
            2usize,
            "Array.reduceRight",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\narr.splice(",
            "arr.splice(",
            2usize,
            "Array.splice",
        ),
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\narr.toSpliced(",
            "arr.toSpliced(",
            2usize,
            "Array.toSpliced",
        ),
        (
            "import { Map } from \"std/collections\"\nMap.groupBy(",
            "Map.groupBy(",
            1usize,
            "Map.groupBy",
        ),
        (
            "import { Promise } from \"std/async\"\nlet promise: Promise<Int> = Promise.resolve(1)\npromise.then(",
            "promise.then(",
            3usize,
            "Promise.then",
        ),
        (
            "import { Promise } from \"std/async\"\nlet promise: Promise<Int> = Promise.resolve(1)\npromise.catch(",
            "promise.catch(",
            1usize,
            "Promise.catch",
        ),
        (
            "import { Promise } from \"std/async\"\nlet promise: Promise<Int> = Promise.resolve(1)\npromise.finally(",
            "promise.finally(",
            1usize,
            "Promise.finally",
        ),
        (
            "import { Promise } from \"std/async\"\nPromise.withResolvers(",
            "Promise.withResolvers(",
            1usize,
            "Promise.withResolvers",
        ),
        (
            "import { Timer } from \"std/async\"\nTimer.sleep(",
            "Timer.sleep(",
            2usize,
            "Timer.sleep",
        ),
        (
            "import { Timer } from \"std/async\"\nTimer.timeout(",
            "Timer.timeout(",
            2usize,
            "Timer.timeout",
        ),
        (
            "import { Timer } from \"std/async\"\nTimer.interval(",
            "Timer.interval(",
            2usize,
            "Timer.interval",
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
fn std_async_1_15_7_exports_namespaces_members_and_overloads() {
    let import_source = "import {  } from \"std/async\"";
    let mut server = open(import_source);
    let labels = completion_labels(&mut server, import_source, 9);
    let mut sorted = labels.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        [
            "AbortController",
            "AbortSignal",
            "Promise",
            "SettleMode",
            "Timer"
        ]
    );
    assert_missing(
        &labels,
        &[
            "setTimeout",
            "clearTimeout",
            "setInterval",
            "clearInterval",
            "PromiseSettledResult",
            "PromiseCallback",
            "PromiseWithResolvers",
            "PromiseFinallyHandler",
            "TimerCallback",
        ],
    );

    let promise_value_source = "import { Promise } from \"std/async\"\nPromise.";
    let mut server = open(promise_value_source);
    let labels = completion_labels(
        &mut server,
        promise_value_source,
        promise_value_source.len(),
    );
    assert_contains(
        &labels,
        &[
            "Executor",
            "FinallyHandler",
            "Handler",
            "Reject",
            "Resolve",
            "SettledResult",
            "WithResolvers",
            "all",
            "any",
            "race",
            "reject",
            "resolve",
            "withResolvers",
        ],
    );
    assert_missing(
        &labels,
        &[
            "allSettled",
            "try",
            "PromiseSettledResult",
            "PromiseWithResolvers",
            "PromiseFinallyHandler",
            "PromiseCallback",
        ],
    );

    let promise_type_source = "import { Promise } from \"std/async\"\ntype Alias = Promise.";
    let mut server = open(promise_type_source);
    let labels = completion_labels(&mut server, promise_type_source, promise_type_source.len());
    assert_contains(
        &labels,
        &[
            "Executor",
            "FinallyHandler",
            "Handler",
            "Reject",
            "Resolve",
            "SettledResult",
            "WithResolvers",
        ],
    );
    assert_missing(&labels, &["all", "resolve", "withResolvers"]);

    for (member, expected, unexpected) in [
        (
            "Promise.SettledResult.",
            &["Fulfilled", "Rejected"][..],
            &[][..],
        ),
        ("SettleMode.", &["AllSettled", "FailFast"][..], &[][..]),
        (
            "AbortSignal.",
            &["Listener", "abort", "any", "timeout"][..],
            &[][..],
        ),
        (
            "Timer.",
            &["Callback", "interval", "sleep", "timeout"][..],
            &[][..],
        ),
    ] {
        let source = format!(
            "import {{ Promise, SettleMode, AbortSignal, Timer }} from \"std/async\"\n{member}"
        );
        let mut server = open(&source);
        let labels = completion_labels(&mut server, &source, source.len());
        assert_contains(&labels, expected);
        assert_missing(&labels, unexpected);
    }

    for (prefix, expected_type) in [("AbortSignal.", "Listener"), ("Timer.", "Callback")] {
        let source =
            format!("import {{ AbortSignal, Timer }} from \"std/async\"\ntype Alias = {prefix}");
        let mut server = open(&source);
        let labels = completion_labels(&mut server, &source, source.len());
        assert_contains(&labels, &[expected_type]);
        assert_missing(&labels, &["abort", "any", "timeout", "interval", "sleep"]);
    }

    for (source, marker, expected) in [
        (
            "import { Promise } from \"std/async\"\nconst w = Promise.withResolvers<Int>()\nw.",
            "w.",
            &["promise", "resolve", "reject"][..],
        ),
        (
            "import { Promise } from \"std/async\"\nconst p = Promise.resolve(1)\np.",
            "p.",
            &["catch", "finally", "then"][..],
        ),
    ] {
        let mut server = open(source);
        let labels = completion_labels(
            &mut server,
            source,
            source.find(marker).unwrap() + marker.len(),
        );
        assert_contains(&labels, expected);
    }

    let hover_source = concat!(
        "import { Promise, SettleMode, AbortSignal, Timer } from \"std/async\"\n",
        "Promise.SettledResult.Fulfilled\n",
        "Promise.SettledResult.Rejected\n",
        "SettleMode.AllSettled\n",
        "AbortSignal.timeout\n",
        "Timer.sleep\n",
        "Timer.timeout\n",
        "Timer.interval\n",
        "Promise.Handler\n",
        "Promise.WithResolvers\n",
    );
    let mut server = open(hover_source);
    for (marker, expected) in [
        (
            "Promise.SettledResult.Fulfilled",
            "standard enum member `Promise.SettledResult.Fulfilled(value: T)`",
        ),
        (
            "Promise.SettledResult.Rejected",
            "standard enum member `Promise.SettledResult.Rejected(reason: E)`",
        ),
        (
            "SettleMode.AllSettled",
            "standard enum member `SettleMode.AllSettled = 1`",
        ),
        (
            "AbortSignal.timeout",
            "static timeout(milliseconds: Int): AbortSignal",
        ),
        (
            "Timer.sleep",
            "static sleep(milliseconds: Int): Promise<void, never>",
        ),
        (
            "Timer.timeout",
            "static timeout(milliseconds: Int, callback: Timer.Callback): Timer",
        ),
        (
            "Timer.interval",
            "static interval(\n    milliseconds: Int,\n  ): Iterable<Int, void, Promise<IteratorResult<Int, void>, never>>",
        ),
    ] {
        let offset = hover_source.find(marker).unwrap()
            + marker.rfind('.').unwrap()
            + 1;
        let hover = hover_text(&mut server, hover_source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }

    for (marker, owner, member) in [
        (
            "Promise.SettledResult.Fulfilled",
            "Promise.SettledResult",
            "Fulfilled",
        ),
        (
            "Promise.SettledResult.Rejected",
            "Promise.SettledResult",
            "Rejected",
        ),
        ("SettleMode.AllSettled", "SettleMode", "AllSettled"),
        ("AbortSignal.timeout", "AbortSignal", "timeout"),
        ("Timer.sleep", "Timer", "sleep"),
        ("Timer.timeout", "Timer", "timeout"),
        ("Timer.interval", "Timer", "interval"),
    ] {
        assert_std_member_definition(
            &mut server,
            hover_source,
            marker,
            "std/async",
            owner,
            member,
        );
    }
    for (marker, definition_marker) in [
        ("Promise.Handler", "export interface Handler<Value, Result>"),
        (
            "Promise.WithResolvers",
            "export interface WithResolvers<T, E extends Error = never>",
        ),
    ] {
        let offset = hover_source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
        let definition = request(&mut server, "textDocument/definition", hover_source, offset);
        let uri = definition
            .pointer("/result/uri")
            .and_then(Value::as_str)
            .expect("definition URI");
        assert!(
            uri.ends_with("/std/async.d.tsp"),
            "unexpected definition URI for {marker}: {definition}"
        );
        let std_file = stdlib_files::file("std/async").expect("standard-library file");
        let name_start = std_file
            .source
            .find(definition_marker)
            .expect("definition marker in std/async")
            + "export interface ".len();
        let expected_range = stdlib_files::range_json(
            "std/async",
            tsp::Span {
                start: name_start,
                end: name_start + marker.rsplit('.').next().unwrap().len(),
            },
        )
        .expect("standard-library range");
        assert_eq!(
            definition.pointer("/result/range"),
            Some(&expected_range),
            "unexpected definition range for {marker}: {definition}"
        );
    }

    let namespace_type_source = concat!(
        "import { Promise, SettleMode, AbortSignal, Timer } from \"std/async\"\n",
        "type A = Promise.Handler\n",
        "type B = Promise.WithResolvers\n",
        "type C = Promise.SettledResult\n",
        "type D = AbortSignal.Listener\n",
        "type E = Timer.Callback\n",
        "const failFast = SettleMode.FailFast\n",
    );
    let mut server = open(namespace_type_source);
    for (marker, expected) in [
        (
            "Promise.Handler",
            "interface Promise.Handler<Value, Result>",
        ),
        (
            "Promise.WithResolvers",
            "interface Promise.WithResolvers<T, E extends Error = never>",
        ),
        (
            "Promise.SettledResult",
            "enum Promise.SettledResult<T, E extends Error = never>",
        ),
        ("AbortSignal.Listener", "interface AbortSignal.Listener"),
        ("Timer.Callback", "interface Timer.Callback"),
        (
            "SettleMode.FailFast",
            "standard enum member `SettleMode.FailFast = 0`",
        ),
    ] {
        let offset = namespace_type_source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
        let hover = hover_text(&mut server, namespace_type_source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
        let definition = request(
            &mut server,
            "textDocument/definition",
            namespace_type_source,
            offset,
        );
        assert!(
            definition
                .pointer("/result/uri")
                .and_then(Value::as_str)
                .is_some_and(|uri| uri.ends_with("/std/async.d.tsp")),
            "{marker} definition: {definition}"
        );
    }

    let controller_source = concat!(
        "import { AbortController } from \"std/async\"\n",
        "const controller = new AbortController()\n",
        "controller.abort()\n",
    );
    let mut server = open(controller_source);
    let labels = completion_labels(
        &mut server,
        controller_source,
        controller_source.find("controller.").unwrap() + "controller.".len(),
    );
    assert_contains(&labels, &["abort", "dispose", "signal"]);
    assert_std_member_definition(
        &mut server,
        controller_source,
        "controller.abort",
        "std/async",
        "AbortController",
        "abort",
    );

    for (call, expected_prefix) in [
        ("Promise.all(", "Promise.all"),
        ("Timer.sleep(", "Timer.sleep"),
        ("Timer.timeout(", "Timer.timeout"),
        ("Timer.interval(", "Timer.interval"),
    ] {
        let source = format!("import {{ Promise, Timer }} from \"std/async\"\n{call}");
        let mut server = open(&source);
        let labels = signature_labels(&mut server, &source, call);
        assert_eq!(labels.len(), 2, "{call} signatures: {labels:?}");
        assert!(
            labels
                .iter()
                .all(|label| label.starts_with(expected_prefix)),
            "{call} signature labels: {labels:?}"
        );
    }
}

#[test]
fn std_math_time_encoding_process_1_15_8_to_1_15_11_match_declarations() {
    let module_source = "import { } from \"std/";
    let mut server = open(module_source);
    let labels = completion_labels(&mut server, module_source, module_source.len());
    assert_contains(
        &labels,
        &["std/math", "std/time", "std/encoding", "std/process"],
    );
    assert_missing(&labels, &["std/utils", "std/binary"]);

    for removed_module in ["std/utils", "std/binary"] {
        let source = format!("import {{  }} from \"{removed_module}\"");
        let mut server = open(&source);
        let labels = completion_labels(&mut server, &source, 9);
        assert!(
            labels.is_empty(),
            "{removed_module} should not export members: {labels:?}"
        );
    }

    // std/math: every export lives at the top level and keeps both overloads.
    let math_exports = [
        "absolute",
        "arcCosine",
        "arcSine",
        "arcTangent",
        "arcTangent2",
        "ceiling",
        "clamp",
        "cosine",
        "cubeRoot",
        "exponential",
        "exponentialMinusOne",
        "floor",
        "getEulerNumber",
        "getLogarithm10OfE",
        "getLogarithm2OfE",
        "getNaturalLogarithmOf10",
        "getNaturalLogarithmOf2",
        "getPi",
        "getSquareRootOf2",
        "getSquareRootOfHalf",
        "hyperbolicCosine",
        "hyperbolicSine",
        "hyperbolicTangent",
        "hypotenuse",
        "inverseHyperbolicCosine",
        "inverseHyperbolicSine",
        "inverseHyperbolicTangent",
        "logarithm10",
        "logarithm2",
        "maximum",
        "minimum",
        "naturalLogarithm",
        "naturalLogarithmOnePlus",
        "power",
        "random",
        "round",
        "sign",
        "sine",
        "squareRoot",
        "sumPrecise",
        "tangent",
        "truncate",
    ];
    let math_import_source = "import {  } from \"std/math\"";
    let mut server = open(math_import_source);
    let mut labels = completion_labels(&mut server, math_import_source, 9);
    labels.sort();
    assert_eq!(labels, math_exports);
    assert_missing(
        &labels,
        &[
            "Math", "PI", "E", "sqrt", "ceil", "abs", "pow", "imul", "clz32", "fround", "f16round",
        ],
    );

    for (call, first, second) in [
        (
            "absolute(",
            "absolute(value: Int): Int",
            "absolute(value: Float): Float",
        ),
        (
            "random(",
            "random(): Float",
            "random(minimum: Int, maximum: Int): Int",
        ),
        (
            "minimum(",
            "minimum(first: Int, ...rest: Int[]): Int",
            "minimum(...values: Float[]): Float",
        ),
        (
            "maximum(",
            "maximum(first: Int, ...rest: Int[]): Int",
            "maximum(...values: Float[]): Float",
        ),
        (
            "clamp(",
            "clamp(value: Int, minimum: Int, maximum: Int): Int",
            "clamp(value: Float, minimum: Float, maximum: Float): Float",
        ),
    ] {
        let source = format!(
            "import {{ absolute, random, minimum, maximum, clamp }} from \"std/math\"\n{call}"
        );
        let mut server = open(&source);
        let labels = signature_labels(&mut server, &source, call);
        assert_eq!(labels.len(), 2, "{call} signatures: {labels:?}");
        assert!(
            labels.iter().any(|label| label.contains(first)),
            "{call} first signature: {labels:?}"
        );
        assert!(
            labels.iter().any(|label| label.contains(second)),
            "{call} second signature: {labels:?}"
        );
    }

    let math_hover_source = concat!(
        "import { absolute, random } from \"std/math\"\n",
        "const magnitude = absolute(1)\n",
        "const sample = random()\n",
    );
    let mut server = open(math_hover_source);
    for (marker, expected) in [
        (
            "absolute(1)",
            &[
                "function absolute(value: Int): Int",
                "Returns the absolute value of an `Int`",
                "Returns the absolute value of a `Float`",
            ][..],
        ),
        (
            "random()",
            &[
                "function random(): Float",
                "Draws from the host's implementation-defined random number source.",
                "Draws an integer from the inclusive range",
            ][..],
        ),
    ] {
        let hover = hover_text(
            &mut server,
            math_hover_source,
            math_hover_source.find(marker).unwrap(),
        );
        for fragment in expected {
            assert!(hover.contains(fragment), "{marker} hover: {hover}");
        }
    }
    assert_std_export_definition(
        &mut server,
        math_hover_source,
        "absolute(1)",
        "std/math",
        "absolute",
    );
    assert_std_export_definition(
        &mut server,
        math_hover_source,
        "random()",
        "std/math",
        "random",
    );

    // std/time: immutable Date, Month and Weekday.
    let time_import_source = "import {  } from \"std/time\"";
    let mut server = open(time_import_source);
    let mut labels = completion_labels(&mut server, time_import_source, 9);
    labels.sort();
    assert_eq!(labels, ["Date", "Month", "Weekday"]);

    let date_static_source = "import { Date } from \"std/time\"\nDate.";
    let mut server = open(date_static_source);
    let labels = completion_labels(&mut server, date_static_source, date_static_source.len());
    assert_contains(
        &labels,
        &[
            "now",
            "utc",
            "timestamp",
            "fromTimestamp",
            "parse",
            "create",
        ],
    );
    assert_missing(
        &labels,
        &[
            "getTimestamp",
            "addMilliseconds",
            "withYear",
            "equals",
            "toString",
        ],
    );

    let date_instance_source = concat!(
        "import { Date } from \"std/time\"\n",
        "const date: Date = Date.fromTimestamp(0)\n",
        "date.",
    );
    let mut server = open(date_instance_source);
    let labels = completion_labels(
        &mut server,
        date_instance_source,
        date_instance_source.len(),
    );
    assert_contains(
        &labels,
        &[
            "getTimestamp",
            "getYear",
            "getMonth",
            "getDay",
            "getWeekday",
            "getHour",
            "getMinute",
            "getSecond",
            "getMillisecond",
            "getTimezoneOffsetMinutes",
            "toUtc",
            "toLocal",
            "toIsoString",
            "addMilliseconds",
            "withYear",
            "withMonth",
            "withDay",
            "withHour",
            "withMinute",
            "withSecond",
            "withMillisecond",
            "equals",
            "compareTo",
            "hashCode",
            "toString",
        ],
    );
    assert_missing(
        &labels,
        &[
            "now",
            "utc",
            "timestamp",
            "fromTimestamp",
            "parse",
            "create",
        ],
    );

    for (source, expected) in [
        (
            "import { Month } from \"std/time\"\nMonth.",
            &[
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ][..],
        ),
        (
            "import { Weekday } from \"std/time\"\nWeekday.",
            &[
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ][..],
        ),
    ] {
        let mut server = open(source);
        let labels = completion_labels(&mut server, source, source.len());
        assert_contains(&labels, expected);
    }

    let time_hover_source = concat!(
        "import { Date, Month, Weekday } from \"std/time\"\n",
        "const now = Date.now()\n",
        "const instant = Date.fromTimestamp(0)\n",
        "const stamp = instant.getTimestamp()\n",
        "const month = Month.January\n",
        "const weekday = Weekday.Monday\n",
    );
    let mut server = open(time_hover_source);
    for (marker, expected) in [
        ("Date.now", "static now(): Date"),
        (
            "Date.fromTimestamp",
            "static fromTimestamp(milliseconds: Int): Date",
        ),
        ("instant.getTimestamp", "getTimestamp(): Int"),
        ("Month.January", "standard enum member `Month.January = 1`"),
        (
            "Weekday.Monday",
            "standard enum member `Weekday.Monday = 1`",
        ),
    ] {
        let offset = time_hover_source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
        let hover = hover_text(&mut server, time_hover_source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    for (marker, owner, member) in [
        ("Date.now", "Date", "now"),
        ("Date.fromTimestamp", "Date", "fromTimestamp"),
        ("instant.getTimestamp", "Date", "getTimestamp"),
        ("Month.January", "Month", "January"),
        ("Weekday.Monday", "Weekday", "Monday"),
    ] {
        assert_std_member_definition(
            &mut server,
            time_hover_source,
            marker,
            "std/time",
            owner,
            member,
        );
    }
    let create_source = "import { Date } from \"std/time\"\nDate.create(";
    let mut server = open(create_source);
    let labels = signature_labels(&mut server, create_source, "Date.create(");
    assert_eq!(labels.len(), 1, "Date.create signatures: {labels:?}");
    assert!(
        labels[0].contains(
            "Date.create(year: Int, month: Month, day: Int, hour?: Int, minute?: Int, second?: Int, millisecond?: Int, offsetMinutes?: Int): Promise<Date, Error>"
        ),
        "Date.create signature: {labels:?}"
    );

    // std/encoding: Json/JsonValue, Base64 with Alphabet, and merged TextEncoding.
    let encoding_import_source = "import {  } from \"std/encoding\"";
    let mut server = open(encoding_import_source);
    let mut labels = completion_labels(&mut server, encoding_import_source, 9);
    labels.sort();
    assert_eq!(labels, ["Base64", "Json", "JsonValue", "TextEncoding"]);

    let json_source = concat!(
        "import { Json, JsonValue } from \"std/encoding\"\n",
        "const parsed = Json.parse(\"{}\")\n",
        "const text = Json.stringify(JsonValue.Null())\n",
        "const number = JsonValue.Number(1.5)\n",
    );
    let mut server = open(json_source);
    for (source, expected) in [
        (
            "import { Json } from \"std/encoding\"\nJson.",
            &["parse", "stringify"][..],
        ),
        (
            "import { JsonValue } from \"std/encoding\"\nJsonValue.",
            &["Null", "Boolean", "Number", "String", "Array", "Object"][..],
        ),
    ] {
        let mut server = open(source);
        let labels = completion_labels(&mut server, source, source.len());
        assert_contains(&labels, expected);
    }
    for (marker, expected) in [
        (
            "Json.parse",
            "function Json.parse(text: String): Promise<JsonValue, Error>",
        ),
        (
            "Json.stringify",
            "function Json.stringify(value: JsonValue, indent?: Int): Promise<String, Error>",
        ),
        (
            "JsonValue.Number",
            "standard enum member `JsonValue.Number(value: Float)`",
        ),
    ] {
        let offset = json_source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
        let hover = hover_text(&mut server, json_source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    assert_std_namespace_member_definition(
        &mut server,
        json_source,
        "Json.parse",
        "std/encoding",
        "Json",
        "parse",
    );
    assert_std_member_definition(
        &mut server,
        json_source,
        "JsonValue.Number",
        "std/encoding",
        "JsonValue",
        "Number",
    );

    let base64_source = concat!(
        "import { Base64 } from \"std/encoding\"\n",
        "const encoded = Base64.encode([1], Base64.Alphabet.UrlSafe)\n",
        "const decoded = Base64.decode(\"AQ==\")\n",
        "const alphabet = Base64.Alphabet.Standard\n",
    );
    let base64_static_source = "import { Base64 } from \"std/encoding\"\nBase64.";
    let mut server = open(base64_static_source);
    let labels = completion_labels(
        &mut server,
        base64_static_source,
        base64_static_source.len(),
    );
    assert_contains(&labels, &["Alphabet", "encode", "decode"]);
    let alphabet_source = "import { Base64 } from \"std/encoding\"\nBase64.Alphabet.";
    let mut server = open(alphabet_source);
    let labels = completion_labels(&mut server, alphabet_source, alphabet_source.len());
    assert_contains(&labels, &["Standard", "UrlSafe"]);

    let mut server = open(base64_source);
    for (marker, expected) in [
        ("Base64.encode", "function Base64.encode("),
        ("Base64.decode", "function Base64.decode("),
        (
            "Base64.Alphabet.Standard",
            "standard enum member `Base64.Alphabet.Standard`",
        ),
    ] {
        let offset = base64_source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
        let hover = hover_text(&mut server, base64_source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    assert_std_namespace_member_definition(
        &mut server,
        base64_source,
        "Base64.encode",
        "std/encoding",
        "Base64",
        "encode",
    );
    assert_std_member_definition(
        &mut server,
        base64_source,
        "Base64.Alphabet.Standard",
        "std/encoding",
        "Base64.Alphabet",
        "Standard",
    );

    let text_encoding_source = "import { TextEncoding } from \"std/encoding\"\nTextEncoding.";
    let mut server = open(text_encoding_source);
    let labels = completion_labels(
        &mut server,
        text_encoding_source,
        text_encoding_source.len(),
    );
    assert_contains(&labels, &["Utf8", "encode", "decode"]);

    let text_encoding_type_source =
        "import { TextEncoding } from \"std/encoding\"\ntype Alias = TextEncoding.";
    let mut server = open(text_encoding_type_source);
    let labels = completion_labels(
        &mut server,
        text_encoding_type_source,
        text_encoding_type_source.len(),
    );
    assert_contains(&labels, &["Utf8"]);
    assert_missing(&labels, &["encode", "decode"]);

    let text_encoding_use_source = concat!(
        "import { TextEncoding } from \"std/encoding\"\n",
        "const bytes = TextEncoding.encode(\"hi\")\n",
        "const text = TextEncoding.decode(bytes)\n",
        "const encoding = TextEncoding.Utf8\n",
        "let declared: TextEncoding\n",
    );
    let mut server = open(text_encoding_use_source);
    for (marker, expected) in [
        (
            "TextEncoding.encode",
            "function TextEncoding.encode(text: String, encoding?: TextEncoding): Array<Int.UInt8>",
        ),
        ("TextEncoding.decode", "function TextEncoding.decode("),
        (
            "TextEncoding.Utf8",
            "standard enum member `TextEncoding.Utf8 = 0`",
        ),
    ] {
        let offset =
            text_encoding_use_source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
        let hover = hover_text(&mut server, text_encoding_use_source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    assert_std_namespace_member_definition(
        &mut server,
        text_encoding_use_source,
        "TextEncoding.encode",
        "std/encoding",
        "TextEncoding",
        "encode",
    );
    assert_std_member_definition(
        &mut server,
        text_encoding_use_source,
        "TextEncoding.Utf8",
        "std/encoding",
        "TextEncoding",
        "Utf8",
    );

    let text_encoding_value_source =
        "import { TextEncoding } from \"std/encoding\"\nconst encoding = TextEncoding";
    let mut server = open(text_encoding_value_source);
    let offset = text_encoding_value_source.rfind("TextEncoding").unwrap();
    let hover = hover_text(&mut server, text_encoding_value_source, offset);
    assert!(hover.contains("namespace TextEncoding"), "hover: {hover}");
    let definition = request(
        &mut server,
        "textDocument/definition",
        text_encoding_value_source,
        offset,
    );
    let encoding_file = stdlib_files::file("std/encoding").unwrap();
    let namespace_span = encoding_file
        .declaration_span_of_kind("TextEncoding", stdlib_files::DeclarationKind::Namespace)
        .unwrap();
    assert_eq!(
        definition.pointer("/result/range"),
        Some(&stdlib_files::range_json("std/encoding", namespace_span).unwrap()),
        "value definition: {definition}"
    );

    let text_encoding_type_hover_source = concat!(
        "import { TextEncoding } from \"std/encoding\"\n",
        "let declared: TextEncoding\n",
    );
    let mut server = open(text_encoding_type_hover_source);
    let offset = text_encoding_type_hover_source
        .rfind("TextEncoding")
        .unwrap();
    let hover = hover_text(&mut server, text_encoding_type_hover_source, offset);
    assert!(hover.contains("enum TextEncoding"), "hover: {hover}");
    let definition = request(
        &mut server,
        "textDocument/definition",
        text_encoding_type_hover_source,
        offset,
    );
    let enum_span = encoding_file
        .declaration_span_of_kind("TextEncoding", stdlib_files::DeclarationKind::Enum)
        .unwrap();
    assert_eq!(
        definition.pointer("/result/range"),
        Some(&stdlib_files::range_json("std/encoding", enum_span).unwrap()),
        "type definition: {definition}"
    );

    // std/process: Console without log and Process as a class.
    let process_import_source = "import {  } from \"std/process\"";
    let mut server = open(process_import_source);
    let mut labels = completion_labels(&mut server, process_import_source, 9);
    labels.sort();
    assert_eq!(labels, ["Console", "Process"]);

    let console_source = concat!(
        "import { Console } from \"std/process\"\n",
        "Console.info(\"hi\")\n",
        "Console.warn(\"careful\")\n",
        "Console.error(\"broken\")\n",
    );
    let console_static_source = "import { Console } from \"std/process\"\nConsole.";
    let mut server = open(console_static_source);
    let labels = completion_labels(
        &mut server,
        console_static_source,
        console_static_source.len(),
    );
    assert_contains(&labels, &["info", "warn", "error"]);
    assert_missing(&labels, &["log"]);
    let mut server = open(console_source);
    for member in ["info", "warn", "error"] {
        let marker = format!("Console.{member}");
        let offset = console_source.find(&marker).unwrap() + marker.len() - member.len();
        let hover = hover_text(&mut server, console_source, offset);
        assert!(
            hover.contains(&format!("function Console.{member}(message: String): void")),
            "{marker} hover: {hover}"
        );
        assert_std_namespace_member_definition(
            &mut server,
            console_source,
            &marker,
            "std/process",
            "Console",
            member,
        );
    }

    let process_source = concat!(
        "import { Process } from \"std/process\"\n",
        "const current = Process.getCurrentProcess()\n",
        "const arguments = current.getArguments()\n",
        "const home = current.getEnvironmentVariable(\"HOME\")\n",
        "const directory = current.getCurrentWorkingDirectory()\n",
        "current.exit(1)\n",
    );
    let process_static_source = "import { Process } from \"std/process\"\nProcess.";
    let mut server = open(process_static_source);
    let labels = completion_labels(
        &mut server,
        process_static_source,
        process_static_source.len(),
    );
    assert_contains(&labels, &["getCurrentProcess"]);
    assert_missing(
        &labels,
        &[
            "getArguments",
            "getEnvironmentVariable",
            "getCurrentWorkingDirectory",
            "exit",
        ],
    );

    let process_instance_source = concat!(
        "import { Process } from \"std/process\"\n",
        "const current: Process = Process.getCurrentProcess()\n",
        "current.",
    );
    let mut server = open(process_instance_source);
    let labels = completion_labels(
        &mut server,
        process_instance_source,
        process_instance_source.len(),
    );
    assert_contains(
        &labels,
        &[
            "getArguments",
            "getEnvironmentVariable",
            "getCurrentWorkingDirectory",
            "exit",
        ],
    );
    assert_missing(&labels, &["getCurrentProcess"]);

    let mut server = open(process_source);
    for (marker, expected) in [
        (
            "Process.getCurrentProcess",
            "static getCurrentProcess(): Process",
        ),
        (
            "current.getArguments",
            "getArguments(): ReadonlyArray<String>",
        ),
        (
            "current.getEnvironmentVariable",
            "getEnvironmentVariable(name: String): Optional<String>",
        ),
        (
            "current.getCurrentWorkingDirectory",
            "getCurrentWorkingDirectory(): String",
        ),
        ("current.exit", "exit(code?: Int): never"),
    ] {
        let offset = process_source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
        let hover = hover_text(&mut server, process_source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    for (marker, member) in [
        ("Process.getCurrentProcess", "getCurrentProcess"),
        ("current.getArguments", "getArguments"),
        ("current.getEnvironmentVariable", "getEnvironmentVariable"),
        (
            "current.getCurrentWorkingDirectory",
            "getCurrentWorkingDirectory",
        ),
        ("current.exit", "exit"),
    ] {
        assert_std_member_definition(
            &mut server,
            process_source,
            marker,
            "std/process",
            "Process",
            member,
        );
    }
    let exit_source = "import { Process } from \"std/process\"\nconst current = Process.getCurrentProcess()\ncurrent.exit(";
    let mut server = open(exit_source);
    let labels = signature_labels(&mut server, exit_source, "current.exit(");
    assert_eq!(labels.len(), 1, "Process.exit signatures: {labels:?}");
    assert!(
        labels[0].contains("exit(code?: Int): never"),
        "Process.exit signature: {labels:?}"
    );
}

#[test]
fn std_collections_1_15_6_exports_namespaces_and_updated_members() {
    let import_source = "import {  } from \"std/collections\"";
    let mut server = open(import_source);
    let labels = completion_labels(&mut server, import_source, 9);
    assert_contains(
        &labels,
        &[
            "Array",
            "ReadonlyArray",
            "Map",
            "ReadonlyMap",
            "Set",
            "ReadonlySet",
            "ReadonlySetLike",
            "Iterator",
            "Iterable",
            "Generator",
            "IteratorResult",
        ],
    );

    let array_namespace = "import { Array } from \"std/collections\"\nconst values = Array.";
    let mut server = open(array_namespace);
    let labels = completion_labels(&mut server, array_namespace, array_namespace.len());
    assert_contains(
        &labels,
        &[
            "from",
            "IndexedSource",
            "IndexedCallback",
            "Predicate",
            "Mapper",
            "ForEachCallback",
            "Reducer",
            "Comparator",
            "FlattenElement",
            "FlattenAtAnyDepth",
        ],
    );
    assert_missing(
        &labels,
        &["of", "isArray", "fromAsync", "IndexedArraySource"],
    );

    let type_namespace = "import { Array } from \"std/collections\"\ntype Alias = Array.";
    let mut server = open(type_namespace);
    let labels = completion_labels(&mut server, type_namespace, type_namespace.len());
    assert_contains(&labels, &["IndexedSource", "Mapper"]);
    assert_missing(&labels, &["from"]);

    let map_namespace = "import { Map } from \"std/collections\"\nconst groups = Map.";
    let mut server = open(map_namespace);
    let labels = completion_labels(&mut server, map_namespace, map_namespace.len());
    assert_contains(&labels, &["groupBy", "Callback", "Initializer"]);

    let set_namespace = "import { Set } from \"std/collections\"\nconst meta = Set.";
    let mut server = open(set_namespace);
    let labels = completion_labels(&mut server, set_namespace, set_namespace.len());
    assert_contains(&labels, &["Callback"]);

    let iterator_namespace =
        "import { Iterator } from \"std/collections\"\nconst helpers = Iterator.";
    let mut server = open(iterator_namespace);
    let labels = completion_labels(&mut server, iterator_namespace, iterator_namespace.len());
    assert_contains(
        &labels,
        &[
            "from",
            "concat",
            "Object",
            "FlatMapper",
            "IndexedCallback",
            "Mapper",
            "Predicate",
            "Procedure",
            "Reducer",
        ],
    );
    assert_missing(&labels, &["IteratorObject"]);

    let array_source =
        "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\narr.";
    let mut server = open(array_source);
    let labels = completion_labels(&mut server, array_source, array_source.len());
    assert_contains(
        &labels,
        &[
            "firstIndexOf",
            "findFirst",
            "findFirstIndex",
            "clone",
            "sort",
            "toSorted",
            "flat",
            "values",
        ],
    );
    assert_missing(&labels, &["find", "findIndex", "indexOf"]);

    for (declaration, marker) in [
        ("let map: Map<String, Int> = new Map()\n", "map."),
        ("let set: Set<Int> = new Set()\n", "set."),
    ] {
        let source = format!(
            "import {{ Array, Map, Set }} from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\n{declaration}{marker}"
        );
        let mut server = open(&source);
        let labels = completion_labels(&mut server, &source, source.len());
        assert_contains(&labels, &["clone"]);
    }
}

#[test]
fn d_tsp_default_interface_methods_complete_hover_and_define() {
    let helpers = [
        "map", "filter", "flatMap", "take", "drop", "forEach", "reduce", "toArray", "every",
        "some", "find",
    ];
    let prefix = concat!(
        "import { Array, Iterator } from \"std/collections\"\n",
        "let arr: Array<Int> = Array.from([1])\n",
        "let obj: Iterator.Object<Int> = arr.values()\n",
    );
    for expression in ["obj.", "arr.values().", "obj.map()."] {
        let source = format!("{prefix}{expression}");
        let mut server = open(&source);
        let labels = completion_labels(&mut server, &source, source.len());
        assert_contains(&labels, &helpers);
        assert_contains(&labels, &["next", "iterator", "dispose"]);
    }

    let source = concat!(
        "import { Array, Map, Iterator } from \"std/collections\"\n",
        "let arr: Array<Int> = Array.from([1])\n",
        "let obj: Iterator.Object<Int> = arr.values()\n",
        "let map: Map<String, Int> = new Map()\n",
        "obj.map\n",
        "obj.filter\n",
        "obj.flatMap\n",
        "obj.take\n",
        "obj.drop\n",
        "obj.forEach\n",
        "obj.reduce\n",
        "obj.toArray\n",
        "obj.every\n",
        "obj.some\n",
        "obj.find\n",
        "arr.firstIndexOf\n",
        "arr.values\n",
        "map.clone\n",
        "Array.from\n",
        "Array.IndexedSource\n",
        "Map.groupBy\n",
        "Iterator.from\n",
        "Iterator.concat\n",
    );
    let mut server = open(source);
    for (marker, signature, documentation) in [
        (
            "obj.map",
            "map<U>(mapper: Mapper<T, U>): Object<U>",
            "Lazily transforms the remaining elements",
        ),
        (
            "obj.filter",
            "filter(predicate: Predicate<T>): Object<T>",
            "Lazily yields the elements that pass a test",
        ),
        (
            "obj.flatMap",
            "flatMap<U, Completion = void>(mapper: FlatMapper<T, U, Completion>): Object<U>",
            "Lazily maps each value to a synchronous source",
        ),
        (
            "obj.take",
            "take(limit: Int): Object<T>",
            "Lazily yields at most the requested number of elements.",
        ),
        (
            "obj.drop",
            "drop(limit: Int): Object<T>",
            "Lazily skips an initial prefix",
        ),
        (
            "obj.forEach",
            "forEach(procedure: Procedure<T>): void",
            "Consumes the remaining elements and calls a visitor in order.",
        ),
        (
            "obj.reduce",
            "reduce(reducer: Reducer<T, T>): T",
            "Consumes the remaining elements in order",
        ),
        (
            "obj.toArray",
            "toArray(): Array<T>",
            "Consumes all remaining elements in order.",
        ),
        (
            "obj.every",
            "every(predicate: Predicate<T>): Boolean",
            "Tests elements until one fails",
        ),
        (
            "obj.some",
            "some(predicate: Predicate<T>): Boolean",
            "Tests elements until one passes",
        ),
        (
            "obj.find",
            "find(predicate: Predicate<T>): Optional<T>",
            "Consumes elements until the first match",
        ),
        (
            "arr.firstIndexOf",
            "firstIndexOf(searchElement: T, fromIndex?: Int): Int",
            "Searches forward for a matching element.",
        ),
        (
            "arr.values",
            "values(): Iterator.Object<T>",
            "Creates a live forward iterator over elements.",
        ),
        (
            "map.clone",
            "clone(): this",
            "Creates a shallow copy of this map.",
        ),
        (
            "Array.from",
            "static from<T, R = void>",
            "Copies values from a synchronous iterable",
        ),
        (
            "Array.IndexedSource",
            "interface Array.IndexedSource<T>",
            "Indexed source for array factories.",
        ),
        (
            "Map.groupBy",
            "static groupBy<T, Key, R = void>(",
            "Groups elements by the keys returned by a callback.",
        ),
        (
            "Iterator.from",
            "function Iterator.from<T, R = void>",
            "Adapts a synchronous iterable or cursor",
        ),
        (
            "Iterator.concat",
            "function Iterator.concat<T = never, R = void>",
            "Lazily sequences synchronous iterables",
        ),
    ] {
        let offset = source.find(marker).expect("hover marker") + marker.rfind('.').unwrap() + 1;
        let hover = hover_text(&mut server, source, offset);
        assert!(hover.contains(signature), "{marker} hover: {hover}");
        assert!(hover.contains(documentation), "{marker} hover: {hover}");
        assert!(!hover.contains("default "), "{marker} hover: {hover}");
    }

    for helper in helpers {
        assert_std_member_definition(
            &mut server,
            source,
            &format!("obj.{helper}"),
            "std/collections",
            "Iterator.Object",
            helper,
        );
    }
    for (marker, owner, member) in [
        ("arr.firstIndexOf", "Array", "firstIndexOf"),
        ("arr.values", "Array", "values"),
        ("map.clone", "Map", "clone"),
        ("Array.from", "Array", "from"),
    ] {
        assert_std_member_definition(
            &mut server,
            source,
            marker,
            "std/collections",
            owner,
            member,
        );
    }
    let collections_uri = stdlib_files::file_uri("std/collections").expect("collections URI");
    let file = stdlib_files::file("std/collections").expect("collections file");
    for (marker, member) in [("Iterator.from", "from"), ("Iterator.concat", "concat")] {
        let offset =
            source.find(marker).expect("definition marker") + marker.rfind('.').unwrap() + 1;
        let definition = request(&mut server, "textDocument/definition", source, offset);
        assert_eq!(
            definition.pointer("/result/uri").and_then(Value::as_str),
            Some(collections_uri.as_str()),
            "{marker} definition: {definition}"
        );
        let span = file
            .namespace_member("Iterator", member)
            .expect("namespace member")
            .span;
        let expected_range = stdlib_files::range_json("std/collections", span).expect("range json");
        assert_eq!(
            definition.pointer("/result/range"),
            Some(&expected_range),
            "{marker} definition: {definition}"
        );
    }

    for (source, marker, expected_count, label_prefix) in [
        (
            "import { Array } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\narr.firstIndexOf(",
            "arr.firstIndexOf(",
            1usize,
            "Array.firstIndexOf",
        ),
        (
            "import { Array } from \"std/collections\"\nArray.from(",
            "Array.from(",
            5usize,
            "Array.from",
        ),
        (
            "import { Map } from \"std/collections\"\nMap.groupBy(",
            "Map.groupBy(",
            1usize,
            "Map.groupBy",
        ),
        (
            "import { Iterator } from \"std/collections\"\nIterator.from(",
            "Iterator.from(",
            1usize,
            "Iterator.from",
        ),
        (
            "import { Iterator } from \"std/collections\"\nIterator.concat(",
            "Iterator.concat(",
            1usize,
            "Iterator.concat",
        ),
        (
            "import { Array, Iterator } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\nlet obj: Iterator.Object<Int> = arr.values()\nobj.map(",
            "obj.map(",
            1usize,
            "Iterator.Object.map",
        ),
        (
            "import { Array, Iterator } from \"std/collections\"\nlet arr: Array<Int> = Array.from([1])\nlet obj: Iterator.Object<Int> = arr.values()\nobj.reduce(",
            "obj.reduce(",
            2usize,
            "Iterator.Object.reduce",
        ),
    ] {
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
        "let arr: Array<Int> = Array.from([1])\n",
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
fn module_completion_closes_unclosed_quotes_only_for_non_directory_items() {
    let mut server = open("import {} from '");
    let source = "import {} from '";
    let response = request(&mut server, "textDocument/completion", source, source.len());
    let math_item = response
        .pointer("/result/items")
        .and_then(Value::as_array)
        .and_then(|items| items.iter().find(|item| item["label"] == "std/math"))
        .expect("std/math completion");
    assert_eq!(
        math_item
            .pointer("/textEdit/newText")
            .and_then(Value::as_str),
        Some("std/math'")
    );

    let source = "import {} from \"std";
    let mut server = open(source);
    let response = request(&mut server, "textDocument/completion", source, source.len());
    let time_item = response
        .pointer("/result/items")
        .and_then(Value::as_array)
        .and_then(|items| items.iter().find(|item| item["label"] == "std/time"))
        .expect("std/time completion");
    assert_eq!(
        time_item
            .pointer("/textEdit/newText")
            .and_then(Value::as_str),
        Some("std/time\"")
    );

    let source = "import {} from ''";
    let mut server = open(source);
    let closed_offset = source.find("''").expect("single quote string") + 1;
    let response = request(
        &mut server,
        "textDocument/completion",
        source,
        closed_offset,
    );
    let math_item = response
        .pointer("/result/items")
        .and_then(Value::as_array)
        .and_then(|items| items.iter().find(|item| item["label"] == "std/math"))
        .expect("std/math completion");
    assert_eq!(
        math_item
            .pointer("/textEdit/newText")
            .and_then(Value::as_str),
        Some("std/math")
    );

    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-module-directory-completion-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(directory.join("sub")).expect("create module directory");
    let main_path = directory.join("main.tsp");
    let uri = format!("file://{}", main_path.to_string_lossy());
    let source = "import {} from './";
    let mut server = open_at(&uri, source);
    let response = request_at(
        &mut server,
        &uri,
        "textDocument/completion",
        source,
        source.len(),
    );
    let sub_item = response
        .pointer("/result/items")
        .and_then(Value::as_array)
        .and_then(|items| items.iter().find(|item| item["label"] == "./sub/"))
        .expect("relative directory completion");
    assert_eq!(
        sub_item
            .pointer("/textEdit/newText")
            .and_then(Value::as_str),
        Some("./sub/")
    );

    fs::remove_dir_all(directory).expect("remove module directory");
}

#[test]
fn initialize_does_not_advertise_document_links() {
    let mut server = Server::new();
    let initialize = server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "capabilities": {
                "textDocument": {
                    "definition": {
                        "linkSupport": true
                    }
                }
            }
        }
    }));
    assert!(
        initialize[0]
            .pointer("/result/capabilities/documentLinkProvider")
            .is_none(),
        "initialize must not advertise document links: {initialize:?}"
    );
    assert_eq!(
        initialize[0].pointer("/result/capabilities/definitionProvider"),
        Some(&json!(true))
    );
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
    let source = concat!(
        "import value from './cli-smoke'\n",
        "export { value } from './cli-smoke'\n",
        "export * from './cli-smoke'\n",
        "const loaded = import('./cli-smoke')\n",
        "import { readFile } from \"std/process\"\n",
    );
    fs::write(&main_path, source).expect("write main module");
    fs::write(&dependency_path, "export const value = 1\n").expect("write dependency module");

    let mut server = open_at_with_definition_links(&uri, source, true);
    let dependency_uri = format!("file://{}", dependency_path.to_string_lossy());
    let std_process_uri = stdlib_files::file_uri("std/process").expect("std/process uri");

    let local_specifier = "'./cli-smoke'";
    let local_occurrences = source.match_indices(local_specifier).collect::<Vec<_>>();
    assert_eq!(local_occurrences.len(), 4, "{local_occurrences:?}");
    for (start, _) in local_occurrences {
        let end = start + local_specifier.len();
        let (start_line, start_character) = position(source, start);
        let (end_line, end_character) = position(source, end);
        let expected_range = json!({
            "start": {"line": start_line, "character": start_character},
            "end": {"line": end_line, "character": end_character}
        });
        for offset in [start, start + 1, start + local_specifier.len() / 2, end - 1] {
            let definition =
                request_at(&mut server, &uri, "textDocument/definition", source, offset);
            assert_eq!(
                definition.pointer("/result/0/originSelectionRange"),
                Some(&expected_range),
                "definition did not return a complete LocationLink for {local_specifier}: {definition}"
            );
            assert_eq!(
                definition.pointer("/result/0/targetUri"),
                Some(&Value::String(dependency_uri.clone()))
            );
            assert!(definition.pointer("/result/0/targetRange").is_some());
            assert!(definition
                .pointer("/result/0/targetSelectionRange")
                .is_some());

            let hover = request_at(&mut server, &uri, "textDocument/hover", source, offset);
            assert_eq!(hover.pointer("/result/range"), Some(&expected_range));
        }
    }

    let std_specifier = "\"std/process\"";
    let std_start = source.find(std_specifier).expect("std specifier");
    let std_end = std_start + std_specifier.len();
    let (std_start_line, std_start_character) = position(source, std_start);
    let (std_end_line, std_end_character) = position(source, std_end);
    let std_range = json!({
        "start": {"line": std_start_line, "character": std_start_character},
        "end": {"line": std_end_line, "character": std_end_character}
    });
    for offset in [
        std_start,
        std_start + 1,
        std_start + std_specifier.len() / 2,
        std_end - 1,
    ] {
        let definition = request_at(&mut server, &uri, "textDocument/definition", source, offset);
        assert_eq!(
            definition.pointer("/result/0/originSelectionRange"),
            Some(&std_range),
            "definition did not cover the quoted std specifier: {definition}"
        );
        assert_eq!(
            definition.pointer("/result/0/targetUri"),
            Some(&Value::String(std_process_uri.clone()))
        );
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
        "Console.info(MyInt.parse(\"1\").)",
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
fn module_specifiers_hover_and_define_without_document_links() {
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
    assert_eq!(links.pointer("/result"), Some(&json!([])), "{links}");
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
        text.contains("Declares a function"),
        "unexpected keyword hover: {text}"
    );
    let class_source = "class Box {}\n";
    let mut server = open(class_source);
    let text = hover_text(&mut server, class_source, 0);
    assert!(
        text.contains("Declares a class"),
        "unexpected keyword hover: {text}"
    );
}

#[test]
fn hover_keyword_documentation_follows_initialize_locale() {
    let source = concat!(
        "declare global { interface Box { readonly value: Int } }\n",
        "type Alias = Int\n",
        "async function load() {}\n",
        "class Holder { static count: Int = 0 }\n",
        "export default function foo() {}\n",
    );
    let expected_chinese = [
        ("default", "默认导出"),
        ("declare", "声明上下文"),
        ("readonly", "只读"),
        ("type", "类型别名"),
        ("async", "异步函数"),
        ("static", "类本身"),
    ];
    let expected_english = [
        ("default", "default export"),
        ("declare", "declaration context"),
        ("readonly", "readonly"),
        ("type", "type alias"),
        ("async", "async function"),
        ("static", "class itself"),
    ];
    for locale in ["zh-cn", "zh-TW"] {
        let mut server = open_at_with_locale(URI, source, Some(locale));
        for (keyword, needle) in expected_chinese {
            let offset = source.find(keyword).expect("keyword in source");
            let text = hover_text(&mut server, source, offset);
            assert!(
                text.contains(needle),
                "locale `{locale}` keyword `{keyword}` hover: {text}"
            );
        }
    }
    for locale in [Some("en-US"), None] {
        let mut server = open_at_with_locale(URI, source, locale);
        for (keyword, needle) in expected_english {
            let offset = source.find(keyword).expect("keyword in source");
            let text = hover_text(&mut server, source, offset);
            assert!(
                text.contains(needle),
                "locale `{locale:?}` keyword `{keyword}` hover: {text}"
            );
        }
    }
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

#[test]
fn diagnostic_factory_chain_in_macro_supports_all_language_features() {
    let base = concat!(
        "import { Console, Process } from \"std/process\"\n",
        "import { ClassMethodDeclaration, type IntLiteral, useMacroContext, Diagnostic, DiagnosticSeverity } from \"std/ast\"\n",
        "\n",
        "macro Requires<T extends ClassMethodDeclaration>(target: T, condition: IntLiteral) {\n",
        "  const context = useMacroContext()\n",
        "  context.report(\n",
        "    Diagnostic.create(\"Requires hello world\")\n",
        "      .setSeverity(DiagnosticSeverity.Warning)\n",
        "      .setCode(\"TEST_CODE\")\n",
        "  )\n",
        "}\n",
    );

    let dot_source = base.replace("      .setCode(\"TEST_CODE\")", "      .");
    let dot_marker = "      .setSeverity(DiagnosticSeverity.Warning)\n      .";
    let dot_offset = dot_source.find(dot_marker).expect("diagnostic chain dot") + dot_marker.len();
    let mut server = open(&dot_source);
    let labels = completion_labels(&mut server, &dot_source, dot_offset);
    assert_contains(
        &labels,
        &[
            "setCode",
            "setNode",
            "setMessage",
            "setSeverity",
            "getSeverity",
            "getMessage",
            "getNode",
            "getCode",
        ],
    );

    let prefix_source = base.replace("      .setCode(\"TEST_CODE\")", "      .setC");
    let prefix_marker = "      .setSeverity(DiagnosticSeverity.Warning)\n      .setC";
    let prefix_offset = prefix_source
        .find(prefix_marker)
        .expect("diagnostic chain prefix")
        + prefix_marker.len();
    let mut server = open(&prefix_source);
    let labels = completion_labels(&mut server, &prefix_source, prefix_offset);
    assert_contains(&labels, &["setCode"]);
    assert_missing(&labels, &["setSeverity", "setNode", "getSeverity"]);

    let mut server = open(base);
    for (marker, expected) in [
        (
            "Diagnostic.create",
            "Diagnostic.create(message: String, severity?: DiagnosticSeverity, code?: String, node?: Node): Diagnostic",
        ),
        (
            ".setSeverity",
            "setSeverity(severity: DiagnosticSeverity): this",
        ),
        (".setCode", "setCode(code?: String): this"),
    ] {
        let offset = base.find(marker).expect("hover marker") + marker.rfind('.').expect("dot") + 1;
        let hover = hover_text(&mut server, base, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    assert_std_namespace_member_definition(
        &mut server,
        base,
        "Diagnostic.create",
        "std/ast",
        "Diagnostic",
        "create",
    );
    assert_std_member_definition(
        &mut server,
        base,
        ".setSeverity",
        "std/ast",
        "Diagnostic",
        "setSeverity",
    );
    assert_std_member_definition(
        &mut server,
        base,
        ".setCode",
        "std/ast",
        "Diagnostic",
        "setCode",
    );

    for (marker, expected) in [
        (
            ".setSeverity(",
            "setSeverity(severity: DiagnosticSeverity): this",
        ),
        (".setCode(", "setCode(code?: String): this"),
    ] {
        let labels = signature_labels(&mut server, base, marker);
        assert!(
            labels.iter().any(|label| label == expected),
            "{marker} signatures: {labels:?}"
        );
    }

    for (replacement, marker, expected) in [
        (
            ".setCode(\"TEST_CODE\")",
            ".setCode(",
            "setCode(code?: String): this",
        ),
        (
            ".setSeverity(DiagnosticSeverity.Warning)",
            ".setSeverity(",
            "setSeverity(severity: DiagnosticSeverity): this",
        ),
    ] {
        let incomplete = base.replace(replacement, marker);
        let mut server = open(&incomplete);
        let labels = signature_labels(&mut server, &incomplete, marker);
        assert!(
            labels.iter().any(|label| label == expected),
            "incomplete {marker} signatures: {labels:?}"
        );
    }
}

const MACRO_DIAGNOSTIC_SEVERITY_SOURCE: &str = concat!(
    "import type { FunctionDeclaration } from \"std/ast\"\n",
    "import { Diagnostic, DiagnosticSeverity, useMacroContext } from \"std/ast\"\n",
    "\n",
    "macro ReportWarning(target: FunctionDeclaration): void {\n",
    "  const context = useMacroContext()\n",
    "  context.report(\n",
    "    Diagnostic.create(\"warn\")\n",
    "      .setSeverity(DiagnosticSeverity.Warning)\n",
    "      .setCode(\"W1\"),\n",
    "  )\n",
    "}\n",
    "\n",
    "macro ReportInfo(target: FunctionDeclaration): void {\n",
    "  const context = useMacroContext()\n",
    "  context.report(Diagnostic.create(\"info\", DiagnosticSeverity.Info).setCode(\"I1\"))\n",
    "}\n",
    "\n",
    "macro ReportError(target: FunctionDeclaration): void {\n",
    "  const context = useMacroContext()\n",
    "  context.report(Diagnostic.create(\"error\", DiagnosticSeverity.Error).setCode(\"E1\"))\n",
    "}\n",
    "\n",
    "@ReportWarning\n",
    "function WarningSubject() {}\n",
    "\n",
    "@ReportInfo\n",
    "function InfoSubject() {}\n",
    "\n",
    "@ReportError\n",
    "function ErrorSubject() {}\n",
);

#[test]
fn macro_reported_diagnostics_publish_lsp_severity() {
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    }));
    let notifications = open_existing(&mut server, URI, MACRO_DIAGNOSTIC_SEVERITY_SOURCE);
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
    for (code, expected_severity) in [("W1", 2), ("I1", 3), ("E1", 1)] {
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.get("code") == Some(&json!(code)))
            .unwrap_or_else(|| panic!("missing diagnostic `{code}`: {diagnostics:?}"));
        assert_eq!(
            diagnostic.get("severity"),
            Some(&json!(expected_severity)),
            "diagnostic `{code}`: {diagnostic}"
        );
    }
}

#[test]
fn macro_context_and_diagnostic_member_hovers_use_std_member_markdown() {
    let source = MACRO_DIAGNOSTIC_SEVERITY_SOURCE;
    let mut server = open(source);
    for (marker, prefix, signature, documentation) in [
        (
            "context.report",
            "context.",
            "report(diagnostic: Diagnostic): void",
            "Reports a diagnostic through the compiler diagnostics channel.",
        ),
        (
            "Diagnostic.create",
            "Diagnostic.",
            "function Diagnostic.create(message: String, severity?: DiagnosticSeverity, code?: String, node?: Node): Diagnostic",
            "Creates a diagnostic value.",
        ),
        (
            ".setSeverity",
            ".",
            "setSeverity(severity: DiagnosticSeverity): this",
            "Replaces the diagnostic severity.",
        ),
    ] {
        let offset = source.find(marker).expect("hover marker") + prefix.len();
        let hover = hover_text(&mut server, source, offset);
        assert!(
            hover.contains(&format!("```tsp\n{signature}\n```")),
            "{marker} hover should use a tsp code fence: {hover}"
        );
        assert!(
            hover.contains(documentation),
            "{marker} hover should include JSDoc: {hover}"
        );
        assert!(
            !hover.contains("Return type:"),
            "{marker} hover should not use the legacy return-type format: {hover}"
        );
    }
}

#[test]
fn array_chain_this_returns_flow_into_iterator_object() {
    let single = concat!(
        "import { Array } from \"std/collections\"\n",
        "const values = Array.from([1, 2, 3]).reverse().fill(0).sort().values().map((x: Int) => x).toArray()\n",
    );
    let mut server = open(single);
    for (marker, expected) in [
        (".reverse", "reverse(): this"),
        (".fill", "fill(value: T, start?: Int, end?: Int): this"),
        (".sort", "sort(comparator: Array.Comparator<T>): this"),
        (".values", "values(): Iterator.Object<T>"),
        (".map", "map<U>(mapper: Mapper<T, U>): Object<U>"),
        (".toArray", "toArray(): Array<T>"),
    ] {
        let offset = single.find(marker).expect("array hover marker") + 1;
        let hover = hover_text(&mut server, single, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    for (marker, owner, member) in [
        (".reverse()", "Array", "reverse"),
        (".fill(0)", "Array", "fill"),
        (".sort()", "Array", "sort"),
        (".values()", "Array", "values"),
        (".map((x: Int)", "Iterator.Object", "map"),
        (".toArray()", "Iterator.Object", "toArray"),
    ] {
        assert_std_member_definition(
            &mut server,
            single,
            marker,
            "std/collections",
            owner,
            member,
        );
    }
    for (marker, expected) in [
        (".reverse(", vec!["reverse(): this"]),
        (
            ".fill(",
            vec!["fill(value: T, start?: Int, end?: Int): this"],
        ),
        (
            ".sort(",
            vec![
                "sort<Element extends Comparable<T> = T>(): this",
                "sort(comparator: Array.Comparator<T>): this",
            ],
        ),
        (".values(", vec!["values(): Iterator.Object<T>"]),
        (
            ".map(",
            vec!["default map<U>(mapper: Mapper<T, U>): Object<U>"],
        ),
        (".toArray(", vec!["default toArray(): Array<T>"]),
    ] {
        let labels = signature_labels(&mut server, single, marker);
        assert_eq!(labels, expected, "{marker} signatures");
    }

    let typed = concat!(
        "import { Array } from \"std/collections\"\n",
        "const values = Array.from([1, 2, 3])\n",
        "  .reverse()\n",
        "  .fill(0)\n",
        "  .sort()\n",
    );
    let mut server = open(typed);
    let hover = hover_text(
        &mut server,
        typed,
        typed.find("values").expect("values") + 1,
    );
    assert!(hover.contains("const values: Array<Int>"), "{hover}");

    let sort_dot = concat!(
        "import { Array } from \"std/collections\"\n",
        "const values = Array.from([1, 2, 3])\n",
        "  .reverse()\n",
        "  .fill(0)\n",
        "  .sort()\n",
        "  .",
    );
    let mut server = open(sort_dot);
    let labels = completion_labels(&mut server, sort_dot, sort_dot.len());
    assert_contains(
        &labels,
        &[
            "values",
            "reverse",
            "fill",
            "sort",
            "firstIndexOf",
            "toSorted",
        ],
    );

    let values_dot = concat!(
        "import { Array } from \"std/collections\"\n",
        "const values = Array.from([1, 2, 3])\n",
        "  .reverse()\n",
        "  .fill(0)\n",
        "  .sort()\n",
        "  .values()\n",
        "  .",
    );
    let mut server = open(values_dot);
    let labels = completion_labels(&mut server, values_dot, values_dot.len());
    assert_contains(
        &labels,
        &[
            "map", "filter", "flatMap", "take", "drop", "toArray", "next", "dispose", "iterator",
        ],
    );
    assert_missing(&labels, &["reverse", "fill", "sort"]);

    let mapped_dot = concat!(
        "import { Array } from \"std/collections\"\n",
        "const values = Array.from([1, 2, 3])\n",
        "  .reverse()\n",
        "  .fill(0)\n",
        "  .sort()\n",
        "  .values()\n",
        "  .map((x: Int) => x)\n",
        "  .",
    );
    let mut server = open(mapped_dot);
    let labels = completion_labels(&mut server, mapped_dot, mapped_dot.len());
    assert_contains(&labels, &["map", "filter", "take", "drop", "toArray"]);
    assert_missing(&labels, &["reverse", "fill", "sort"]);

    let values_prefix = concat!(
        "import { Array } from \"std/collections\"\n",
        "const values = Array.from([1, 2, 3])\n",
        "  .reverse()\n",
        "  .fill(0)\n",
        "  .sort()\n",
        "  .val",
    );
    let mut server = open(values_prefix);
    let labels = completion_labels(&mut server, values_prefix, values_prefix.len());
    assert_contains(&labels, &["values"]);
    assert_missing(&labels, &["reverse", "fill"]);
}

#[test]
fn map_chain_this_returns_preserve_generic_arguments() {
    let source = concat!(
        "import { Map } from \"std/collections\"\n",
        "const map = new Map<String, Int>()\n",
        "  .set(\"a\", 1)\n",
        "  .set(\"b\", 2)\n",
        "  .clone()\n",
        "  .get(\"a\")\n",
    );
    let mut server = open(source);
    for (marker, expected) in [
        (".set(\"a\"", "set(key: K, value: V): this"),
        (".clone", "clone(): this"),
        (".get(\"a\"", "get(key: K): Optional<V>"),
    ] {
        let offset = source.find(marker).expect("map hover marker") + 1;
        let hover = hover_text(&mut server, source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    for (marker, member) in [
        (".set(\"a\", 1)", "set"),
        (".set(\"b\", 2)", "set"),
        (".clone()", "clone"),
        (".get(\"a\")", "get"),
    ] {
        assert_std_member_definition(
            &mut server,
            source,
            marker,
            "std/collections",
            "Map",
            member,
        );
    }
    for (marker, expected) in [
        (".set(", "set(key: K, value: V): this"),
        (".clone(", "clone(): this"),
        (".get(", "get(key: K): Optional<V>"),
    ] {
        let labels = signature_labels(&mut server, source, marker);
        assert!(
            labels.iter().any(|label| label == expected),
            "{marker} signatures: {labels:?}"
        );
    }

    let typed = concat!(
        "import { Map } from \"std/collections\"\n",
        "const cloned = new Map<String, Int>()\n",
        "  .set(\"a\", 1)\n",
        "  .set(\"b\", 2)\n",
        "  .clone()\n",
        "const found = new Map<String, Int>()\n",
        "  .set(\"a\", 1)\n",
        "  .clone()\n",
        "  .get(\"a\")\n",
    );
    let mut server = open(typed);
    let cloned_hover = hover_text(
        &mut server,
        typed,
        typed.find("cloned").expect("cloned") + 1,
    );
    assert!(
        cloned_hover.contains("const cloned: Map<String, Int>"),
        "{cloned_hover}"
    );
    let found_hover = hover_text(&mut server, typed, typed.find("found").expect("found") + 1);
    assert!(
        found_hover.contains("const found: Int | undefined"),
        "{found_hover}"
    );

    let clone_dot = concat!(
        "import { Map } from \"std/collections\"\n",
        "const map = new Map<String, Int>()\n",
        "  .set(\"a\", 1)\n",
        "  .set(\"b\", 2)\n",
        "  .clone()\n",
        "  .",
    );
    let mut server = open(clone_dot);
    let labels = completion_labels(&mut server, clone_dot, clone_dot.len());
    assert_contains(
        &labels,
        &["get", "set", "clone", "has", "entries", "keys", "values"],
    );
    assert_missing(&labels, &["aborted", "toArray"]);

    let clone_prefix = concat!(
        "import { Map } from \"std/collections\"\n",
        "const map = new Map<String, Int>()\n",
        "  .set(\"a\", 1)\n",
        "  .set(\"b\", 2)\n",
        "  .clone()\n",
        "  .g",
    );
    let mut server = open(clone_prefix);
    let labels = completion_labels(&mut server, clone_prefix, clone_prefix.len());
    assert_contains(&labels, &["get", "getOrInsert", "getOrInsertComputed"]);
    assert_missing(&labels, &["set", "clone"]);
}

#[test]
fn abort_signal_property_chain_and_date_chain_support_all_features() {
    let abort_source = concat!(
        "import { AbortController } from \"std/async\"\n",
        "const controller = new AbortController()\n",
        "  .signal\n",
        "  .aborted\n",
        "const other = new AbortController().signal.waitAborted()\n",
    );
    let mut server = open(abort_source);
    for (marker, expected) in [
        (".signal", "field `signal`"),
        (".aborted", "field `aborted`"),
        (
            ".waitAborted",
            "waitAborted(): Promise<Optional<Error>, never>",
        ),
    ] {
        let offset = abort_source.find(marker).expect("abort hover marker") + 1;
        let hover = hover_text(&mut server, abort_source, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    assert_std_member_definition(
        &mut server,
        abort_source,
        ".signal",
        "std/async",
        "AbortController",
        "signal",
    );
    assert_std_member_definition(
        &mut server,
        abort_source,
        ".aborted",
        "std/async",
        "AbortSignal",
        "aborted",
    );
    assert_std_member_definition(
        &mut server,
        abort_source,
        ".waitAborted",
        "std/async",
        "AbortSignal",
        "waitAborted",
    );
    let labels = signature_labels(&mut server, abort_source, ".waitAborted(");
    assert!(
        labels
            .iter()
            .any(|label| label == "waitAborted(): Promise<Optional<Error>, never>"),
        "{labels:?}"
    );

    let abort_dot = concat!(
        "import { AbortController } from \"std/async\"\n",
        "const signal = new AbortController()\n",
        "  .signal\n",
        "  .",
    );
    let mut server = open(abort_dot);
    let labels = completion_labels(&mut server, abort_dot, abort_dot.len());
    assert_contains(&labels, &["aborted", "onAbort", "reason", "waitAborted"]);

    let date_single = concat!(
        "import { Date } from \"std/time\"\n",
        "const stamp = Date.utc().addMilliseconds(1000).toIsoString()\n",
    );
    let date_multiline = concat!(
        "import { Date } from \"std/time\"\n",
        "const stamp = Date.utc()\n",
        "  .addMilliseconds(1000)\n",
        "  .toIsoString()\n",
    );
    for date_source in [date_single, date_multiline] {
        let mut server = open(date_source);
        for (marker, expected) in [
            (
                ".addMilliseconds",
                "addMilliseconds(milliseconds: Int): Date",
            ),
            (".toIsoString", "toIsoString(): String"),
        ] {
            let offset = date_source.find(marker).expect("date hover marker") + 1;
            let hover = hover_text(&mut server, date_source, offset);
            assert!(hover.contains(expected), "{marker} hover: {hover}");
        }
        assert_std_member_definition(
            &mut server,
            date_source,
            "Date.utc",
            "std/time",
            "Date",
            "utc",
        );
        assert_std_member_definition(
            &mut server,
            date_source,
            ".addMilliseconds(1000)",
            "std/time",
            "Date",
            "addMilliseconds",
        );
        assert_std_member_definition(
            &mut server,
            date_source,
            ".toIsoString()",
            "std/time",
            "Date",
            "toIsoString",
        );
        for (marker, expected) in [
            (
                ".addMilliseconds(",
                "addMilliseconds(milliseconds: Int): Date",
            ),
            (".toIsoString(", "toIsoString(): String"),
        ] {
            let labels = signature_labels(&mut server, date_source, marker);
            assert!(
                labels.iter().any(|label| label == expected),
                "{marker} signatures: {labels:?}"
            );
        }
    }

    let date_dot = concat!(
        "import { Date } from \"std/time\"\n",
        "const stamp = Date.utc()\n",
        "  .addMilliseconds(1000)\n",
        "  .",
    );
    let mut server = open(date_dot);
    let labels = completion_labels(&mut server, date_dot, date_dot.len());
    assert_contains(
        &labels,
        &[
            "toIsoString",
            "addMilliseconds",
            "getMillisecond",
            "equals",
            "compareTo",
        ],
    );
}

#[test]
fn user_builder_this_chain_supports_all_language_features() {
    let source = concat!(
        "class Builder {\n",
        "  setA(): this { return this }\n",
        "  setB(): this { return this }\n",
        "  name(): String { return \"\" }\n",
        "}\n",
        "const builder = new Builder()\n",
        "  .setA()\n",
        "  .setB()\n",
        "  .name()\n",
    );
    let mut server = open(source);
    for (marker, expected) in [
        (".setA", "setA(): this"),
        (".setB", "setB(): this"),
        (".name", "name(): String"),
    ] {
        let offset = source.find(marker).expect("builder hover marker") + 1;
        let hover = hover_text(&mut server, source, offset);
        assert!(hover.contains("method"), "{marker} hover: {hover}");
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    for (marker, declaration) in [
        (".setA", "setA(): this"),
        (".setB", "setB(): this"),
        (".name", "name(): String"),
    ] {
        let offset = source.find(marker).expect("builder definition marker") + 1;
        let definition = request(&mut server, "textDocument/definition", source, offset);
        assert_eq!(
            definition.pointer("/result/uri").and_then(Value::as_str),
            Some(URI),
            "{marker} definition: {definition}"
        );
        let declaration_offset = source.find(declaration).expect("builder declaration");
        let (line, character) = position(source, declaration_offset);
        assert_eq!(
            definition.pointer("/result/range/start"),
            Some(&json!({"line": line, "character": character})),
            "{marker} definition: {definition}"
        );
    }
    for (marker, expected) in [
        (".setA(", "setA(): this"),
        (".setB(", "setB(): this"),
        (".name(", "name(): String"),
    ] {
        let labels = signature_labels(&mut server, source, marker);
        assert!(
            labels.iter().any(|label| label == expected),
            "{marker} signatures: {labels:?}"
        );
    }

    let class_prefix = concat!(
        "class Builder {\n",
        "  setA(): this { return this }\n",
        "  setB(): this { return this }\n",
        "  name(): String { return \"\" }\n",
        "}\n",
        "const builder = new Builder()\n",
        "  .setA()\n",
        "  .setB()\n",
        "  .",
    );
    let mut server = open(class_prefix);
    let labels = completion_labels(&mut server, class_prefix, class_prefix.len());
    assert_contains(&labels, &["setA", "setB", "name"]);

    let partial = format!("{class_prefix}set");
    let mut server = open(&partial);
    let labels = completion_labels(&mut server, &partial, partial.len());
    assert_contains(&labels, &["setA", "setB"]);
    assert_missing(&labels, &["name"]);

    let incomplete = concat!(
        "class Builder {\n",
        "  setA(): this { return this }\n",
        "  setB(): this { return this }\n",
        "  name(): String { return \"\" }\n",
        "}\n",
        "const builder = new Builder()\n",
        "  .setA()\n",
        "  .setB(",
    );
    let mut server = open(incomplete);
    let labels = signature_labels(&mut server, incomplete, ".setB(");
    assert!(
        labels.iter().any(|label| label == "setB(): this"),
        "incomplete builder signature: {labels:?}"
    );
}

#[test]
fn static_factory_heads_and_mixed_member_chains_support_all_features() {
    let identifier = concat!(
        "import { Identifier } from \"std/ast\"\n",
        "const id = Identifier.create(\"name\")\n",
        "  .setName(\"renamed\")\n",
        "  .getName()\n",
    );
    let mut server = open(identifier);
    for (marker, expected) in [
        (".setName", "setName(name: String): this"),
        (".getName", "getName(): String"),
    ] {
        let offset = identifier.find(marker).expect("identifier hover marker") + 1;
        let hover = hover_text(&mut server, identifier, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    assert_std_namespace_member_definition(
        &mut server,
        identifier,
        "Identifier.create",
        "std/ast",
        "Identifier",
        "create",
    );
    assert_std_member_definition(
        &mut server,
        identifier,
        ".setName",
        "std/ast",
        "Identifier",
        "setName",
    );
    assert_std_member_definition(
        &mut server,
        identifier,
        ".getName",
        "std/ast",
        "Identifier",
        "getName",
    );
    for (marker, expected) in [
        (".setName(", "setName(name: String): this"),
        (".getName(", "getName(): String"),
    ] {
        let labels = signature_labels(&mut server, identifier, marker);
        assert!(
            labels.iter().any(|label| label == expected),
            "{marker} signatures: {labels:?}"
        );
    }
    let identifier_dot = concat!(
        "import { Identifier } from \"std/ast\"\n",
        "const id = Identifier.create(\"name\")\n",
        "  .setName(\"renamed\")\n",
        "  .",
    );
    let mut server = open(identifier_dot);
    let labels = completion_labels(&mut server, identifier_dot, identifier_dot.len());
    assert_contains(&labels, &["getName", "setName", "clone"]);

    let iterator = concat!(
        "import { Iterator } from \"std/collections\"\n",
        "const items = Iterator.from([1, 2, 3])\n",
        "  .map((x: Int) => x)\n",
        "  .take(2)\n",
        "  .toArray()\n",
    );
    let mut server = open(iterator);
    for (marker, expected) in [
        (".map", "map<U>(mapper: Mapper<T, U>): Object<U>"),
        (".take", "take(limit: Int): Object<T>"),
        (".toArray", "toArray(): Array<T>"),
    ] {
        let offset = iterator.find(marker).expect("iterator hover marker") + 1;
        let hover = hover_text(&mut server, iterator, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    assert_std_namespace_member_definition(
        &mut server,
        iterator,
        "Iterator.from",
        "std/collections",
        "Iterator",
        "from",
    );
    for (marker, member) in [
        (".map((x: Int)", "map"),
        (".take(2)", "take"),
        (".toArray()", "toArray"),
    ] {
        assert_std_member_definition(
            &mut server,
            iterator,
            marker,
            "std/collections",
            "Iterator.Object",
            member,
        );
    }
    for (marker, expected) in [
        (".map(", "default map<U>(mapper: Mapper<T, U>): Object<U>"),
        (".take(", "default take(limit: Int): Object<T>"),
        (".toArray(", "default toArray(): Array<T>"),
    ] {
        let labels = signature_labels(&mut server, iterator, marker);
        assert!(
            labels.iter().any(|label| label == expected),
            "{marker} signatures: {labels:?}"
        );
    }
    let iterator_dot = concat!(
        "import { Iterator } from \"std/collections\"\n",
        "const items = Iterator.from([1, 2, 3])\n",
        "  .map((x: Int) => x)\n",
        "  .",
    );
    let mut server = open(iterator_dot);
    let labels = completion_labels(&mut server, iterator_dot, iterator_dot.len());
    assert_contains(&labels, &["take", "toArray", "filter", "drop", "map"]);

    let process = concat!(
        "import { Process } from \"std/process\"\n",
        "const cwd = Process.getCurrentProcess()\n",
        "  .getCurrentWorkingDirectory()\n",
    );
    let mut server = open(process);
    let offset = process
        .find(".getCurrentWorkingDirectory")
        .expect("process hover marker")
        + 1;
    let hover = hover_text(&mut server, process, offset);
    assert!(
        hover.contains("getCurrentWorkingDirectory(): String"),
        "{hover}"
    );
    assert_std_member_definition(
        &mut server,
        process,
        "Process.getCurrentProcess",
        "std/process",
        "Process",
        "getCurrentProcess",
    );
    assert_std_member_definition(
        &mut server,
        process,
        ".getCurrentWorkingDirectory()",
        "std/process",
        "Process",
        "getCurrentWorkingDirectory",
    );
    let labels = signature_labels(&mut server, process, ".getCurrentWorkingDirectory(");
    assert!(
        labels
            .iter()
            .any(|label| label == "getCurrentWorkingDirectory(): String"),
        "{labels:?}"
    );
    let process_dot = concat!(
        "import { Process } from \"std/process\"\n",
        "const proc = Process.getCurrentProcess()\n",
        "  .",
    );
    let mut server = open(process_dot);
    let labels = completion_labels(&mut server, process_dot, process_dot.len());
    assert_contains(
        &labels,
        &[
            "getCurrentWorkingDirectory",
            "getEnvironmentVariable",
            "getArguments",
        ],
    );

    let mixed = concat!(
        "class Identifier { getName(): String { return \"\" } }\n",
        "class Node { getIdentifier(): Identifier { return new Identifier() } }\n",
        "const node = new Node()\n",
        "  .getIdentifier()\n",
        "  .getName()\n",
    );
    let mut server = open(mixed);
    for (marker, expected) in [
        (".getIdentifier", "getIdentifier(): Identifier"),
        (".getName", "getName(): String"),
    ] {
        let offset = mixed.find(marker).expect("mixed hover marker") + 1;
        let hover = hover_text(&mut server, mixed, offset);
        assert!(hover.contains(expected), "{marker} hover: {hover}");
    }
    for (marker, declaration) in [
        (".getIdentifier", "getIdentifier(): Identifier"),
        (".getName", "getName(): String"),
    ] {
        let offset = mixed.find(marker).expect("mixed definition marker") + 1;
        let definition = request(&mut server, "textDocument/definition", mixed, offset);
        assert_eq!(
            definition.pointer("/result/uri").and_then(Value::as_str),
            Some(URI),
            "{marker} definition: {definition}"
        );
        let declaration_offset = mixed.find(declaration).expect("mixed declaration");
        let (line, character) = position(mixed, declaration_offset);
        assert_eq!(
            definition.pointer("/result/range/start"),
            Some(&json!({"line": line, "character": character})),
            "{marker} definition: {definition}"
        );
    }
    for (marker, expected) in [
        (".getIdentifier(", "getIdentifier(): Identifier"),
        (".getName(", "getName(): String"),
    ] {
        let labels = signature_labels(&mut server, mixed, marker);
        assert!(
            labels.iter().any(|label| label == expected),
            "{marker} signatures: {labels:?}"
        );
    }
    let mixed_dot = concat!(
        "class Identifier { getName(): String { return \"\" } }\n",
        "class Node { getIdentifier(): Identifier { return new Identifier() } }\n",
        "const node = new Node()\n",
        "  .getIdentifier()\n",
        "  .",
    );
    let mut server = open(mixed_dot);
    let labels = completion_labels(&mut server, mixed_dot, mixed_dot.len());
    assert_contains(&labels, &["getName"]);
}
