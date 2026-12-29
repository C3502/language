//! Contract coverage for `FloatConstantPattern`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn float_constant_pattern_round_trips_each_declared_kind() {
    for (kind, spelling) in [(0, "NaN"), (1, "Infinity"), (2, "-Infinity")] {
        let pattern = crate::make_node("FloatConstantPattern", &[RuntimeValue::Int(kind)]);
        assert_eq!(
            pattern.ast_node().unwrap().kind(),
            AstNodeKind::FloatConstantPattern
        );
        assert_runtime_eq!(
            crate::call_node(&pattern, "getKind", &[]),
            RuntimeValue::Int(kind)
        );
        assert_runtime_eq!(
            crate::call_node(&pattern, "toString", &[]),
            RuntimeValue::String(spelling.into())
        );

        let copy = crate::call_node(&pattern, "clone", &[]).unwrap();
        let next = (kind + 1) % 3;
        assert_runtime_eq!(
            crate::call_node(&pattern, "setKind", &[RuntimeValue::Int(next)]),
            pattern.clone()
        );
        assert_runtime_eq!(
            crate::call_node(&pattern, "getKind", &[]),
            RuntimeValue::Int(next)
        );
        assert_runtime_eq!(
            crate::call_node(&copy, "getKind", &[]),
            RuntimeValue::Int(kind)
        );
        assert_runtime_eq!(
            crate::call_node(&copy, "toString", &[]),
            RuntimeValue::String(spelling.into())
        );
    }
}

#[test]
fn float_constant_pattern_rejects_invalid_kinds_arity_and_members() {
    for result in [
        crate::make_result("FloatConstantPattern", &[]),
        crate::make_result("FloatConstantPattern", &[RuntimeValue::Int(-1)]),
        crate::make_result("FloatConstantPattern", &[RuntimeValue::Int(3)]),
        crate::make_result("FloatConstantPattern", &[RuntimeValue::Float(0.0)]),
        crate::make_result(
            "FloatConstantPattern",
            &[RuntimeValue::String("NaN".into())],
        ),
        crate::make_result(
            "FloatConstantPattern",
            &[RuntimeValue::Int(0), RuntimeValue::Int(1)],
        ),
    ] {
        crate::assert_invalid(result, "FloatConstantPattern.create");
    }
    let pattern = crate::make_node("FloatConstantPattern", &[RuntimeValue::Int(0)]);
    crate::assert_invalid(
        crate::call_node(&pattern, "getKind", &[RuntimeValue::Int(0)]),
        "FloatConstantPattern.getKind",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setKind", &[]),
        "FloatConstantPattern.setKind",
    );
    crate::assert_invalid(
        crate::call_node(
            &pattern,
            "setKind",
            &[RuntimeValue::String("Infinity".into())],
        ),
        "FloatConstantPattern.setKind",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setKind", &[RuntimeValue::Int(3)]),
        "FloatConstantPattern.setKind",
    );
    crate::assert_undeclared(
        crate::get_property(&pattern, "kind"),
        "FloatConstantPattern",
        "kind",
    );
    assert!(matches!(
        crate::set_property(&pattern, "kind", RuntimeValue::Int(1)),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
