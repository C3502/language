use std::path::Path;
use tsp_backend_native::emit_module;

fn emit(source: &str) -> String {
    emit_module(source, Path::new("in-memory-test.tsp")).unwrap()
}

fn errors(source: &str) -> String {
    match emit_module(source, Path::new("in-memory-test.tsp")) {
        Ok(assembly) => panic!("expected a diagnostic, got assembly:\n{assembly}"),
        Err(diagnostics) => diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

#[test]
fn emits_hello_world() {
    let assembly = emit(
        r#"import { Console } from "std/process"

Console.log("Hello, world!")
"#,
    );

    assert!(
        assembly.contains("_tsp_main:"),
        "missing entry point:\n{assembly}"
    );
    assert!(
        assembly.contains("bl\t_puts"),
        "missing puts call:\n{assembly}"
    );
}

#[test]
fn for_loop_emits_a_bounded_terminating_layout() {
    let assembly = emit(
        r#"import { Console } from "std/process"

function count(): void {
  for (let i = 0; i < 3; i = i + 1) {
    Console.log("tick")
  }
}
"#,
    );

    let top = label_of(&assembly, ".Lfor_top_");
    let end = label_of(&assembly, ".Lfor_end_");
    let continue_label = label_of(&assembly, ".Lfor_continue_");

    assert!(
        assembly.contains(&format!("{continue_label}:\n")),
        "missing continue label:\n{assembly}"
    );
    assert!(
        assembly.contains(&format!("\tb\t{top}\n{end}:\n")),
        "loop must branch back to the top exactly once:\n{assembly}"
    );
    assert!(
        assembly.contains(&format!("\tcbz\tx0, {end}\n")),
        "false condition must exit the loop:\n{assembly}"
    );
    assert!(
        assembly.contains("str\tx0,  [x29, #"),
        "update result must be written back to the local:\n{assembly}"
    );
}

#[test]
fn while_loop_continue_jumps_to_the_loop_bottom() {
    let assembly = emit(
        r#"import { Console } from "std/process"

function count(): void {
  let i = 0
  while (i < 3) {
    i = i + 1
    if (i == 2) {
      continue
    }
    Console.log("tick")
  }
}
"#,
    );

    let top = label_of(&assembly, ".Lwhile_top_");
    let update = label_of(&assembly, ".Lwhile_update_");
    let end = label_of(&assembly, ".Lwhile_end_");

    assert!(
        assembly.contains(&format!("\tb\t{update}\n")),
        "continue must jump to the loop bottom:\n{assembly}"
    );
    assert!(
        assembly.contains(&format!("{update}:\n\tb\t{top}\n{end}:\n")),
        "loop bottom must branch back to the top exactly once:\n{assembly}"
    );
}

#[test]
fn break_jumps_to_the_innermost_loop_end() {
    let assembly = emit(
        r#"import { Console } from "std/process"

function count(): void {
  for (let i = 0; i < 3; i = i + 1) {
    break
  }
}
"#,
    );

    let end = label_of(&assembly, ".Lfor_end_");
    assert!(
        assembly.contains(&format!("\tb\t{end}\n")),
        "break must jump to the loop end:\n{assembly}"
    );
}

#[test]
fn nested_loops_resolve_break_and_continue_against_the_inner_loop() {
    let assembly = emit(
        r#"import { Console } from "std/process"

function grid(): void {
  for (let i = 0; i < 3; i = i + 1) {
    for (let j = 0; j < 3; j = j + 1) {
      if (j == 1) {
        continue
      }
      if (i == 2) {
        break
      }
    }
  }
}
"#,
    );

    let inner_top = first_label_of(&assembly, ".Lfor_top_");
    let inner_end = first_label_of(&assembly, ".Lfor_end_");
    let inner_continue = first_label_of(&assembly, ".Lfor_continue_");

    assert!(
        assembly.contains(&format!("\tb\t{inner_end}\n")),
        "break must target the innermost loop end:\n{assembly}"
    );
    assert!(
        assembly.contains(&format!("\tb\t{inner_continue}\n")),
        "continue must target the innermost loop bottom:\n{assembly}"
    );
    assert!(
        assembly.contains(&format!("\tb\t{inner_top}\n"))
            && assembly.contains(&format!("{inner_end}:\n")),
        "inner loop must branch back to its own top:\n{assembly}"
    );
}

#[test]
fn update_expressions_emit_increment_and_decrement() {
    let assembly = emit(
        r#"import { Console } from "std/process"

function count(): void {
  let i = 0
  for (; i < 3; i++) {
    i++
  }
  let j = 3
  while (j > 0) {
    j--
  }
}
"#,
    );

    assert!(
        assembly.contains("\tadd\tx0, x0, #1\n"),
        "missing increment:\n{assembly}"
    );
    assert!(
        assembly.contains("\tsub\tx0, x0, #1\n"),
        "missing decrement:\n{assembly}"
    );
}

#[test]
fn compound_assignment_emits_the_underlying_binary_operator() {
    let assembly = emit(
        r#"import { Console } from "std/process"

function count(): void {
  let total = 0
  total += 2
  total -= 1
}
"#,
    );

    assert!(
        assembly.contains("\tadd\tx0, x0, x1\n"),
        "missing += lowering:\n{assembly}"
    );
    assert!(
        assembly.contains("\tsub\tx0, x0, x1\n"),
        "missing -= lowering:\n{assembly}"
    );
}

#[test]
fn break_outside_a_loop_is_rejected() {
    let diagnostics = errors(
        r#"function count(): void {
  break
}
"#,
    );
    assert!(
        diagnostics.contains("循环外"),
        "expected a break diagnostic, got:\n{diagnostics}"
    );
}

#[test]
fn continue_outside_a_loop_is_rejected() {
    let diagnostics = errors(
        r#"function count(): void {
  continue
}
"#,
    );
    assert!(
        diagnostics.contains("循环外"),
        "expected a continue diagnostic, got:\n{diagnostics}"
    );
}

/// Returns the name of the label definition with the given prefix. Label
/// definitions start at the beginning of a line; references are indented.
/// When several loops share the prefix, the last definition is the innermost
/// one because loops are emitted in source order.
fn label_of(assembly: &str, prefix: &str) -> String {
    let mut found: Option<String> = None;
    for line in assembly.lines() {
        if let Some(name) = line.strip_prefix(prefix) {
            let colon = name.find(':');
            if colon == Some(name.len().saturating_sub(1)) && !name[..name.len() - 1].is_empty() {
                found = Some(format!("{prefix}{}", &name[..name.len() - 1]));
            }
        }
    }
    found.unwrap_or_else(|| panic!("missing label definition `{prefix}`:\n{assembly}"))
}

/// Returns the first label definition with the given prefix. For nested
/// loops the inner loop is emitted first, so its labels come first.
fn first_label_of(assembly: &str, prefix: &str) -> String {
    for line in assembly.lines() {
        if let Some(name) = line.strip_prefix(prefix) {
            let colon = name.find(':');
            if colon == Some(name.len().saturating_sub(1)) && !name[..name.len() - 1].is_empty() {
                return format!("{prefix}{}", &name[..name.len() - 1]);
            }
        }
    }
    panic!("missing label definition `{prefix}`:\n{assembly}");
}
