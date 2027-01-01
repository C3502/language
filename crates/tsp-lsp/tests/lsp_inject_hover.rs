//! Hover coverage for `@Inject(...)` declarations and first-class function types.

mod common;

use common::{hover, open, position_at, server_with_stdlib};

fn hover_text(server: &mut tsp_lsp::LspServer, uri: &str, source: &str, needle: &str) -> String {
    let index = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}`"));
    let response = hover(server, uri, position_at(source, index));
    response["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn hover_shows_inject_on_declarations_and_callback_variables() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/inject-hover.tsp";
    let source = "\
import { Inject } from \"std\"
interface Logger { log(): Int }
interface Clock { now(): Int }
class Worker {
  @Inject(Logger) readonly logger: Logger;
  @Inject(Logger, Clock) constructor() {}
  @Inject(Logger) work(): Int { return 1 }
  @Inject(Logger, \"primary\") tagged(): Int { return 2 }
}
interface Service {
  @Inject(Logger) serve(): Int
}
class Implicit {
  @Inject readonly clock: Clock;
}
@Inject(Logger)
export function run(): Int { @Inject const logger: Logger; return logger.log() }
const callback: @Inject(Logger, Clock) () => Int = run
function create(): Worker { return new Worker() }
function buildTarget(): Implicit { return new Implicit() }
";
    let _ = open(&mut server, uri, source);

    let function = hover_text(&mut server, uri, source, "run(): Int");
    assert!(function.contains("@Inject(Logger)"), "hover: {function}");
    assert!(function.contains("function run"), "hover: {function}");

    let method = hover_text(&mut server, uri, source, "work(): Int");
    assert!(method.contains("@Inject(Logger)"), "hover: {method}");
    assert!(method.contains("Worker.work"), "hover: {method}");

    let tagged = hover_text(&mut server, uri, source, "tagged(): Int");
    assert!(
        tagged.contains("@Inject(Logger, \"primary\")"),
        "hover: {tagged}"
    );

    let interface_method = hover_text(&mut server, uri, source, "serve(): Int");
    assert!(
        interface_method.contains("@Inject(Logger)"),
        "hover: {interface_method}"
    );
    assert!(
        interface_method.contains("Service.serve"),
        "hover: {interface_method}"
    );

    let class = hover_text(&mut server, uri, source, "Worker {");
    assert!(class.contains("class Worker"), "hover: {class}");
    assert!(
        !class.contains("@Inject"),
        "class hover must not carry @Inject: {class}"
    );

    let field = hover_text(&mut server, uri, source, "logger: Logger");
    assert!(field.contains("@Inject(Logger)"), "hover: {field}");

    let constructor = hover_text(&mut server, uri, source, "constructor()");
    assert!(
        constructor.contains("@Inject(Clock, Logger)")
            && constructor.contains("(constructor) Worker.constructor()"),
        "hover: {constructor}"
    );

    let constructed = hover_text(&mut server, uri, source, "Worker()");
    assert!(
        constructed.contains("@Inject(Clock, Logger)")
            && constructed.contains("(constructor) Worker.constructor()"),
        "hover: {constructed}"
    );

    let implicit = hover_text(&mut server, uri, source, "Implicit()");
    assert!(
        implicit.contains("@Inject(Clock)")
            && implicit.contains("(constructor) Implicit.constructor()"),
        "hover: {implicit}"
    );

    let callback = hover_text(&mut server, uri, source, "callback");
    assert!(
        callback.contains("@Inject(Logger, Clock) () => Int"),
        "hover: {callback}"
    );
}

#[test]
fn hover_derives_multiline_inject_lines_for_omitted_contracts() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/inject-hover-omitted.tsp";
    let source = "\
import { Inject, Throws, Error } from \"std\"
import type { Promise } from \"std/async\"
interface Logger { log(): Int }
interface Clock { now(): Int }
interface Database { query(): Int }
class ParseError extends Error {}
class DbError extends Error {}
@Throws(ParseError | DbError)
export async function saveEndpoint(rawPort: String): Promise<Int, ParseError | DbError> {
  @Inject const clock: Clock;
  @Inject const logger: Logger;
  @Inject(\"primary\") const database: Database;
  return 1;
}
const callback: @Inject(Clock) () => Int = run
";
    let _ = open(&mut server, uri, source);

    let hover = hover_text(&mut server, uri, source, "saveEndpoint(rawPort");
    assert!(
        hover.contains(
            "@Inject(Clock, Logger)\n@Inject(Database, \"primary\")\nasync function saveEndpoint(rawPort: String): Promise<Int, ParseError | DbError>"
        ),
        "hover: {hover}"
    );

    let callback = hover_text(&mut server, uri, source, "callback");
    assert!(
        callback.contains("@Inject(Clock) () => Int"),
        "hover: {callback}"
    );
}

#[test]
fn class_hover_omits_invalid_class_head_inject_annotation() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/inject-hover-class-head.tsp";
    let source = "\
import { Inject } from \"std\"
interface Clock { now(): Int }
@Inject(Clock)
class AuditService {
  audit(): Int { return 1 }
}
";
    let _ = open(&mut server, uri, source);

    let class = hover_text(&mut server, uri, source, "AuditService {");
    assert!(class.contains("class AuditService"), "hover: {class}");
    assert!(!class.contains("@Inject"), "hover: {class}");
}
