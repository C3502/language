use tsp::{check, CheckPhase};

fn resolve_diagnostics(source: &str) -> Vec<tsp::CheckDiagnostic> {
    check(source).diagnostics
}

fn assert_member_not_found_count(source: &str, expected: usize) {
    let diagnostics = resolve_diagnostics(source);
    let actual = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some("member-not-found")
        })
        .count();
    assert_eq!(
        actual, expected,
        "unexpected member-not-found count for:\n{source}\n{diagnostics:#?}"
    );
}

fn resolve_ok(source: &str) {
    let diagnostics = resolve_diagnostics(source);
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

#[test]
fn reports_missing_members_on_known_class_receivers() {
    assert_member_not_found_count(
        r#"
class C {
  value: Int = 1
  static count: Int = 1

  method(): Int {
    return this.value
  }
}

const c = new C()
c.missing
c.other()
c?.missing
c["missing"]
c["missing"] = 1
C.staticMissing
C.other()
"#,
        7,
    );
}

#[test]
fn reports_missing_members_on_known_interface_receivers() {
    assert_member_not_found_count(
        r#"
interface I {
  value: Int
}

function read(i: I): void {
  i.missing
  i.other()
  i["missing"]
}
"#,
        3,
    );
}

#[test]
fn keeps_inherited_interface_and_index_signature_members_resolvable() {
    resolve_ok(
        r#"
class Base {
  inherited: Int = 1
}

class Child extends Base {
  value: Int = 2

  method(): Int {
    return this.value
  }
}

interface BaseContract {
  inherited: Int
}

interface Contract extends BaseContract {
  value: Int

  method(): Int {
    return this.value
  }
}

class Dictionary {
  [key: String]: Int
}

interface Lookup {
  [key: String]: String
}

interface Defaulted {
  defaulted(): Int {
    return 1
  }
}

class UsesDefault implements Defaulted {
  read(): Int {
    return this.defaulted()
  }
}

const child = new Child()
child.inherited
child.value
child.method()

function readContract(contract: Contract): void {
  contract.inherited
  contract.value
  contract.method()
}

function readDictionary(dictionary: Dictionary): Int {
  return dictionary["anything"]
}

function readLookup(lookup: Lookup): String {
  return lookup["anything"]
}

const defaulted = new UsesDefault()
defaulted.defaulted()

const text = "text"
const length: Int = text.length
const units = text.codeUnits()
"#,
    );
}

#[test]
fn keeps_structural_receivers_conservative() {
    resolve_ok(
        r#"
function readStructural(value: { present: Int }): void {
  value["missing"]
}
"#,
    );
}

#[test]
fn keeps_unresolved_external_bases_conservative() {
    assert_member_not_found_count(
        r#"
class Derived extends External {}

interface ExternalContract extends ExternalBase {}

class ImplementsExternal implements ExternalInterface {}

function read(
  derived: Derived,
  external: ExternalContract,
  implemented: ImplementsExternal,
): void {
  derived.anything
  derived["anything"]
  external.anything
  external["anything"]
  implemented.anything
}
"#,
        0,
    );
}
