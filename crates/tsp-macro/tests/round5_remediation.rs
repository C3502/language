//! Round-5 regression coverage across macro expansion, lowering and evaluation.

use tsp_diagnostics::render_all;
use tsp_ir::{lower_program, CoreExpr, CoreExprKind, CoreProgram, CoreStmt, CoreTarget};
use tsp_macro::{expand_model, EvalCapabilities, Evaluator, RuntimeValue};
use tsp_sema::{MemoryFs, SemanticModel};

fn lower(model: &SemanticModel) -> CoreProgram {
    assert!(
        !model.has_errors(),
        "{}",
        render_all(&model.diagnostics(), model.sources())
    );
    let program = lower_program(model);
    assert!(
        !program.diagnostics.has_errors(),
        "{:?}",
        program.diagnostics
    );
    program
}

fn single(text: &str) -> CoreProgram {
    lower(&SemanticModel::analyze_file("/project/main.tsp", text))
}

fn expanded(fs: &MemoryFs) -> CoreProgram {
    let initial = SemanticModel::analyze_project("/project/main.tsp", fs);
    let expanded = expand_model(&initial);
    assert!(
        !expanded.has_errors(),
        "{}",
        render_all(&expanded.all_diagnostics(), expanded.model.sources())
    );
    lower(&expanded.model)
}

fn main_returns(program: &CoreProgram, value: RuntimeValue) {
    let mut eval = Evaluator::with_capabilities(program, EvalCapabilities::compile_time());
    assert_eq!(eval.call_function_by_name("main", vec![]).unwrap(), value);
}

#[test]
fn failed_module_and_global_initializers_do_not_run_twice() {
    let mut program = single(
        r#"
import { Console } from "std/process";
function broken(): Int {
  Console.info("global");
  return 1 / 0;
}
const brokenGlobal: Int = broken();
"#,
    );
    let global = program
        .globals
        .iter()
        .find(|g| g.name == "brokenGlobal")
        .unwrap();
    let expr = CoreExpr {
        kind: CoreExprKind::Global(global.id),
        ty: global.ty,
        span: global.init.as_ref().unwrap().span,
    };
    let module_idx = program
        .modules
        .iter()
        .position(|module| module.id == program.entry)
        .unwrap();
    // Exercise the global cache independently of the enclosing module cache.
    program.modules[module_idx]
        .globals
        .retain(|id| *id != global.id);
    let mut eval = Evaluator::new(&program);
    let one = eval.eval_expr_in_module(program.entry, &expr).unwrap_err();
    let two = eval.eval_expr_in_module(program.entry, &expr).unwrap_err();
    assert_eq!(one.to_string(), two.to_string());
    assert_eq!(eval.output(), ["global"]);

    let program =
        single("import { Console } from \"std/process\"; Console.info(\"module\"); 1 / 0;");
    let mut eval = Evaluator::new(&program);
    let one = eval.run_module_init(program.entry).unwrap_err();
    let two = eval.run_module_init(program.entry).unwrap_err();
    assert_eq!(one.to_string(), two.to_string());
    assert_eq!(eval.output(), ["module"]);
}

#[test]
fn optional_overload_parameters_need_no_argument() {
    let program = single(
        r#"
class C {
  select(x: String): Int { return 99; }
  select(x?: Int): Int { return 42; }
}
function main(): Int { return new C().select(); }
"#,
    );
    assert!(program.functions.iter().any(|func| {
        func.name == "select"
            && func
                .params
                .iter()
                .any(|param| param.is_optional && param.default.is_none())
    }));
    main_returns(&program, RuntimeValue::Int(42));
}

#[test]
fn a_match_arm_yields_its_value_without_repeating_side_effects() {
    let program = single(
        r#"
let effects: Int = 0;
function next(): Int { effects += 1; return 41; }
function main(): Int {
  const value: Int = match (true) { _ => { yield next(); } };
  return value + effects;
}
"#,
    );
    main_returns(&program, RuntimeValue::Int(42));
}

#[test]
fn nominal_overloads_dispatch_to_base_when_override_does_not_match() {
    let program = single(
        r#"
class A { tagA: Int = 1; }
class B { tagB: Int = 2; }
interface I { tagB: Int; }
class Impl extends B implements I {}
enum Choice { Value(Int), Other() }
class Base {
  foo(x: A): Int { return 1; }
  foo(x: B): Int { return 20; }
  bar(x: I): Int { return 3; }
  bar(x: Choice): Int { return 4; }
}
class Sub extends Base { foo(x: A): Int { return 15; } }
function main(): Int {
  const sub = new Sub();
  return sub.foo(new A()) + sub.foo(new B()) + sub.bar(new Impl()) + sub.bar(Choice.Value(7));
}
"#,
    );
    main_returns(&program, RuntimeValue::Int(42));
}

#[test]
fn interface_defaults_are_materialized_by_overload_and_inherited() {
    let program = single(
        r#"
interface Behavior {
  pick(x: Int): Int { return 40; }
  pick(x: String): Int { return 99; }
}
class Base implements Behavior { pick(x: String): Int { return 2; } }
class Sub extends Base {}
function main(): Int {
  const b: Behavior = new Sub();
  return b.pick(1) + b.pick("text");
}
"#,
    );
    let base = program
        .classes
        .iter()
        .find(|class| class.name == "Base")
        .unwrap();
    assert_eq!(base.default_methods.len(), 1);
    main_returns(&program, RuntimeValue::Int(42));
}

#[test]
fn super_member_get_set_and_compound_keep_the_direct_receiver() {
    let program = single(
        r#"
class Base {
  n: Int = 0;
  get x(): Int { return this.n; }
  set x(x: Int) { this.n = x; }
}
class Sub extends Base {
  set x(x: Int) { this.n = 100 + x; }
  change(): Int { super.x = 40; super.x += 2; return super.x; }
}
class Leaf extends Sub {}
function main(): Int { return new Leaf().change(); }
"#,
    );
    let method = program
        .functions
        .iter()
        .find(|func| func.name == "change")
        .unwrap();
    let assignments = method
        .body
        .iter()
        .filter_map(|stmt| match stmt {
            CoreStmt::Expr(CoreExpr {
                kind: CoreExprKind::BlockExpr { stmts, .. },
                ..
            }) => Some(stmts),
            _ => None,
        })
        .flatten()
        .filter_map(|stmt| match stmt {
            CoreStmt::Assign {
                target: CoreTarget::Member { object, .. },
                ..
            } => Some(object),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(assignments.len(), 2, "{:?}", method.body);
    assert!(assignments
        .iter()
        .all(|expr| matches!(expr.kind, CoreExprKind::Super)));
    main_returns(&program, RuntimeValue::Int(42));
}

#[test]
fn default_import_and_named_reexports_keep_original_runtime_bindings() {
    let fs = MemoryFs::new()
        .with(
            "/project/main.tsp",
            r#"
import first from "./default-dep";
import { alias, make, Box, Kind } from "./reexport";
function main(): Int {
  if (Kind.One == Kind.One) { return first + alias + make() + new Box().value + 1; }
  return 0;
}
"#,
        )
        .with("/project/default-dep.tsp", "export default 21;")
        .with(
            "/project/dep.tsp",
            r#"
export const x: Int = 10;
export function f(): Int { return 5; }
export class B { value: Int = 5; }
export enum E { One = 1 }
"#,
        )
        .with(
            "/project/reexport.tsp",
            r#"export { x as alias, f as make, B as Box, E as Kind } from "./dep";"#,
        );
    let program = lower(&SemanticModel::analyze_project("/project/main.tsp", &fs));
    let reexport = program
        .modules
        .iter()
        .find(|m| m.path.ends_with("/reexport.tsp"))
        .unwrap();
    let dep = program
        .modules
        .iter()
        .find(|m| m.path.ends_with("/dep.tsp"))
        .unwrap();
    for (alias, original) in [("alias", "x"), ("make", "f"), ("Box", "B"), ("Kind", "E")] {
        let forwarded = reexport
            .exports
            .iter()
            .find(|item| item.name == alias)
            .unwrap();
        let actual = dep
            .exports
            .iter()
            .find(|item| item.name == original)
            .unwrap();
        assert_eq!(forwarded.symbol, actual.symbol);
    }
    main_returns(&program, RuntimeValue::Int(42));
}

#[test]
fn top_level_using_orders_global_assignments_and_unwinds_in_reverse() {
    let program = single(
        r#"
let log: String = "first";
class Resource {
  name: String;
  constructor(name: String) { this.name = name; log += ":" + name; }
  dispose(): void { log += ":dispose-" + this.name; }
}
using r = new Resource("r");
const x: Int = 42;
log += ":" + x.toString();
using s = new Resource("s");
log += ":last";
function main(): String { return log; }
"#,
    );
    let x = program.globals.iter().find(|g| g.name == "x").unwrap();
    assert!(x.init.is_none());
    let entry = program.module(program.entry).unwrap();
    let r = program.globals.iter().find(|g| g.name == "r").unwrap();
    assert!(entry
        .init_stmts
        .iter()
        .any(|stmt| matches!(stmt, CoreStmt::Block(stmts)
        if matches!(stmts.as_slice(), [
            CoreStmt::Assign { target: CoreTarget::Global(resource), .. },
            CoreStmt::Try { body, .. },
        ] if *resource == r.id && body.iter().any(|stmt| matches!(stmt,
            CoreStmt::Assign { target: CoreTarget::Global(id), .. } if *id == x.id
        ))))));
    main_returns(
        &program,
        RuntimeValue::String("first:r:42:s:last:dispose-s:dispose-r".into()),
    );
}

#[test]
fn top_level_await_using_awaits_acquisition_and_disposes_on_later_failure() {
    let program = single(
        r#"
import type { Promise } from "std/async";
import { Console } from "std/process";
class Resource {
  async dispose(): Promise<void> { Console.info("dispose"); }
}
async function acquire(): Promise<Resource> {
  Console.info("acquire");
  return new Resource();
}
await using resource = acquire();
const x: Int = 42;
Console.info(x.toString());
const broken: Int = 1 / 0;
"#,
    );
    let mut eval = Evaluator::new(&program);
    assert!(eval.run_module_init(program.entry).is_err());
    assert!(eval.run_module_init(program.entry).is_err());
    assert_eq!(eval.output(), ["acquire", "42", "dispose"]);
}

#[test]
fn quotes_link_default_imports_named_reexports_and_private_generic_types() {
    let fs = MemoryFs::new()
        .with("/project/main.tsp", r#"
import { gen } from "./macros";
@gen
function generated(): Int { return 0; }
function main(): Int { return generated(); }
"#)
        .with("/project/macros.tsp", r#"
import { FunctionDeclaration, Node } from "std/ast";
import helper from "./dep";
export { original as extra } from "./dep";
import { original as renamed } from "./dep";
type Value<T> = T;
interface Shape { value: Int; }
class C implements Shape { value: Int = 2; }
export macro gen(f: FunctionDeclaration): Node {
  return quote {
    function ${f.getIdentifier()?.getName() ?? ""}(): Int {
      const value: Value<Int> = helper();
      const shape: Shape = new C();
      return value + shape.value + extra() + renamed();
    }
  }
}
"#)
        .with("/project/dep.tsp", "export default function inner(): Int { return 20; } export function original(): Int { return 10; }");
    main_returns(&expanded(&fs), RuntimeValue::Int(42));
}

#[test]
fn quotes_preserve_module_variables_and_hygienize_nested_bindings_and_free_initializers() {
    let fs = MemoryFs::new().with(
        "/project/main.tsp",
        r#"
import { Node } from "std/ast";
let value: Int = 38;
function helper(): Int { return value; }
type Private<T> = T;
macro declare(n: Node): Node {
  return quote { export const exportedValue: Int = 1; }
}
macro bind(n: Node): Node {
  return quote {
    const [a, [b, c]]: [Int, [Int, Int]] = [1, [2, 3]];
    const k: Private<Int> = helper();
    return k + a + b + c + exportedValue;
  }
}
@declare
const placeholder = 0;
function main(): Int {
  const helper = () => 99;
  const a = 100;
  const b = 100;
  const c = 100;
  @bind
  const unused = 0;
}
"#,
    );
    main_returns(&expanded(&fs), RuntimeValue::Int(45));
}

#[test]
fn evaluator_uses_static_method_slots_with_virtual_overrides() {
    let program = single(include_str!("fixtures/method_overload_slots.tsp"));
    let mut eval = Evaluator::new(&program);
    eval.run_module_init(program.entry).unwrap();
    assert_eq!(
        eval.output(),
        ["2", "1", "1", "20", "1", "5", "4", "6", "7", "8", "9", "10", "11"]
    );
}

#[test]
fn quoted_members_stay_literal_but_initializers_and_bodies_resolve_free_references() {
    let fs = MemoryFs::new()
        .with(
            "/project/macros.tsp",
            r#"
import { Node } from "std/ast";
const x: Int = 99;
const y: Int = 98;
const z: Int = 97;
const read: Int = 96;
function helper(): Int { return 12; }
export macro add(node: Node): Node {
  return quote {
    export class Box {
      x = 10;
      y = helper()
      z: Int = 20;
      read<T>(value: T): Int { return helper(); }
    }
  }
}
"#,
        )
        .with(
            "/project/main.tsp",
            r#"
import { add } from "./macros";
function helper(): Int { return 99; }
@add
class Placeholder {}
function main(): Int {
  const b = new Box();
  return b.x + b.y + b.z + b.read<Int>(0);
}
"#,
        );
    main_returns(&expanded(&fs), RuntimeValue::Int(54));
}

#[test]
fn quote_resolves_local_named_export_aliases_in_both_namespaces() {
    let fs = MemoryFs::new()
        .with(
            "/project/macros.tsp",
            r#"
import { FunctionDeclaration, Node } from "std/ast";
const Secret: Int = 7;
export { Secret as Ex };
type Boxed<T> = T;
export { Boxed as Wrap };
export macro gen(f: FunctionDeclaration): Node {
  return quote {
    function ${f.getIdentifier()?.getName() ?? ""}(): Int {
      const n: Wrap<Int> = Ex;
      return n;
    }
  }
}
"#,
        )
        .with(
            "/project/main.tsp",
            r#"
import { gen } from "./macros";
const Ex: Int = 99;
type Wrap<T> = String;
@gen
function generated(): Int { return 0; }
function main(): Int { return generated(); }
"#,
        );
    main_returns(&expanded(&fs), RuntimeValue::Int(7));
}

#[test]
fn match_pattern_scope_does_not_capture_tuple_labels_or_later_references() {
    let fs = MemoryFs::new().with(
        "/project/main.tsp",
        r#"
import { FunctionDeclaration, Node } from "std/ast";
const b: Int = 5;
const first: Int = 99;
macro gen(f: FunctionDeclaration): Node {
  return quote {
    function ${f.getIdentifier()?.getName() ?? ""}(): Int {
      const flag: Boolean = true;
      const v = match (flag) {
        b if (b) => match (3) { (n: Int) => n + 1 },
        _ => 0
      };
      const t: [first: Int, b: Int] = [1, 2];
      return v + t[1] + b;
    }
  }
}
@gen
function main(): Int { return 0; }
"#,
    );
    let initial = SemanticModel::analyze_project("/project/main.tsp", &fs);
    let expanded = expand_model(&initial);
    assert!(
        !expanded.has_errors(),
        "{}",
        render_all(&expanded.all_diagnostics(), expanded.model.sources())
    );
    let entry = expanded
        .model
        .modules()
        .module(expanded.model.modules().entry);
    assert!(expanded
        .model
        .sources()
        .get(entry.source_id)
        .text()
        .contains("[first: Int, b: Int]"));
    main_returns(&lower(&expanded.model), RuntimeValue::Int(11));
}

#[test]
fn sibling_quotes_share_private_module_bindings_without_capturing_the_caller() {
    let fs = MemoryFs::new().with(
        "/project/main.tsp",
        r#"
import { FunctionDeclaration, Node } from "std/ast";
macro gen(fn: FunctionDeclaration): Node[] {
  return [quote { const x: Int = 7; },
          quote { function ${fn.getIdentifier()?.getName() ?? ""}(): Int { return x; } }];
}
const x: Int = 5;
@gen
function foo(): Int { return 0; }
function main(): Int { return foo() + x; }
"#,
    );
    main_returns(&expanded(&fs), RuntimeValue::Int(12));
}

#[test]
fn sibling_quotes_isolate_private_types_and_declarations_and_preserve_spliced_names() {
    let fs = MemoryFs::new().with(
        "/project/main.tsp",
        r#"
import { FunctionDeclaration, Identifier, Node } from "std/ast";
const value: Int = 99;
const Item: Int = 99;
class Box {}
interface Shape {}
type NumberAlias = String;
enum Tag { Unrelated() }
function read(): Int { return 99; }
let offset: Int = 99;
macro gen(f: FunctionDeclaration): Node[] {
  const prefix = Identifier.create("compute", false);
  return [
    quote { function ${prefix}${f.getIdentifier()?.getName() ?? ""}Value(): Int {
      const value = Tag.Item(read(new Box()));
      return match (value) { Tag.Item(n) => n + offset };
    } },
    quote { type NumberAlias = Int; interface Shape { value: Int; } },
    quote { class Box implements Shape { value: NumberAlias = 7; } },
    quote { enum Tag { Item(Int) } function read(b: Shape): Int { return b.value; } },
    quote { let offset: Int = 3; }
  ];
}
@gen
function Boxed(): Int { return 0; }
function main(): Int { return computeBoxedValue() + offset; }
"#,
    );
    main_returns(&expanded(&fs), RuntimeValue::Int(109));
}
