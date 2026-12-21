use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn enforces_private_and_protected_member_access() {
    resolve_ok(
        r#"
class Vault {
  private secret: Int = 1

  read(): Int {
    return this.secret + this["secret"]
  }
}

class Base {
  protected value: Int = 2
}

class Derived extends Base {
  read(): Int {
    return this.value
  }

  readOwn(other: Derived): Int {
    return other.value
  }
}
"#,
    );

    assert_code(
        r#"
class Vault {
  private secret: Int = 1
}

const vault: Vault = new Vault()
vault.secret
"#,
        "private-member-access",
    );
    assert_code(
        r#"
class Vault {
  private secret: Int = 1
}

const vault = new Vault()
vault["secret"]
"#,
        "private-member-access",
    );
    assert_code(
        r#"
class Vault {
  private secret: Int = 1
}

const vault = new Vault();
(vault as Vault).secret
"#,
        "private-member-access",
    );
    assert_code(
        r#"
class Base {
  protected value: Int = 1
}

const base: Base = new Base()
base.value
"#,
        "protected-member-access",
    );
    assert_code(
        r#"
class Base {
  protected value: Int = 1
}

class Derived extends Base {
  read(other: Base): Int {
    return other.value
  }
}
"#,
        "protected-member-access",
    );
}

#[test]
fn structural_casts_do_not_expose_nonpublic_class_members() {
    resolve_ok(
        r#"
class Vault {
  public label: String = "vault"
  private secret: String = "hidden"
}

const vault = new Vault()
const view = vault as { label: String }
const label: String = view.label
"#,
    );
    assert_code(
        r#"
class Vault {
  private secret: String = "hidden"
}
const vault = new Vault()
const view = vault as { secret: String }
"#,
        "impossible-cast",
    );
    assert_code(
        r#"
class Vault {
  protected secret: String = "hidden"
}
class Safe extends Vault {}
const safe = new Safe()
const view = safe as { secret?: String }
"#,
        "impossible-cast",
    );
}

#[test]
fn enforces_static_and_instance_member_placement() {
    resolve_ok(
        r#"
class Counter {
  static count: Int = 0
  value: Int = 0

  static reset(): void {
    Counter.count = 0
    this.count = 0
  }

  read(): Int {
    return this.value
  }
}

Counter.count
const counter = new Counter()
counter.value
"#,
    );
    resolve_ok(
        r#"
class Dual {
  static value: Int = 1
  value: Int = 2

  static readStatic(): Int {
    return Dual.value
  }

  readInstance(): Int {
    return this.value
  }
}

Dual.value
const dual = new Dual()
dual.value
"#,
    );

    assert_code(
        r#"
class Counter {
  value: Int = 0
}

Counter.value
"#,
        "instance-member-on-class",
    );
    assert_code(
        r#"
class Counter {
  static count: Int = 0
}

const counter = new Counter()
counter.count
"#,
        "static-member-on-instance",
    );
    assert_code(
        r#"
class Counter {
  value: Int = 0

  static reset(): void {
    this.value = 0
  }
}
"#,
        "instance-member-on-class",
    );
}

#[test]
fn enforces_constructor_and_class_visibility() {
    resolve_ok(
        r#"
class PrivateBox {
  private constructor() {}

  static create(): PrivateBox {
    return new PrivateBox()
  }
}

class Base {
  protected constructor() {}
}

class Derived extends Base {
  constructor() {
    super()
  }
}
"#,
    );

    assert_code(
        r#"
class Box {
  private constructor() {}
}

new Box()
"#,
        "inaccessible-constructor",
    );
    assert_code(
        r#"
class Box {
  protected constructor() {}
}

class Derived extends Box {
  static create(): Box {
    return new Box()
  }
}
"#,
        "inaccessible-constructor",
    );
    assert_code(
        r#"
abstract class Base {}
new Base()
"#,
        "abstract-class-instantiation",
    );
    assert_code(
        r#"
class Base {
  private constructor() {}
}

class Derived extends Base {
  constructor() {
    super()
  }
}
"#,
        "inaccessible-constructor",
    );
    let diagnostics = check(
        r#"
class Box {
  private constructor() {}
  public constructor(value: Int) {}
}
"#,
    )
    .diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("constructor-access-mismatch")
        }),
        "expected constructor access mismatch, got {diagnostics:?}"
    );
}

#[test]
fn enforces_visibility_for_implicit_super_constructors() {
    assert_code(
        r#"
class MyInt extends Int {}
new MyInt()
"#,
        "inaccessible-constructor",
    );
    assert_code(
        r#"
const MyInt = class extends Int {}
new MyInt()
"#,
        "inaccessible-constructor",
    );
    resolve_ok(
        r#"
class Base {
  protected constructor() {}
}

class Derived extends Base {}
new Derived()

class PublicBase {
  constructor() {}
}

class PublicDerived extends PublicBase {}
new PublicDerived()
"#,
    );
}

#[test]
fn enforces_private_static_members_and_super_calls() {
    resolve_ok(
        r#"
class Registry {
  private static value: Int = 1

  static read(): Int {
    return Registry.value
  }
}
"#,
    );

    assert_code(
        r#"
class Registry {
  private static value: Int = 1
}

Registry.value
"#,
        "private-member-access",
    );
    assert_code(
        r#"
class Base {}

class Derived extends Base {
  callSuperInMethod(): void {
    super()
  }
}
"#,
        "super-call-outside-constructor",
    );
}
