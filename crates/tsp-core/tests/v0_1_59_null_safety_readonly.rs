use tsp::{check, CheckPhase};

fn assert_resolve_codes(source: &str, expected: &[&str]) {
    let result = check(source);
    let actual = result
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.phase, diagnostic.code()))
        .collect::<Vec<_>>();
    let expected = expected
        .iter()
        .map(|code| (CheckPhase::Resolve, *code))
        .collect::<Vec<_>>();
    assert_eq!(actual, expected, "{source}\n{:#?}", result.diagnostics);
}

#[test]
fn rejects_unguarded_nullish_members_indices_and_calls() {
    assert_resolve_codes(
        "class Box { value: Int = 1 } function read(box?: Box): Int { return box.value }",
        &["nullish-access"],
    );
    assert_resolve_codes(
        r#"
import type { Nullable, Nullish } from "std/types"

class Box {
  value: Int = 1
  read(): Int { return this.value }
}

interface Read { (): Int }

function read(box: Nullable<Box>, items: Nullish<Int[]>, callback?: Read): void {
  box["value"]
  box.read()
  box.read?.()
  items[0]
  callback()
  null.value
  undefined[0];
  (undefined)()
}
"#,
        &["nullish-access"; 8],
    );
}

#[test]
fn rejects_unguarded_writes_through_nullish_receivers() {
    assert_resolve_codes(
        r#"
class Box { value: Int = 1 }

function write(box?: Box, items?: Int[]): void {
  box.value = 2
  box["value"] = 3
  items[0] = 4
}
"#,
        &["nullish-access"; 3],
    );
}

#[test]
fn keeps_narrowed_receivers_and_optional_chains_usable() {
    assert_resolve_codes(
        r#"
import type { Optional } from "std/types"

class Value { number: Int = 1 }
interface Read { (): Int }

class Box {
  value: Value = new Value()
  items: Int[] = [1]
  callback?: Read
  get(): Value { return this.value }
}

function read(box?: Box, tuple?: [Int], callback?: Read, callbacks?: Read[]): void {
  const member: Optional<Int> = box?.value.number
  const index: Int = box?.items[0] ?? 0
  const tupleIndex: Int = tuple?.[0] ?? 0
  const tupleLength: Int = tuple?.length ?? 0
  const method: Int = box?.get().number ?? 0
  const call: Int = callback?.() ?? 0
  const fieldCall: Int = box?.callback?.() ?? 0
  const indexedCall: Int = callbacks?.[0]() ?? 0
  const skipped: undefined = null?.get().number
  const value: Int = match (box) { (present: Box) => box.get().number, _ => 0 }
}

function knownPresent(box: Box, callback: Read): Int {
  return box?.value.number + callback?.()
}
"#,
        &[],
    );
}

#[test]
fn checks_types_and_boundaries_of_optional_chains() {
    assert_resolve_codes(
        r#"
class Value { number: Int = 1 }
interface Read { (): Int }

class Box {
  value: Value = new Value()
  maybe?: Value
  callback?: Read
}

function read(box?: Box, tuple?: [Int], callback?: Read, number?: Int): void {
  const member: Int = box?.value.number
  const index: Int = tuple?.[0]
  const call: Int = callback?.()
  box?.maybe.number
  box?.callback();
  (box?.value).number;
  (null?.value).number
  box?.missing
  box?.["missing"]
  tuple?.[1]
  number?.()
}
"#,
        &[
            "initializer-type-mismatch",
            "initializer-type-mismatch",
            "initializer-type-mismatch",
            "nullish-access",
            "nullish-access",
            "nullish-access",
            "nullish-access",
            "member-not-found",
            "member-not-found",
            "tuple-index-out-of-bounds",
            "not-callable",
        ],
    );
}

#[test]
fn rejects_readonly_writes_through_other_receivers_in_the_constructor() {
    let guarded_peer = check(
        r#"
class Box {
  readonly value: Int = 0
  constructor(peer?: Box) {
    if (peer !== undefined) { peer.value = 1 }
  }
}
"#,
    );
    assert!(
        guarded_peer.diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve && diagnostic.code() == "readonly-assignment"
        }),
        "{:#?}",
        guarded_peer.diagnostics
    );

    assert_resolve_codes(
        r#"
class Box {
  readonly value: Int = 0
  constructor(peer: Box) {
    peer.value = 1;
    (peer)["value"] = 2
  }
}
"#,
        &["readonly-assignment"; 2],
    );
}

#[test]
fn keeps_this_initialization_and_shallow_readonly() {
    assert_resolve_codes(
        r#"
class Value { number: Int = 1 }

class Box {
  readonly value: Int = 0
  readonly child: Value = new Value()
  readonly items: Int[] = [1]
  constructor() {
    this.value = 1;
    (this)["value"] = 2
  }
  update(): void {
    this.child.number = 3
    this.items[0] = 4
  }
}
"#,
        &[],
    );
    assert_resolve_codes(
        r#"
class Value { number: Int = 1 }

class Box {
  readonly child: Value = new Value()
  update(): void {
    this.child = new Value()
  }
}
"#,
        &["readonly-assignment"],
    );
}
