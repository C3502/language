//! Contract coverage for `KeywordType`.

use tsp_macro::macro_ast::AstError;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn keyword_type_round_trips_all_declared_kinds() {
    for (kind, spelling) in [(0, "unknown"), (1, "never"), (2, "void"), (3, "this")] {
        let keyword = crate::keyword_type(kind);
        assert_eq!(keyword.ast_node().unwrap().kind(), AstNodeKind::KeywordType);
        assert_runtime_eq!(
            crate::call_node(&keyword, "getKind", &[]),
            RuntimeValue::Int(kind)
        );
        assert_runtime_eq!(
            crate::call_node(&keyword, "toString", &[]),
            RuntimeValue::String(spelling.into())
        );
        let copy = crate::call_node(&keyword, "clone", &[]).unwrap();
        assert_runtime_eq!(
            crate::call_node(&keyword, "setKind", &[RuntimeValue::Int((kind + 1) % 4)]),
            keyword.clone()
        );
        assert_runtime_eq!(
            crate::call_node(&keyword, "getKind", &[]),
            RuntimeValue::Int((kind + 1) % 4)
        );
        assert_runtime_eq!(
            crate::call_node(&copy, "getKind", &[]),
            RuntimeValue::Int(kind)
        );
    }
}

#[test]
fn keyword_type_rejects_invalid_kinds_and_members() {
    for kind in [
        RuntimeValue::Int(-1),
        RuntimeValue::Int(4),
        RuntimeValue::String("unknown".into()),
        RuntimeValue::Float(0.0),
    ] {
        crate::assert_invalid(
            crate::make_result("KeywordType", &[kind]),
            "KeywordType.create",
        );
    }
    crate::assert_invalid(crate::make_result("KeywordType", &[]), "KeywordType.create");
    let keyword = crate::keyword_type(2);
    crate::assert_invalid(
        crate::call_node(&keyword, "setKind", &[RuntimeValue::Int(99)]),
        "KeywordType.setKind",
    );
    crate::assert_invalid(
        crate::call_node(&keyword, "setKind", &[]),
        "KeywordType.setKind",
    );
    crate::assert_invalid(
        crate::call_node(&keyword, "getKind", &[RuntimeValue::Int(1)]),
        "KeywordType.getKind",
    );
    crate::assert_undeclared(crate::get_property(&keyword, "kind"), "KeywordType", "kind");
    assert!(matches!(
        crate::call_node(&keyword, "setKind", &[RuntimeValue::String("void".into())]),
        Err(AstError::InvalidAstOperation { .. })
    ));
}
