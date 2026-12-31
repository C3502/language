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
fn exported_function_requires_explicit_contract() {
    let model = model_of(
        r#"
import { Inject } from "std";
interface Logger { log(): Int; }
class ConsoleLogger implements Logger { log(): Int { return 1; } }
export function run(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
"#,
    );
    assert!(has_code(&model, "E4070"), "{}", render(&model));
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
