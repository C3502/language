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
@Inject(Clock)
class Worker {
  @Inject(Logger, Clock) constructor() {}
  @Inject(Logger) work(): Int { return 1 }
  @Inject(Logger, \"primary\") tagged(): Int { return 2 }
}
interface Service {
  @Inject(Logger) serve(): Int
}
@Inject(Logger)
export function run(): Int { @Inject const logger: Logger; return logger.log() }
const callback: @Inject(Logger, Clock) () => Int = run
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
    assert!(
        class.contains("@Inject(Clock, Logger)\nclass Worker"),
        "hover: {class}"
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
