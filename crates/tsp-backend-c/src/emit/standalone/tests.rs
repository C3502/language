use super::try_emit_standalone;
use tsp_ir::lower_program;
use tsp_sema::SemanticModel;

fn emit(source: &str) -> Option<String> {
    let model = SemanticModel::analyze_file("main.tsp", source);
    assert!(
        !model.has_errors(),
        "test source did not analyze: {}",
        model
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    );
    try_emit_standalone(&lower_program(&model)).map(|unit| unit.source)
}

#[test]
fn hello_world_emits_a_runtime_free_translation_unit() {
    let source = r#"
import { Console } from "std/process"
Console.info("hello from @local/examples")
"#;
    let code = emit(source).expect("Hello World should use the standalone path");
    assert!(code.contains("int main(void)"));
    assert!(code.contains("tsp_sa_print_string(stdout,"));
    assert!(code.contains("hello from @local/examples"));
    assert!(!code.contains("tsp_runtime"));
    assert!(!code.contains("#include \""));
    assert!(
        !code.contains("TspArr"),
        "scalar programs must not carry array helpers"
    );
    assert!(
        !code.contains("malloc"),
        "scalar programs must not carry allocation helpers"
    );
}

#[test]
fn allocation_and_class_constructs_fall_back_to_the_runtime_path() {
    let array = r#"
import { Array } from "std/collections"
const values: Array<Int> = [1, 2, 3]
"#;
    assert!(emit(array).is_none());

    let class = r#"
class Box {
  public value: Int
  static marker: Int = 0

  constructor(value: Int) {
    this.value = value
  }
}

const box = Box(1)
"#;
    assert!(emit(class).is_none());
}
