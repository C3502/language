use std::path::Path;
use tsp_backend_native::emit_module;

fn emit(source: &str) -> String {
    emit_module(source, Path::new("in-memory-test.tsp")).unwrap()
}

fn errors(source: &str) -> String {
    match emit_module(source, Path::new("in-memory-test.tsp")) {
        Ok(ir) => panic!("expected a diagnostic, got LLVM IR:\n{ir}"),
        Err(diagnostics) => diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

#[test]
fn emits_hello_world() {
    let ir = emit(
        r#"import { Console } from "std/process"

Console.info("Hello, world!")
"#,
    );

    assert!(
        ir.contains("define i64 @tsp_main()"),
        "missing entry point:\n{ir}"
    );
    assert!(ir.contains("call i32 @puts("), "missing puts call:\n{ir}");
    assert!(
        ir.contains("call void @tsp_console_info("),
        "missing console log call:\n{ir}"
    );
}

#[test]
fn for_loop_emits_a_bounded_terminating_layout() {
    let ir = emit(
        r#"import { Console } from "std/process"

function count(): void {
  for (let i = 0; i < 3; i = i + 1) {
    Console.info("tick")
  }
}
count()
"#,
    );

    let top = label_of(&ir, "for_top_");
    let end = label_of(&ir, "for_end_");
    let continue_label = label_of(&ir, "for_continue_");

    assert!(
        ir.contains(&format!("{continue_label}:\n")),
        "missing continue label:\n{ir}"
    );
    assert!(
        ir.contains(&format!("  br label %{top}\n{end}:\n")),
        "loop must branch back to the top exactly once:\n{ir}"
    );
    assert!(
        ir.contains(&format!("label %{end}\n")),
        "false condition must exit the loop:\n{ir}"
    );
    assert!(
        ir.contains("store i64 "),
        "update result must be written back to the local:\n{ir}"
    );
}

#[test]
fn while_loop_continue_jumps_to_the_loop_bottom() {
    let ir = emit(
        r#"import { Console } from "std/process"

function count(): void {
  let i = 0
  while (i < 3) {
    i = i + 1
    if (i == 2) {
      continue
    }
    Console.info("tick")
  }
}
count()
"#,
    );

    let top = label_of(&ir, "while_top_");
    let update = label_of(&ir, "while_update_");
    let end = label_of(&ir, "while_end_");

    assert!(
        ir.contains(&format!("  br label %{update}\n")),
        "continue must jump to the loop bottom:\n{ir}"
    );
    assert!(
        ir.contains(&format!("{update}:\n  br label %{top}\n{end}:\n")),
        "loop bottom must branch back to the top exactly once:\n{ir}"
    );
}

#[test]
fn break_jumps_to_the_innermost_loop_end() {
    let ir = emit(
        r#"import { Console } from "std/process"

function count(): void {
  for (let i = 0; i < 3; i = i + 1) {
    break
  }
}
count()
"#,
    );

    let end = label_of(&ir, "for_end_");
    assert!(
        ir.contains(&format!("  br label %{end}\n")),
        "break must jump to the loop end:\n{ir}"
    );
}

#[test]
fn nested_loops_resolve_break_and_continue_against_the_inner_loop() {
    let ir = emit(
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
grid()
"#,
    );

    let inner_top = last_label_of(&ir, "for_top_");
    let inner_end = first_label_of(&ir, "for_end_");
    let inner_continue = first_label_of(&ir, "for_continue_");

    assert!(
        ir.contains(&format!("  br label %{inner_end}\n")),
        "break must target the innermost loop end:\n{ir}"
    );
    assert!(
        ir.contains(&format!("  br label %{inner_continue}\n")),
        "continue must target the innermost loop bottom:\n{ir}"
    );
    assert!(
        ir.contains(&format!("  br label %{inner_top}\n"))
            && ir.contains(&format!("{inner_end}:\n")),
        "inner loop must branch back to its own top:\n{ir}"
    );
}

#[test]
fn update_expressions_emit_increment_and_decrement() {
    let ir = emit(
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
count()
"#,
    );

    assert!(
        ir.contains(" = add i64 ") && ir.contains(", 1\n"),
        "missing increment:\n{ir}"
    );
    assert!(
        ir.contains(" = sub i64 ") && ir.contains(", 1\n"),
        "missing decrement:\n{ir}"
    );
}

#[test]
fn compound_assignment_emits_the_underlying_binary_operator() {
    let ir = emit(
        r#"import { Console } from "std/process"

function count(): void {
  let total = 0
  total += 2
  total -= 1
}
count()
"#,
    );

    assert!(
        ir.contains(" = add i64 ") && ir.contains(", 2\n"),
        "missing += lowering:\n{ir}"
    );
    assert!(
        ir.contains(" = sub i64 ") && ir.contains(", 1\n"),
        "missing -= lowering:\n{ir}"
    );
}

#[test]
fn break_outside_a_loop_is_rejected() {
    let diagnostics = errors(
        r#"import { Console } from "std/process"

function count(): void {
  break
}
Console.info(count())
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
        r#"import { Console } from "std/process"

function count(): void {
  continue
}
Console.info(count())
"#,
    );
    assert!(
        diagnostics.contains("循环外"),
        "expected a continue diagnostic, got:\n{diagnostics}"
    );
}

#[test]
fn conditional_expression_lowers_to_a_branch() {
    let ir = emit(
        r#"import { Console } from "std/process"

function main(): void {
  let n = 7
  Console.info(n > 5 ? 100 : 200)
}
main()
"#,
    );

    assert!(
        ir.contains("cond_then_") && ir.contains("cond_else_") && ir.contains("cond_end_"),
        "missing conditional branch blocks:\n{ir}"
    );
    assert!(
        ir.contains("call void @tsp_console_info("),
        "missing call into the runtime:\n{ir}"
    );
    assert!(
        !ir.contains("unsupported"),
        "conditional should be supported:\n{ir}"
    );
}

#[test]
fn member_length_of_array_calls_the_length_helper() {
    let ir = emit(
        r#"import { Console } from "std/process"

function main(): void {
  let arr = [1, 2, 3]
  Console.info(arr.length)
}
main()
"#,
    );

    assert!(
        ir.contains("call i64 @tsp_array_length("),
        "array `.length` must call `@tsp_array_length`:\n{ir}"
    );
}

#[test]
fn member_length_of_string_calls_strlen() {
    let ir = emit(
        r#"import { Console } from "std/process"

function main(): void {
  Console.info("hello".length)
}
main()
"#,
    );

    assert!(
        ir.contains("call i64 @tsp_strlen("),
        "string `.length` must call `@tsp_strlen`:\n{ir}"
    );
}

#[test]
fn console_log_with_multiple_arguments_joins_with_spaces() {
    let ir = emit(
        r#"import { Console } from "std/process"

function main(): void {
  Console.info("a", 1, true)
}
main()
"#,
    );

    let log_calls = ir.matches("call void @tsp_console_info(").count();
    assert_eq!(
        log_calls, 1,
        "multi-arg Console.info must emit exactly one console log call:\n{ir}"
    );
    assert!(
        ir.contains("call ptr @tsp_string_concat("),
        "multi-arg Console.info must join arguments with the concat helper:\n{ir}"
    );
}

#[test]
fn console_log_with_no_arguments_prints_a_blank_line() {
    let ir = emit(
        r#"import { Console } from "std/process"

function main(): void {
  Console.info()
}
main()
"#,
    );

    assert!(
        ir.contains("call void @tsp_console_info(ptr @.tsp_empty_str)"),
        "no-arg Console.info must print an empty string line:\n{ir}"
    );
}

#[test]
fn array_push_calls_the_push_helper() {
    let ir = emit(
        r#"import { Console } from "std/process"

function main(): void {
  let p = [1]
  p.push(2)
}
main()
"#,
    );

    assert!(
        ir.contains("call ptr @tsp_array_push("),
        "array `.push` must call `@tsp_array_push`:\n{ir}"
    );
}

#[test]
fn for_of_walks_the_array_length_header() {
    let ir = emit(
        r#"import { Console } from "std/process"

function main(): void {
  let a = [1, 2, 3]
  for (let v of a) {
    Console.info(v)
  }
}
main()
"#,
    );

    assert!(
        ir.contains("call i64 @tsp_array_length("),
        "for-of must read the array length:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @tsp_array_index("),
        "for-of must load each element through `@tsp_array_index`:\n{ir}"
    );
    assert!(
        ir.contains("for_top_"),
        "for-of must emit a loop-top label:\n{ir}"
    );
}

fn label_of(ir: &str, prefix: &str) -> String {
    last_label_of(ir, prefix)
}

fn first_label_of(ir: &str, prefix: &str) -> String {
    for line in ir.lines() {
        if let Some(name) = line.strip_prefix(prefix) {
            let colon = name.find(':');
            if colon == Some(name.len().saturating_sub(1)) && !name[..name.len() - 1].is_empty() {
                return format!("{prefix}{}", &name[..name.len() - 1]);
            }
        }
    }
    panic!("missing label definition `{prefix}`:\n{ir}");
}

fn last_label_of(ir: &str, prefix: &str) -> String {
    let mut found: Option<String> = None;
    for line in ir.lines() {
        if let Some(name) = line.strip_prefix(prefix) {
            let colon = name.find(':');
            if colon == Some(name.len().saturating_sub(1)) && !name[..name.len() - 1].is_empty() {
                found = Some(format!("{prefix}{}", &name[..name.len() - 1]));
            }
        }
    }
    found.unwrap_or_else(|| panic!("missing label definition `{prefix}`:\n{ir}"))
}
