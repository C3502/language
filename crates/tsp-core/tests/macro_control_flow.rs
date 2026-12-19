use tsp::ast::*;

fn messages(diagnostics: &[tsp::Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn expand_ok(source: &str) -> SourceFile {
    tsp::expand(source).unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)))
}

fn class_names(file: &SourceFile) -> Vec<&str> {
    file.statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn for_loops_update_operators_compound_assignment_and_arrays_work_in_macros() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration, FunctionDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Generate(node: FunctionDeclaration) {
  const names: String[] = []
  for (let i: Int = 0; i < 10; i++) {
    names.push(`Item${i}`)
  }

  let total: Int = 0
  for (let index: Int = 0; index < 5; ++index) {
    total += index
  }
  const postfix: Int = total++
  const prefix: Int = ++total
  const decrementOld: Int = total--
  const decrementNew: Int = --total

  let whileSum: Int = 0
  let w: Int = 5
  while (w > 0) {
    whileSum += w
    w--
  }

  let doSum: Int = 0
  let d: Int = 0
  do {
    d++
    doSum += d
  } while (d < 4)

  let forOfSum: Int = 0
  const collected: Int[] = []
  for (const value of [1, 2, 3, 4]) {
    if (value === 2) { continue }
    if (value === 4) { break }
    forOfSum += value
    collected.push(value * 10)
  }
  const mapped = collected.map((value) => value + 1)
  const joined: String = mapped.join("-")
  const suffix = `${joined}:${total}:${postfix}:${prefix}:${decrementOld}:${decrementNew}:${whileSum}:${doSum}:${forOfSum}`
  const selected = names.length === 10 && suffix === "11-31:10:10:12:12:10:15:10:4" && names[9] === "Item9" ? "LoopVerified" : "LoopBroken"

  const result: ClassDeclaration[] = []
  for (let i: Int = 0; i < names.length; i++) {
    result.push(ClassDeclaration.create(Identifier.create(names[i]), []))
  }
  result.push(ClassDeclaration.create(Identifier.create(selected), []))
  return result
}

@Generate
function original() {}
"#,
    );
    let classes = class_names(&expanded);
    let expected_items: Vec<String> = (0..10).map(|index| format!("Item{index}")).collect();
    for (index, name) in expected_items.iter().enumerate() {
        assert_eq!(classes[index], name.as_str());
    }
    assert_eq!(classes.len(), 11, "{classes:?}");
    assert_eq!(classes[10], "LoopVerified");
}

#[test]
fn for_loop_without_body_statements_and_nested_loops_work() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration {
  let count: Int = 0
  for (let i: Int = 0; i < 10; i++) {}
  for (let i: Int = 0; i < 3; i++) {
    for (let j: Int = 0; j < 3; j++) {
      count += 1
    }
  }
  const chosen = count === 9 ? "NestedLoops" : "Broken"
  return ClassDeclaration.create(Identifier.create(chosen), [])
}

@Generate
class Original {}
"#,
    );
    assert_eq!(class_names(&expanded), ["NestedLoops"]);
}

#[test]
fn while_do_while_and_break_continue_cover_nested_control_flow() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration {
  let sum: Int = 0
  let outer: Int = 0
  while (outer < 4) {
    outer++
    if (outer === 2) { continue }
    if (outer === 4) { break }
    let inner: Int = 0
    do {
      inner++
      if (inner === 2) { continue }
      sum += inner
    } while (inner < 3)
  }
  const chosen = sum === 8 ? "FlowVerified" : "FlowBroken"
  return ClassDeclaration.create(Identifier.create(chosen), [])
}

@Generate
class Original {}
"#,
    );
    assert_eq!(class_names(&expanded), ["FlowVerified"]);
}

#[test]
fn array_helpers_push_join_map_filter_reduce_and_length_work() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration {
  const values: Int[] = []
  values.push(1, 2, 3)
  values.unshift(0)
  const last = values.pop()
  const first = values.shift()
  const joined = values.join(":")
  const mapped = values.map((value) => value * 2)
  const filtered = mapped.filter((value) => value > 2)
  const sum = filtered.reduce((accumulator, value) => accumulator + value, 0)
  const found = values.includes(2)
  const index = values.indexOf(2)
  const reversed = values.slice().reverse()
  const chosen = values.length === 2 && last === 3 && first === 0 && joined === "1:2" && sum === 4 && found && index === 1 && reversed[0] === 2 && reversed[1] === 1 ? "ArrayVerified" : "ArrayBroken"
  return ClassDeclaration.create(Identifier.create(chosen), [])
}

@Generate
class Original {}
"#,
    );
    assert_eq!(class_names(&expanded), ["ArrayVerified"]);
}

#[test]
fn template_literals_conditionals_and_compound_assignments_cover_all_operators() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration {
  let x: Int = 2
  x += 3
  x -= 1
  x *= 4
  x /= 2
  x %= 5
  x **= 2
  let bits: Int = 10
  bits &= 6
  bits |= 1
  bits ^= 2
  bits <<= 1
  bits >>= 1
  bits >>>= 1
  let maybe: Int | undefined = undefined
  maybe ??= 7
  let logic: Int = 0
  logic ||= 5
  logic &&= 9
  const label = `Ops:${x}:${bits}:${maybe}:${logic}`
  const chosen = x === 9 && bits === 0 && maybe === 7 && logic === 9 && label === "Ops:9:0:7:9" ? "OpsVerified" : "OpsBroken"
  return ClassDeclaration.create(Identifier.create(chosen), [])
}

@Generate
class Original {}
"#,
    );
    assert_eq!(class_names(&expanded), ["OpsVerified"]);
}

#[test]
fn infinite_loops_are_stopped_by_the_macro_step_budget() {
    let diagnostics = tsp::expand(
        r#"
import type { ClassDeclaration } from "std/ast"

macro Spin(target: ClassDeclaration): ClassDeclaration {
  while (true) {}
  return target
}

@Spin
class Original {}
"#,
    )
    .expect_err("infinite macro loop must hit the step budget");
    let text = messages(&diagnostics);
    assert!(text.contains("execution budget"), "{text}");
}

#[test]
fn primitive_to_string_methods_work_in_macro_loops() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier, StringLiteral } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration[] {
  const result: ClassDeclaration[] = []
  for (let i: Int = 10; i < 16; i++) {
    const literal = StringLiteral.create(i.toString())
    const label = `Item_${i.toString()}_${i.toString(16)}_${true.toString()}_${(42).toString()}_${"abc".toString()}`
    result.push(ClassDeclaration.create(Identifier.create(label), []))
    result.push(ClassDeclaration.create(Identifier.create(
      literal.toString() === "\"" + i.toString() + "\"" ? "LiteralOk" : "LiteralBroken",
    ), []))
  }
  return result
}

@Generate
class Original {}
"#,
    );
    assert_eq!(
        class_names(&expanded),
        [
            "Item_10_a_true_42_abc",
            "LiteralOk",
            "Item_11_b_true_42_abc",
            "LiteralOk",
            "Item_12_c_true_42_abc",
            "LiteralOk",
            "Item_13_d_true_42_abc",
            "LiteralOk",
            "Item_14_e_true_42_abc",
            "LiteralOk",
            "Item_15_f_true_42_abc",
            "LiteralOk",
        ]
    );
}
