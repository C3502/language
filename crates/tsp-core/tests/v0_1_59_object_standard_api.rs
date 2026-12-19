use tsp::stdlib::{contract_member, type_contract};
use tsp::{check, CheckPhase};

fn diagnostics(source: &str) -> Vec<tsp::CheckDiagnostic> {
    check(source).diagnostics
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected `{expected}` for:\n{source}\ngot: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

#[test]
fn object_exposes_no_static_or_instance_methods() {
    let object = type_contract("Object").expect("Object contract");
    assert!(
        object.members.is_empty(),
        "Object must not expose static or instance methods: {:#?}",
        object.members
    );
    for name in [
        "assign",
        "create",
        "defineProperties",
        "defineProperty",
        "entries",
        "freeze",
        "fromEntries",
        "getPrototypeOf",
        "hasOwn",
        "is",
        "keys",
        "preventExtensions",
        "seal",
        "setPrototypeOf",
        "values",
    ] {
        assert!(
            contract_member(object, name, true).is_none(),
            "Object.{name} must remain unavailable"
        );
        assert!(
            contract_member(object, name, false).is_none(),
            "Object instance method {name} must remain unavailable"
        );
    }
}

#[test]
fn object_standard_methods_are_rejected() {
    for source in [
        "class Box { value: Int = 1 }\nconst box = new Box()\nObject.keys(box)",
        "class Box { value: Int = 1 }\nconst box = new Box()\nObject.values(box)",
        "class Box { value: Int = 1 }\nconst box = new Box()\nObject.entries(box)",
        "class Box { value: Int = 1 }\nconst box = new Box()\nObject.assign(box, box)",
        "class Box { value: Int = 1 }\nconst box = new Box()\nObject.is(box, box)",
        "class Box { value: Int = 1 }\nconst box = new Box()\nObject.hasOwn(box, \"value\")",
    ] {
        assert_code(source, "member-not-found");
    }
}
