//! `@Inject` / `@Provide` type and effect analysis.

use tsp_diagnostics::render_all;
use tsp_sema::SemanticModel;

fn model_of(source: &str) -> SemanticModel {
    SemanticModel::analyze_file("/entry.tsp", source)
}

fn render(model: &SemanticModel) -> String {
    render_all(&model.diagnostics(), model.sources())
}

fn has_code(model: &SemanticModel, code: &str) -> bool {
    model
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some(code))
}

#[test]
fn class_declaration_inject_is_rejected_as_invalid_target() {
    let source = r#"
import { Inject } from "std";
interface Logger { log(): Int; }
@Inject(Logger)
class Service {
  @Inject readonly logger: Logger;
}
"#;
    let model = model_of(source);
    assert!(has_code(&model, "E4051"), "{}", render(&model));
    let diagnostic = model
        .diagnostics()
        .into_iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E4051"))
        .expect("E4051 diagnostic");
    assert_eq!(
        diagnostic.message,
        "`@Inject` is not valid on this declaration"
    );
}

#[test]
fn binding_injection_aggregates_into_private_callers() {
    let model = model_of(
        r#"
import { Inject, Provide } from "std";
interface Logger {
  log(): Int;
}
class ConsoleLogger implements Logger {
  log(): Int { return 1; }
}
function run(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
@Provide const logger: Logger = new ConsoleLogger();
const value: Int = run();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    assert!(model.effects().requirements.values().any(|keys| {
        keys.iter()
            .any(|key| model.types().display(key.ty, model.symbols()) == "Logger")
    }));
}

#[test]
fn exported_function_without_inject_is_auto_aggregated() {
    let model = model_of(
        r#"
import { Inject } from "std";
import type { Promise } from "std/async";
interface Logger { log(): Int; }
class ConsoleLogger implements Logger { log(): Int { return 1; } }
export async function run(): Promise<Int, never> {
  @Inject const logger: Logger;
  return logger.log();
}
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    assert!(!has_code(&model, "E4070"), "{}", render(&model));
    let run = model
        .symbols()
        .iter_symbols()
        .find(|symbol| symbol.name == "run" && symbol.kind == tsp_sema::SymbolKind::Function)
        .map(|symbol| symbol.id)
        .expect("run symbol");
    let names: Vec<String> = model
        .effects()
        .requirements_of(run)
        .iter()
        .map(|key| model.types().display(key.ty, model.symbols()))
        .collect();
    assert_eq!(names, vec!["Logger".to_string()], "{}", render(&model));
}

#[test]
fn explicit_inject_contract_is_an_upper_bound() {
    let source = r#"
import { Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
@Inject(Clock)
export function run(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
"#;
    let model = model_of(source);
    let errors: Vec<_> = model
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E4070"))
        .collect();
    assert_eq!(errors.len(), 1, "{}", render(&model));
    let diagnostic = &errors[0];
    let primary = diagnostic
        .labels
        .iter()
        .find(|label| label.is_primary)
        .expect("primary label");
    let primary_text = &source[primary.span.start as usize..primary.span.end as usize];
    assert!(
        primary_text.contains("@Inject const logger"),
        "primary should point at the missing inject site: {primary_text}"
    );
    let secondary = diagnostic
        .labels
        .iter()
        .find(|label| !label.is_primary)
        .expect("secondary label at the declaration head");
    let secondary_text = &source[secondary.span.start as usize..secondary.span.end as usize];
    assert!(
        secondary_text.contains("run"),
        "secondary should point at the declaration: {secondary_text}"
    );
}

#[test]
fn top_level_call_without_provider_reports_missing_capability() {
    let source = r#"
import { Inject } from "std";
interface Logger { log(): Int; }
class ConsoleLogger implements Logger { log(): Int { return 1; } }
export function needsLogger(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
const value: Int = needsLogger();
"#;
    let model = model_of(source);
    let errors: Vec<_> = model
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E4070"))
        .collect();
    assert_eq!(errors.len(), 1, "{}", render(&model));
    let primary = errors[0]
        .labels
        .iter()
        .find(|label| label.is_primary)
        .expect("primary label");
    let primary_text = &source[primary.span.start as usize..primary.span.end as usize];
    assert_eq!(primary_text, "needsLogger()");
}

#[test]
fn same_block_duplicate_provider_is_rejected() {
    let model = model_of(
        r#"
import { Provide } from "std";
interface Logger { log(): Int; }
class ConsoleLogger implements Logger { log(): Int { return 1; } }
{
  @Provide const first: Logger = new ConsoleLogger();
  @Provide const second: Logger = new ConsoleLogger();
}
"#,
    );
    assert!(has_code(&model, "E4074"), "{}", render(&model));
}

#[test]
fn interface_declaration_capability_annotations_require_a_call_signature() {
    let thrown = model_of(
        r#"
import { Throws, Error } from "std";
class ParseError extends Error {}
@Throws(ParseError)
interface Plain { value: Int; }
"#,
    );
    assert!(has_code(&thrown, "E4051"), "{}", render(&thrown));
    assert!(
        thrown
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E4051")
                && diagnostic.message
                    == "`@Throws` is not valid on an interface without a call signature"),
        "{}",
        render(&thrown)
    );

    let injected = model_of(
        r#"
import { Inject } from "std";
interface Logger { log(): Int; }
@Inject(Logger)
interface Plain { value: Int; }
"#,
    );
    assert!(has_code(&injected, "E4051"), "{}", render(&injected));
    assert!(
        injected
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E4051")
                && diagnostic.message == "`@Inject` is not valid on this declaration"),
        "{}",
        render(&injected)
    );

    let provided = model_of(
        r#"
import { Provide } from "std";
interface Logger { log(): Int; }
@Provide(Logger)
interface Plain { value: Int; }
"#,
    );
    assert!(has_code(&provided, "E4050"), "{}", render(&provided));
}

#[test]
fn function_signature_interface_accepts_declaration_head_capability_annotations() {
    let model = model_of(
        r#"
import { Inject, Throws, Error } from "std";
interface Logger { log(): Int; }
class ParseError extends Error {}
@Throws(ParseError)
@Inject(Logger)
interface Callback<T> {
  (value: T): T;
}
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
}
