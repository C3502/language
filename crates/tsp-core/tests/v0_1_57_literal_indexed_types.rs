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
fn preserves_exact_const_literals_and_widens_let_bindings() {
    resolve_ok(
        r#"
const text = "ok"
const count = 1
const size = 2n
const enabled = true
const absent = null
const missing = undefined

const exactText: "ok" = "ok"
const exactCount: 1 = 1
const exactSize: 2n = 2n
const exactEnabled: true = true
const exactAbsent: null = null
const exactMissing: undefined = undefined

const textFromConst: "ok" = text
const countFromConst: 1 = count
const sizeFromConst: 2n = size
const enabledFromConst: true = enabled
const absentFromConst: null = absent
const missingFromConst: undefined = missing

const widenedText: String = text
const widenedCount: Number = count
const widenedSize: BigInt = size
const widenedEnabled: Boolean = enabled

let letText = "ok"
let letCount = 1
const widenedLetText: String = letText
const widenedLetCount: Number = letCount

const annotatedText: String = "ok"
"#,
    );

    for source in [
        r#"const text: "ok" = "bad""#,
        "const count: 1 = 2",
        "const size: 2n = 3n",
        "const enabled: true = false",
        r#"let text = "ok"; const narrowed: "ok" = text"#,
        "let count = 1; const narrowed: 1 = count",
        "let count: Number = 1; const narrowed: 1 = count",
        r#"const text = "ok"; const narrowed: "no" = text"#,
    ] {
        assert_code(source, "initializer-type-mismatch");
    }
}

#[test]
fn normalizes_literal_unions_and_checks_literal_assignability() {
    resolve_ok(
        r#"
import { Union } from "std"

type Choice = Union<1, Union<1, 2>>
const one: Choice = 1
const two: Choice = 2

type Flag = Union<true, false>
const yes: Flag = true
const no: Flag = false
"#,
    );

    assert_code(
        r#"
import { Union } from "std"
type Choice = Union<1, Union<1, 2>>
const invalid: Choice = 3
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn evaluates_class_and_interface_member_indexed_access() {
    resolve_ok(
        r#"
interface Person {
  name: String
  age: Number
  nickname?: String
}

type Name = Person["name"]
type Age = Person["age"]
type Nickname = Person["nickname"]

const name: Name = "Ada"
const age: Age = 37
const nickname: Nickname = undefined
const optionalNickname: Nickname = "A"

class Account {
  name: String = ""
  private secret: Number = 1
  protected code: Number = 2
  get label(): String { return this.name }
}

type AccountName = Account["name"]
type AccountLabel = Account["label"]

const accountName: AccountName = "account"
const accountLabel: AccountLabel = "label"

class Child extends Account {
  readCode(): Number {
    const code: Child["code"] = 2
    return code
  }
}
"#,
    );

    for (source, expected) in [
        (
            "interface Person { name: String }\ntype Name = Person[\"name\"]\nconst invalid: Name = 1",
            "initializer-type-mismatch",
        ),
        (
            r#"class Account { private secret: Number = 1 }
type Leak = Account["secret"]
const leak: Leak = 1"#,
            "indexed-access-private-member",
        ),
        (
            r#"class Account { protected code: Number = 1 }
type Leak = Account["code"]
const leak: Leak = 1"#,
            "indexed-access-protected-member",
        ),
        (
            "interface Person { name: String }\ntype Missing = Person[\"missing\"]\nconst value: Missing = 1",
            "indexed-access-member-missing",
        ),
    ] {
        assert_code(source, expected);
    }
}

#[test]
fn evaluates_method_indexed_access_as_a_callable_type() {
    resolve_ok(
        r#"
interface Formatter {
  format(value: Number): String
}

class Node {
  value(): Number { return 1 }
  format(value: Number): String { return "ok" }
}

class Box<T> {
  get(): T { return this.get() }
}

function read(): Number { return 1 }

const nodeValue: Node["value"] = () => 1
const nodeReader: Node["value"] = read
const nodeFormat: Node["format"] = (value: Number): String => "ok"
const interfaceFormat: Formatter["format"] = (value: Number): String => "ok"
const boxedNumber: Box<Number>["get"] = () => 1
"#,
    );

    for (source, expected) in [
        (
            r#"
class Node {
  value(): Number { return 1 }
}
const wrong: Node["value"] = 1
"#,
            "initializer-type-mismatch",
        ),
        (
            r#"
interface Formatter {
  format(value: Number): String
}
const wrong: Formatter["format"] = 1
"#,
            "initializer-type-mismatch",
        ),
        (
            r#"
class Box<T> {
  get(): T { return this.get() }
}
const wrong: Box<Number>["get"] = "wrong"
"#,
            "initializer-type-mismatch",
        ),
        (
            r#"
class Node {
  private value(): Number { return 1 }
}
type Value = Node["value"]
"#,
            "indexed-access-private-member",
        ),
        (
            r#"
class Node {
  protected value(): Number { return 1 }
}
type Value = Node["value"]
"#,
            "indexed-access-protected-member",
        ),
    ] {
        assert_code(source, expected);
    }
}

#[test]
fn evaluates_tuple_array_union_and_literal_key_indexed_access() {
    resolve_ok(
        r#"
import { Union } from "std"
import { Array } from "std/collections"
import type { ReadonlyArray } from "std/collections"

type Pair = [String, Number]
type First = Pair[0]
type Second = Pair[1]
type PairValue = Pair[Number]

const first: First = "one"
const second: Second = 2
const pairText: PairValue = "one"
const pairNumber: PairValue = 2

type ArrayValue = Array<String>[Number]
type ReadonlyArrayValue = ReadonlyArray<Number>[Number]

const arrayValue: ArrayValue = "value"
const readonlyArrayValue: ReadonlyArrayValue = 1

interface Person {
  name: String
  age: Number
}

type PersonValue = Person[Union<"name", "age">]
const personName: PersonValue = "Ada"
const personAge: PersonValue = 37

interface TextBox { value: String }
interface CountBox { value: Number }
type BoxValue = Union<TextBox, CountBox>["value"]

const textBoxValue: BoxValue = "text"
const countBoxValue: BoxValue = 1
"#,
    );

    for (source, expected) in [
        (
            "type Pair = [String, Number]\nconst invalid: Pair[\"0\"] = \"zero\"",
            "indexed-access-invalid-index",
        ),
        (
            "import { Array } from \"std/collections\"\ntype Invalid = Array<String>[\"0\"]\nconst value: Invalid = \"x\"",
            "indexed-access-invalid-index",
        ),
        (
            "type Pair = [String, Number]\nconst invalid: Pair[1.5] = 1",
            "indexed-access-invalid-index",
        ),
        (
            "type Pair = [String, Number]\nconst invalid: Pair[2] = \"x\"",
            "indexed-access-out-of-bounds",
        ),
        (
            "type Pair = [String, Number]\nconst invalid: Pair[-1] = \"x\"",
            "indexed-access-out-of-bounds",
        ),
        (
            "type Pair = [String, Number]\nconst invalid: Pair[String] = \"x\"",
            "indexed-access-invalid-index",
        ),
        (
            "type Pair = [String, Number]\nconst invalid: Pair[Number] = true",
            "initializer-type-mismatch",
        ),
        (
            r#"
import { Union } from "std"
interface TextBox { value: String }
interface CountBox { value: Number }
type BoxValue = Union<TextBox, CountBox>["value"]
const invalid: BoxValue = true
"#,
            "initializer-type-mismatch",
        ),
    ] {
        assert_code(source, expected);
    }
}

#[test]
fn checks_string_literal_indexed_access_bounds_by_utf16_code_unit() {
    resolve_ok(
        r#"
type ThirdCharacter = "abc"[2]
type AnyCharacter = "abc"[Number]
type RuntimeLength = String[3]
type RuntimeAnyCharacter = String[Number]
type EmojiFirstUnit = "😀"[0]
type EmojiSecondUnit = "😀"[1]

const third: ThirdCharacter = "any string"
const any: AnyCharacter = "any string"
const runtime: RuntimeLength = "any string"
const runtimeAny: RuntimeAnyCharacter = "any string"
const emojiFirst: EmojiFirstUnit = "any string"
const emojiSecond: EmojiSecondUnit = "any string"
"#,
    );

    for (source, expected) in [
        (r#"type Invalid = "abc"[3]"#, "indexed-access-out-of-bounds"),
        (r#"type Invalid = "😀"[2]"#, "indexed-access-out-of-bounds"),
        (
            r#"type Invalid = "abc"[-1]"#,
            "indexed-access-invalid-index",
        ),
        (
            r#"type Invalid = "abc"[1.5]"#,
            "indexed-access-invalid-index",
        ),
        ("type Invalid = String[-1]", "indexed-access-invalid-index"),
        ("type Invalid = String[1.5]", "indexed-access-invalid-index"),
    ] {
        assert_code(source, expected);
    }
}

#[test]
fn distinguishes_readonly_tuples_and_rejects_writes() {
    resolve_ok(
        r#"
const mutable: [String, Number] = ["value", 1]
const readonlyPair: readonly [String, Number] = mutable
const readonlyView: readonly [String, Number] = mutable

type ReadonlyPair = readonly [String, Number]
type ReadonlyFirst = ReadonlyPair[0]
type ReadonlyValue = ReadonlyPair[Number]

const first: ReadonlyFirst = "value"
const firstValue: ReadonlyValue = "value"
const secondValue: ReadonlyValue = 1
"#,
    );

    assert_code(
        r#"
const readonlyPair: readonly [String, Number] = ["value", 1]
readonlyPair[0] = "changed"
"#,
        "operator-protocol",
    );
    assert_code(
        r#"
const readonlyPair: readonly [String, Number] = ["value", 1]
const mutable: [String, Number] = readonlyPair
"#,
        "initializer-type-mismatch",
    );
}
