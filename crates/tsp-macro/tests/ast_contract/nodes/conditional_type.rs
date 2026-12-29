//! Contract coverage for `ConditionalType`.

use tsp_macro::macro_ast::AstError;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn conditional_type_getters_setters_clone_and_rendering() {
    let check = crate::type_reference("T", &[]);
    let extends = crate::type_reference("Base", &[]);
    let then_type = crate::type_reference("Yes", &[]);
    let else_type = crate::type_reference("No", &[]);
    let conditional = crate::make_node(
        "ConditionalType",
        &[
            check.clone(),
            extends.clone(),
            then_type.clone(),
            else_type.clone(),
        ],
    );
    assert_eq!(
        conditional.ast_node().unwrap().kind(),
        AstNodeKind::ConditionalType
    );
    assert_runtime_eq!(
        crate::call_node(&conditional, "getCheckType", &[]),
        check.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&conditional, "getExtendsType", &[]),
        extends.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&conditional, "getThenType", &[]),
        then_type.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&conditional, "getElseType", &[]),
        else_type.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&conditional, "toString", &[]),
        RuntimeValue::String("T extends Base ? Yes : No".into())
    );

    let copy = crate::call_node(&conditional, "clone", &[]).unwrap();
    for (getter, replacement) in [
        ("getCheckType", "Checked"),
        ("getExtendsType", "Constraint"),
        ("getThenType", "True"),
        ("getElseType", "False"),
    ] {
        let child = crate::call_node(&conditional, getter, &[]).unwrap();
        crate::call_node(&child, "setTarget", &[crate::identifier(replacement)]).unwrap();
    }
    assert_runtime_eq!(
        crate::call_node(&conditional, "toString", &[]),
        RuntimeValue::String("Checked extends Constraint ? True : False".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("T extends Base ? Yes : No".into())
    );

    let replacement = crate::keyword_type(2);
    for (setter, getter) in [
        ("setCheckType", "getCheckType"),
        ("setExtendsType", "getExtendsType"),
        ("setThenType", "getThenType"),
        ("setElseType", "getElseType"),
    ] {
        assert_runtime_eq!(
            crate::call_node(&conditional, setter, std::slice::from_ref(&replacement)),
            conditional.clone()
        );
        assert_runtime_eq!(
            crate::call_node(&conditional, getter, &[]),
            replacement.clone()
        );
    }
    assert_runtime_eq!(
        crate::call_node(&conditional, "toString", &[]),
        RuntimeValue::String("void extends void ? void : void".into())
    );
}

#[test]
fn conditional_type_parenthesizes_nested_conditionals_and_validates_inputs() {
    let ty = crate::type_reference("T", &[]);
    let inner = crate::make_node(
        "ConditionalType",
        &[ty.clone(), ty.clone(), ty.clone(), ty.clone()],
    );
    let outer = crate::make_node(
        "ConditionalType",
        &[inner, ty.clone(), ty.clone(), ty.clone()],
    );
    assert_runtime_eq!(
        crate::call_node(&outer, "toString", &[]),
        RuntimeValue::String("(T extends T ? T : T) extends T ? T : T".into())
    );
    crate::assert_invalid(
        crate::make_result("ConditionalType", &[]),
        "ConditionalType.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "ConditionalType",
            &[
                ty.clone(),
                ty.clone(),
                ty.clone(),
                crate::identifier("not-a-type"),
            ],
        ),
        "ConditionalType.create",
    );
    crate::assert_invalid(
        crate::make_result("ConditionalType", &[ty.clone(), ty.clone(), ty.clone()]),
        "ConditionalType.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "ConditionalType",
            &[ty.clone(), ty.clone(), ty.clone(), ty.clone(), ty.clone()],
        ),
        "ConditionalType.create",
    );
    let conditional =
        crate::make_node("ConditionalType", &[ty.clone(), ty.clone(), ty.clone(), ty]);
    crate::assert_invalid(
        crate::call_node(&conditional, "setCheckType", &[crate::identifier("x")]),
        "ConditionalType.setCheckType",
    );
    crate::assert_invalid(
        crate::call_node(&conditional, "getElseType", &[RuntimeValue::Undefined]),
        "ConditionalType.getElseType",
    );
    assert!(matches!(
        crate::set_property(&conditional, "checkType", RuntimeValue::Undefined),
        Err(AstError::UndeclaredMember { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&conditional, "getCheck", &[]),
        "ConditionalType",
        "getCheck",
    );
}
