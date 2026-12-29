//! Contract coverage for `AnnotationDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

fn parameter(name: &str) -> RuntimeValue {
    crate::make_node(
        "Parameter",
        &[
            crate::identifier_pattern(name, false),
            crate::type_reference("Int", &[]),
        ],
    )
}

#[test]
fn annotation_declaration_create_members_render_and_clone_detach() {
    let identifier = crate::identifier("Route");
    let parameters = vec![parameter("path")];
    let annotation = crate::make_node("Annotation", &[crate::identifier("sealed")]);
    let annotations = vec![annotation];
    let node = crate::make_node(
        "AnnotationDeclaration",
        &[
            identifier.clone(),
            RuntimeValue::array(parameters.clone()),
            RuntimeValue::array(annotations.clone()),
        ],
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::AnnotationDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "parameters"),
        RuntimeValue::array(parameters)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(annotations)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@sealed annotation Route { constructor(path: Int); }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@sealed annotation Changed { constructor(path: Int); }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("@sealed annotation Route { constructor(path: Int); }".into())
    );

    let replacement = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(&node, "setIdentifier", std::slice::from_ref(&replacement)),
        node.clone()
    );
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@sealed export annotation Next { constructor(path: Int); }".into())
    );
}

#[test]
fn annotation_declaration_distinguishes_missing_and_empty_constructors_and_validates_usage() {
    let missing = crate::make_node("AnnotationDeclaration", &[crate::identifier("Marker")]);
    let empty = crate::make_node(
        "AnnotationDeclaration",
        &[crate::identifier("Marker"), RuntimeValue::array(vec![])],
    );
    assert_runtime_eq!(
        crate::call_node(&missing, "toString", &[]),
        RuntimeValue::String("annotation Marker {}".into())
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("annotation Marker { constructor(); }".into())
    );
    for result in [
        crate::make_result("AnnotationDeclaration", &[]),
        crate::make_result(
            "AnnotationDeclaration",
            &[
                crate::identifier("A"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result(
            "AnnotationDeclaration",
            &[crate::identifier("A"), crate::identifier("not-parameters")],
        ),
        crate::make_result(
            "AnnotationDeclaration",
            &[
                crate::identifier("A"),
                RuntimeValue::Undefined,
                crate::identifier("not-annotations"),
            ],
        ),
        crate::make_result("AnnotationDeclaration", &[crate::type_reference("A", &[])]),
    ] {
        crate::assert_invalid(result, "AnnotationDeclaration.create");
    }
    crate::assert_invalid(
        crate::call_node(&missing, "setIdentifier", &[]),
        "AnnotationDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&missing, "getIdentifier", &[RuntimeValue::Undefined]),
        "AnnotationDeclaration.getIdentifier",
    );
    crate::assert_undeclared(
        crate::call_node(&missing, "getConstructor", &[]),
        "AnnotationDeclaration",
        "getConstructor",
    );
}
