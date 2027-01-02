//! Tests for optional escaping-effect parameters on `std/ast` `create(...)` factories.

use tsp_diagnostics::SourceId;
use tsp_macro::macro_ast::AstFactoryContext;
use tsp_macro::RuntimeValue;

fn create(owner: &str, args: &[RuntimeValue]) -> RuntimeValue {
    AstFactoryContext::default()
        .create(owner, args)
        .unwrap_or_else(|error| panic!("{owner}.create failed: {error:?}"))
}

fn call(receiver: &RuntimeValue, method: &str, args: &[RuntimeValue]) -> RuntimeValue {
    receiver
        .ast_handle()
        .expect("receiver must be an AST node")
        .borrow_mut()
        .call(receiver, method, args)
        .unwrap_or_else(|error| panic!("{method} failed: {error:?}"))
}

fn property(node: &RuntimeValue, name: &str) -> RuntimeValue {
    let handle = node.ast_handle().expect("node must be an AST value");
    let borrowed = handle.borrow();
    borrowed
        .get_member(node, name)
        .unwrap_or_else(|error| panic!("get {name} failed: {error:?}"))
}

fn set_property(node: &RuntimeValue, name: &str, value: RuntimeValue) {
    node.ast_handle()
        .expect("node must be an AST value")
        .borrow_mut()
        .set_member(name, value)
        .unwrap_or_else(|error| panic!("set {name} failed: {error:?}"));
}

fn assert_ast_list_eq(actual: RuntimeValue, expected: &[RuntimeValue]) {
    let sequence = actual.as_sequence().expect("expected a RuntimeValue array");
    let values = sequence.borrow();
    assert_eq!(values.len(), expected.len());
    for (actual, expected) in values.iter().zip(expected) {
        let actual = actual.ast_handle().expect("expected an AST node");
        let expected = expected.ast_handle().expect("expected an AST node");
        assert!(
            std::rc::Rc::ptr_eq(&actual, &expected),
            "AST handles differ"
        );
    }
}

fn render(node: &RuntimeValue) -> String {
    match call(node, "toString", &[]) {
        RuntimeValue::String(rendered) => rendered,
        value => panic!("toString returned a non-string: {value:?}"),
    }
}

fn parse_ok(source: &str) {
    let parsed = tsp_syntax::parse(SourceId(0), source);
    assert!(
        !parsed.diagnostics.has_errors(),
        "rendered TSP should parse: `{source}`\n{:#?}",
        parsed.diagnostics
    );
}

fn identifier(name: &str) -> RuntimeValue {
    create("Identifier", &[RuntimeValue::String(name.into())])
}

fn type_reference(
    name: &str,
    type_arguments: &[RuntimeValue],
    effect_arguments: &[RuntimeValue],
) -> RuntimeValue {
    create(
        "TypeReference",
        &[
            identifier(name),
            RuntimeValue::array(type_arguments.to_vec()),
            RuntimeValue::array(effect_arguments.to_vec()),
        ],
    )
}

fn block() -> RuntimeValue {
    create("BlockStatement", &[RuntimeValue::array(Vec::new())])
}

#[test]
fn type_parameter_create_accepts_trailing_is_effect_row() {
    let data = create("TypeParameter", &[identifier("T")]);
    assert_eq!(property(&data, "isEffectRow"), RuntimeValue::Bool(false));

    let effect = create(
        "TypeParameter",
        &[
            identifier("E"),
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            RuntimeValue::Bool(true),
        ],
    );
    assert_eq!(property(&effect, "isEffectRow"), RuntimeValue::Bool(true));

    let declaration = create(
        "FunctionDeclaration",
        &[
            identifier("run"),
            RuntimeValue::array(vec![]),
            RuntimeValue::Undefined,
            RuntimeValue::array(vec![data, effect]),
        ],
    );
    let text = render(&declaration);
    assert_eq!(text, "function run<T with E>();");
    parse_ok(&text);
}

#[test]
fn type_reference_create_accepts_trailing_effect_arguments() {
    let int = type_reference("Int", &[], &[]);
    let policy = type_reference("Policy", &[], &[]);

    let plain = create(
        "TypeReference",
        &[identifier("Box"), RuntimeValue::array(vec![int.clone()])],
    );
    assert_ast_list_eq(property(&plain, "effectArguments"), &[]);
    assert_eq!(render(&plain), "Box<Int>");

    let node = create(
        "TypeReference",
        &[
            identifier("Box"),
            RuntimeValue::array(vec![int]),
            RuntimeValue::array(vec![policy.clone()]),
        ],
    );
    assert_ast_list_eq(
        property(&node, "effectArguments"),
        std::slice::from_ref(&policy),
    );
    let text = render(&node);
    assert_eq!(text, "Box<Int with Policy>");
    parse_ok(&format!("function probe(): {text};"));
}

#[test]
fn call_expression_create_accepts_trailing_effect_arguments() {
    let int = type_reference("Int", &[], &[]);
    let policy = type_reference("Policy", &[], &[]);

    let plain = create("CallExpression", &[identifier("LazyBox")]);
    assert_ast_list_eq(property(&plain, "effectArguments"), &[]);
    assert_eq!(render(&plain), "LazyBox()");

    let node = create(
        "CallExpression",
        &[
            identifier("LazyBox"),
            RuntimeValue::array(vec![]),
            RuntimeValue::array(vec![int]),
            RuntimeValue::array(vec![policy.clone()]),
        ],
    );
    assert_ast_list_eq(
        property(&node, "effectArguments"),
        std::slice::from_ref(&policy),
    );
    set_property(&node, "isNew", RuntimeValue::Bool(true));
    let text = render(&node);
    assert_eq!(text, "new LazyBox<Int with Policy>()");
    parse_ok(&format!("{text};"));
}

#[test]
fn function_declaration_create_accepts_trailing_with_effects() {
    let t = type_reference("T", &[], &[]);
    let e = type_reference("E", &[], &[]);

    let plain = create(
        "FunctionDeclaration",
        &[
            identifier("run"),
            RuntimeValue::array(vec![]),
            block(),
            RuntimeValue::array(vec![]),
        ],
    );
    assert_ast_list_eq(property(&plain, "withEffects"), &[]);

    let node = create(
        "FunctionDeclaration",
        &[
            identifier("run"),
            RuntimeValue::array(vec![]),
            block(),
            RuntimeValue::array(vec![]),
            RuntimeValue::array(vec![e.clone()]),
        ],
    );
    assert_ast_list_eq(property(&node, "withEffects"), std::slice::from_ref(&e));
    call(&node, "setReturnType", &[t]);
    let text = render(&node);
    assert_eq!(text, "function run(): T with E {}");
    parse_ok(&text);
}

#[test]
fn class_method_declaration_create_accepts_trailing_with_effects() {
    let t = type_reference("T", &[], &[]);
    let e = type_reference("E", &[], &[]);

    let plain = create(
        "ClassMethodDeclaration",
        &[
            identifier("run"),
            RuntimeValue::array(vec![]),
            block(),
            t.clone(),
        ],
    );
    assert_ast_list_eq(property(&plain, "withEffects"), &[]);

    let node = create(
        "ClassMethodDeclaration",
        &[
            identifier("run"),
            RuntimeValue::array(vec![]),
            block(),
            t,
            RuntimeValue::array(vec![e.clone()]),
        ],
    );
    assert_ast_list_eq(property(&node, "withEffects"), std::slice::from_ref(&e));
    let text = render(&node);
    assert_eq!(text, "run(): T with E {}");
    parse_ok(&format!("class Box {{ {text} }}"));
}

#[test]
fn interface_method_declaration_create_accepts_trailing_with_effects() {
    let t = type_reference("T", &[], &[]);
    let e = type_reference("E", &[], &[]);

    let plain = create(
        "InterfaceMethodDeclaration",
        &[
            identifier("run"),
            RuntimeValue::array(vec![]),
            t.clone(),
            RuntimeValue::Undefined,
        ],
    );
    assert_ast_list_eq(property(&plain, "withEffects"), &[]);

    let node = create(
        "InterfaceMethodDeclaration",
        &[
            identifier("run"),
            RuntimeValue::array(vec![]),
            t,
            RuntimeValue::Undefined,
            RuntimeValue::array(vec![e.clone()]),
        ],
    );
    assert_ast_list_eq(property(&node, "withEffects"), std::slice::from_ref(&e));
    let text = render(&node);
    assert_eq!(text, "run(): T with E;");
    parse_ok(&format!("interface Runner {{ {text} }}"));
}

#[test]
fn interface_call_signature_create_accepts_trailing_with_effects() {
    let t = type_reference("T", &[], &[]);
    let e = type_reference("E", &[], &[]);

    let plain = create(
        "InterfaceCallSignature",
        &[
            RuntimeValue::array(vec![]),
            t.clone(),
            RuntimeValue::array(vec![]),
        ],
    );
    assert_ast_list_eq(property(&plain, "withEffects"), &[]);

    let node = create(
        "InterfaceCallSignature",
        &[
            RuntimeValue::array(vec![]),
            t,
            RuntimeValue::array(vec![]),
            RuntimeValue::array(vec![e.clone()]),
        ],
    );
    assert_ast_list_eq(property(&node, "withEffects"), std::slice::from_ref(&e));
    let text = render(&node);
    assert_eq!(text, "(): T with E;");
    parse_ok(&format!("interface Callable {{ {text} }}"));
}

#[test]
fn arrow_function_expression_create_accepts_trailing_with_effects() {
    let t = type_reference("T", &[], &[]);
    let e = type_reference("E", &[], &[]);
    let body = identifier("value");

    let plain = create(
        "ArrowFunctionExpression",
        &[
            RuntimeValue::array(vec![]),
            body.clone(),
            RuntimeValue::array(vec![]),
            RuntimeValue::Bool(false),
        ],
    );
    assert_ast_list_eq(property(&plain, "withEffects"), &[]);
    assert_eq!(render(&plain), "() => value");

    let node = create(
        "ArrowFunctionExpression",
        &[
            RuntimeValue::array(vec![]),
            body,
            RuntimeValue::array(vec![]),
            RuntimeValue::Bool(false),
            RuntimeValue::array(vec![e.clone()]),
        ],
    );
    assert_ast_list_eq(property(&node, "withEffects"), std::slice::from_ref(&e));
    call(&node, "setReturnType", &[t]);
    let text = render(&node);
    assert_eq!(text, "(): T with E => value");
    parse_ok(&format!("const run = {text};"));
}
