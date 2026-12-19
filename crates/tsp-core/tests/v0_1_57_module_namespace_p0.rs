use tsp::check;

fn assert_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostics, got {diagnostics:#?}"
    );
}

fn assert_code(source: &str, code: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some(code)),
        "expected `{code}`, got {diagnostics:#?}"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn merged_class_namespace_prioritizes_namespace_members_and_associated_types() {
    assert_ok(
        r#"
class HttpClient {
  constructor(config: HttpClient.Config) {}
}

namespace HttpClient {
  export class Config {
    timeout: Int = 5000
  }

  export function create(): String {
    return "namespace"
  }
}

const config = new HttpClient.Config()
const client = new HttpClient(config)
const created: String = createHttpClient()
"#,
    );

    assert_code(
        r#"
class Factory {
  create(): Int {
    return 1
  }
}

namespace Factory {
  export function create(): String {
    return "namespace"
  }
}

const created: Int = createFactory()
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn namespace_members_expose_static_types_to_assignments_and_calls() {
    assert_ok(
        r#"
namespace Lib {
  export const text: String = "hello"
  export let current: Int = 1
  export function make(value: Int): String {
    return "ok"
  }
}

const text: String = Lib.text
const result: String = Lib.make(1)
Lib.current = 2
"#,
    );

    assert_code(
        r#"
namespace Lib {
  export const text: String = "hello"
  export function make(value: Int): String {
    return "ok"
  }
}

const text: Int = Lib.text
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
namespace Lib {
  export function make(value: Int): String {
    return "ok"
  }
}

const result: String = Lib.make("wrong")
"#,
        "argument-type",
    );
    assert_code(
        r#"
namespace Lib {
  export function make(value: Int): String {
    return "ok"
  }
}

const result: Int = Lib.make(1)
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
namespace Lib {
  export let current: Int = 1
}

Lib.current = "wrong"
"#,
        "assignment-type-mismatch",
    );
}

#[test]
fn qualified_namespace_classes_keep_distinct_nominal_identity() {
    assert_code(
        r#"
namespace A {
  export class Item {}
}

namespace B {
  export class Item {}
}

const item: A.Item = new B.Item()
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn namespace_class_constructors_check_arguments_and_members() {
    assert_code(
        r#"
namespace Models {
  export class User {
    name: String

    constructor(name: String) {
      this.name = name
    }

    rename(name: String): String {
      this.name = name
      return this.name
    }
  }
}

const user = new Models.User("valid")
const renamed: String = user.rename("next")
const invalid = new Models.User(1)
"#,
        "argument-type",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn exported_class_and_namespace_declarations_merge() {
    assert_ok(
        r#"
export class Factory {
  create(): Int {
    return 1
  }
}

export namespace Factory {
  export function create(): String {
    return "namespace"
  }

  export class Config {
    retries: Int = 3
  }
}

const created: String = createFactory()
const config: Factory.Config = new Factory.Config()
"#,
    );
}
