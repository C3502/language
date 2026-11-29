use tsp::check;

fn messages(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic.message)
        .collect()
}

fn assert_ok(source: &str) {
    let diagnostics = messages(source);
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ngot {diagnostics:#?}"
    );
}

#[test]
fn namespace_types_only_merge_when_their_kinds_allow_it() {
    for source in [
        r#"
namespace N { export type X = Number }
namespace N { export type X = String }
"#,
        r#"
namespace N { export type X = Number }
namespace N { export class X {} }
"#,
    ] {
        let messages = messages(source);
        assert!(
            messages
                .iter()
                .any(|message| message.contains("duplicate type declaration `X`")),
            "{source}\n{messages:#?}"
        );
    }

    assert_ok(
        r#"
namespace N { export interface X { value: Number } }
namespace N { export interface X { name: String } }
namespace N { export class X { value: Number = 1; name: String = "" } }
"#,
    );
}

#[test]
fn current_namespaces_can_resolve_nested_relative_paths() {
    assert_ok(
        r#"
namespace Outer {
  export namespace Nested { export const value = 1 }
  export function read(): Number { return Nested.value }
}
"#,
    );

    assert_ok(
        r#"
function read(): Number {
  namespace Local { export const value = 1 }
  return Local.value
}
"#,
    );
}
