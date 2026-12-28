use super::common::*;

#[test]
fn static_typeof_preserves_value_and_callable_types() {
    let output = check_clean(
        r#"
function fn(x: Int) { return x.toString() }
function coerce(x: Int): String { return x.toString() }
function coerce(x: String): Int { return x.length }
function identity<T>(x: T): T { return x }
class Box<T> {
  constructor(public item: T) {}
  get value(): T { return this.item }
  getItem(): T { return this.item }
  get inferredValue() { return this.item }
  inferredItem() { return this.item }
  static inferredParse(x: Int) { return x.toString() }
  static parse(x: Int): String { return x.toString() }
  static parse(x: String): Int { return x.length }
}
const ten = 10
const box = new Box<Int>(ten)
type F = typeof fn
type Literal = typeof ten
type Overloads = typeof coerce
type Generic = typeof identity
type Getter = typeof box.value
type Method = typeof box.getItem
type Static = typeof Box.parse
type InferredGetter = typeof box.inferredValue
type InferredMethod = typeof box.inferredItem
type InferredStatic = typeof Box.inferredParse
type Ctor = typeof Box
const f: F = fn
const literal: Literal = 10
const overloaded: Overloads = coerce
const generic: Generic = identity
const getter: Getter = box.value
const method: Method = box.getItem
const staticMethod: Static = Box.parse
const inferredGetter: InferredGetter = box.inferredValue
const inferredMethod: InferredMethod = box.inferredItem
const inferredStatic: InferredStatic = Box.inferredParse
const ctor: Ctor = Box
function choose(f: F): String { return f(20) }
const callbackResult = choose(f)
const overloadResult = overloaded("tsp")
const genericResult = generic<Int>(1)
const methodResult = method()
const staticResult = staticMethod(1)
const inferredMethodResult = inferredMethod()
const inferredStaticResult = inferredStatic(1)
const newBox = new ctor<Int>(1)
"#,
    );
    assert_literal_int(&output, "literal", 10);
    let int = output.world.arena.well_known().int;
    let string = output.world.arena.well_known().string;
    for name in [
        "getter",
        "overloadResult",
        "genericResult",
        "methodResult",
        "inferredGetter",
        "inferredMethodResult",
    ] {
        assert_nominal_type(&output, name, int);
    }
    for name in ["callbackResult", "staticResult", "inferredStaticResult"] {
        assert_nominal_type(&output, name, string);
    }
    assert!(
        matches!(output.world.arena.get(binding_type(&output, "overloaded")), Type::OverloadSet(sigs) if sigs.len() == 2)
    );
    assert!(
        matches!(output.world.arena.get(binding_type(&output, "generic")), Type::Callable(sig) if sig.type_params.len() == 1)
    );
    assert_eq!(
        output.world.arena.get(binding_type(&output, "ctor")),
        &Type::ConstructorOf(entry_symbol(&output, "Box"))
    );
}

#[test]
fn static_typeof_rejects_symbols_without_a_readable_value() {
    let output = check_with_error("interface OnlyType {}\ntype T = typeof OnlyType", "E2103");
    assert!(
        render_output(&output).contains("`typeof` cannot be applied to `OnlyType`: not a value")
    );
    let output = check_with_error(
        r#"
class C { set value(x: Int) {} }
const c = new C()
const x: typeof c.value = 123
"#,
        "E2103",
    );
    assert!(render_output(&output).contains("`value` is not a readable member"));
}

#[test]
fn macro_context_accessor_is_rejected_outside_macro_bodies() {
    let output = check_with_error(
        r#"
import { useMacroContext } from "std/ast"
export function outside(): void {
  const context = useMacroContext()
  const alias = useMacroContext
  context
  alias
}
"#,
        "E3072",
    );
    assert_eq!(
        output
            .all_diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E3072"))
            .count(),
        2,
        "{}",
        render_output(&output)
    );

    let aliased = check_with_error(
        r#"
import { useMacroContext as access } from "std/ast"
export function outside(): void {
  access()
}
"#,
        "E3072",
    );
    assert!(render_output(&aliased).contains("only available inside a macro body"));

    let qualified = check_with_error(
        r#"
import * as ast from "std/ast"
export function outside(): void {
  ast.useMacroContext()
}
"#,
        "E3072",
    );
    assert!(render_output(&qualified).contains("only available inside a macro body"));
}

#[test]
fn macro_context_accessor_is_allowed_in_macro_bodies_and_closures() {
    check_clean(
        r#"
import { FunctionDeclaration, useMacroContext } from "std/ast"
macro inspect(fn: FunctionDeclaration): FunctionDeclaration {
  const context = useMacroContext()
  const access = () => useMacroContext()
  context
  access
  return fn
}
"#,
    );
}

#[test]
fn anonymous_default_class_members_are_semantically_checked() {
    let output = check_with_error(
        r#"
import { FunctionDeclaration, Node } from "std/ast"

macro wrongKind(fn: FunctionDeclaration): Node {
  return fn
}

export default class {
  value: Int = "wrong"
  @wrongKind
  annotated: Node
}
"#,
        "E3055",
    );
    let diagnostics = render_output(&output);
    assert!(diagnostics.contains("expected `Int`"), "{diagnostics}");
    assert!(
        diagnostics.contains("E3058") && diagnostics.contains("no matching call to `wrongKind`"),
        "{diagnostics}"
    );
}
