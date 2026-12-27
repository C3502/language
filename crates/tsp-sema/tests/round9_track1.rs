//! Round-9 Track-1 constructor-interface regressions.

use tsp_diagnostics::render_all;
use tsp_sema::check_file;

fn check(source: &str, should_error: bool) {
    let result = check_file("/entry.tsp", source);
    let diagnostics = result.all_diagnostics();
    let rendered = render_all(&diagnostics, &result.analysis.sources);
    assert_eq!(
        result.has_errors(),
        should_error,
        "{rendered}\nSOURCE:\n{source}"
    );
}

#[test]
fn construct_signature_values_are_callable_with_and_without_new() {
    check(
        r#"
class C { constructor(x: Int) {} }
interface Ctor { new (x: Int): C }
function take(ctor: Ctor, x: Int): C { return ctor(x) }
const alias: Ctor = C
function run(): C { return new alias(1) }
const direct: Ctor = C
const a = direct(2)
const b = new direct(3)
"#,
        false,
    );
}

#[test]
fn generic_constructor_interfaces_alpha_rename_and_infer() {
    check(
        r#"
class Box<T> { value: T; constructor(value: T) { this.value = value } }
interface BoxCtor<T> { new (value: T): Box<T> }
const ints: BoxCtor<Int> = Box
const strings: BoxCtor<String> = Box
function makeInt(c: BoxCtor<Int>): Box<Int> { return c(1) }
function makeString(c: BoxCtor<String>): Box<String> { return new c("ok") }
const i = makeInt(Box)
const s = makeString(Box)
"#,
        false,
    );
    check(
        r#"
class Box<T> { constructor(value: T) {} }
interface BoxCtor<T> { new (value: T): Box<T> }
const bad: BoxCtor<Int> = Box
const wrong = bad("no")
"#,
        true,
    );
}

#[test]
fn inaccessible_and_abstract_constructors_are_rejected_indirectly() {
    check(
        r#"
abstract class Abstract { constructor() {} }
interface Ctor { new (): Abstract }
const a: Ctor = Abstract
"#,
        true,
    );
    check(
        r#"
class Private { private constructor() {} }
interface Ctor { new (): Private }
const p: Ctor = Private
"#,
        true,
    );
    check(
        r#"
class Protected { protected constructor() {} }
interface Ctor { new (): Protected }
const p: Ctor = Protected
"#,
        true,
    );
    check(
        r#"
class Base { protected constructor() {} }
class Derived extends Base { constructor() { super() } }
const d = new Derived()
"#,
        false,
    );
}

#[test]
fn construct_interface_checks_static_side_members_and_inheritance() {
    check(
        r#"
class C {
  constructor() {}
  static make(): C { return new C() }
  static count: Int = 1
}
interface Ctor {
  new (): C
  make(): C
  count: Int
}
const c: Ctor = C
const made = c.make()
const count: Int = c.count
"#,
        false,
    );
    check(
        r#"
class C { constructor() {} }
interface Ctor { new (): C; make(): C }
const c: Ctor = C
"#,
        true,
    );
    check(
        r#"
class Base {
  static make(): Base { return new Base() }
  constructor() {}
}
class Derived extends Base { constructor() { super() } }
interface Ctor { new (): Derived; make(): Base }
const c: Ctor = Derived
"#,
        false,
    );
    check(
        r#"
class C { constructor() {} static readonly value: Int = 1 }
interface Ctor { new (): C; value: Int }
const c: Ctor = C
c.value = 2
"#,
        true,
    );
    check(
        r#"
class C {
  constructor() {}
  static make(x: Int): C { return new C() }
  static make(x: String): C { return new C() }
}
interface Ctor {
  new (): C
  make(x: Int): C
  make(x: String): C
}
const c: Ctor = C
"#,
        false,
    );
    check(
        r#"
class C { constructor() {} }
interface Ctor { new (): C; make?(x: Int): C }
const c: Ctor = C
"#,
        false,
    );
    check(
        r#"
class C { constructor() {} static value: Int = 1 }
interface Ctor { new (): C; readonly value: Int }
const c: Ctor = C
"#,
        false,
    );
}
