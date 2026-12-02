use tsp::{check, CheckPhase};

fn resolve_codes(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .map(|diagnostic| diagnostic.code().to_owned())
        .collect()
}

fn assert_resolves(source: &str) {
    let codes = resolve_codes(source);
    assert!(codes.is_empty(), "{source}\n{codes:#?}");
}

fn assert_code(source: &str, code: &str) {
    let codes = resolve_codes(source);
    assert!(
        codes.iter().any(|actual| actual == code),
        "{source}\nexpected {code}, got {codes:#?}"
    );
}

#[test]
fn function_signature_interfaces_are_structurally_compatible() {
    assert_resolves(
        r#"
interface NumberToText {
  (value: Number): String
}

interface Convert {
  (value: Number): String
}

declare const convert: Convert
const text: NumberToText = convert
"#,
    );

    assert_resolves(
        r#"
interface IdentityA {
  <T>(value: T): T
}

interface IdentityB {
  <U>(value: U): U
}

declare const identity: IdentityB
const copy: IdentityA = identity
"#,
    );
}

#[test]
fn incompatible_function_signature_interfaces_are_rejected() {
    assert_code(
        r#"
interface NumberToText {
  (value: Number): String
}

interface TextToNumber {
  (value: String): Number
}

declare const convert: TextToNumber
const text: NumberToText = convert
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn callable_interfaces_use_parameter_contravariance_and_return_covariance() {
    assert_resolves(
        r#"
class Base {}
class Derived extends Base {}

interface NarrowResult {
  (value: Derived): Base
}

interface WideParameter {
  (value: Base): Derived
}

declare const implementation: WideParameter
const target: NarrowResult = implementation
"#,
    );

    assert_code(
        r#"
class Base {}
class Derived extends Base {}

interface NarrowParameter {
  (value: Base): Base
}

interface TooNarrow {
  (value: Derived): Base
}

declare const implementation: TooNarrow
const target: NarrowParameter = implementation
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
class Base {}
class Derived extends Base {}

interface NarrowResult {
  (value: Base): Base
}

interface UnrelatedItem {}

interface UnrelatedResult {
  (value: Base): UnrelatedItem
}

declare const implementation: UnrelatedResult
const target: NarrowResult = implementation
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn construct_signature_interfaces_check_signatures_and_static_contracts() {
    assert_resolves(
        r#"
class User {}

interface UserFactoryA {
  new (value: Number): User
  create(): User
  readonly version: Number
}

interface UserFactoryB {
  new (value: Number): User
  create(): User
  readonly version: Number
}

declare const factory: UserFactoryB
const copy: UserFactoryA = factory
"#,
    );

    assert_code(
        r#"
class User {}

interface UserFactoryA {
  new (value: Number): User
}

interface UserFactoryB {
  new (value: String): User
}

declare const factory: UserFactoryB
const copy: UserFactoryA = factory
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
class User {}

interface UserFactoryA {
  new (): User
  readonly version: Number
}

interface UserFactoryB {
  new (): User
  readonly version: String
}

declare const factory: UserFactoryB
const copy: UserFactoryA = factory
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn public_constructor_interfaces_reject_non_public_or_abstract_classes() {
    assert_resolves(
        r#"
interface Factory {
  new (): PublicUser
}

class PublicUser {}
const factory: Factory = PublicUser
"#,
    );

    for class_declaration in [
        "abstract class PublicUser {}",
        "class PublicUser { private constructor() {} }",
        "class PublicUser { protected constructor() {} }",
    ] {
        let source = format!(
            r#"
interface Factory {{
  new (): PublicUser
}}

{class_declaration}
const factory: Factory = PublicUser
"#
        );
        assert_code(&source, "initializer-type-mismatch");
    }
}
