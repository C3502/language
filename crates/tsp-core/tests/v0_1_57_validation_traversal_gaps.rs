use tsp::parse;

fn parse_error_contains(source: &str, expected: &str) -> Vec<tsp::Diagnostic> {
    let diagnostics = parse(source).expect_err("expected source to fail parsing");
    let messages = diagnostics
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        messages.contains(expected),
        "expected an error containing `{expected}` for:\n{source}\nfound:\n{messages}"
    );
    diagnostics
}

#[test]
fn rejects_local_declarations_inside_expression_owned_bodies() {
    for (source, expected) in [
        (
            "const run = () => { type Local = Number }",
            "`type` aliases are only allowed",
        ),
        (
            "const run = () => { import \"./module\" }",
            "`import` declarations are only allowed",
        ),
        (
            "const run = function* (): void { export { run } }",
            "`export` declarations are only allowed",
        ),
        (
            "const run = () => { declare global { interface Number {} } }",
            "`declare global` is only allowed at module top level",
        ),
        (
            "const result = match (value) { _ => { type Local = Number } }",
            "`type` aliases are only allowed",
        ),
        (
            "const run = ready ? (() => { type Local = Number }) : (() => 0)",
            "`type` aliases are only allowed",
        ),
        (
            "const run = function* (value = () => { type Local = Number }): void {}",
            "`type` aliases are only allowed",
        ),
        (
            "const [run = () => { type Local = Number }] = []",
            "`type` aliases are only allowed",
        ),
        (
            "class Example { field = () => { type Local = Number } }",
            "`type` aliases are only allowed",
        ),
    ] {
        parse_error_contains(source, expected);
    }
}

#[test]
fn rejects_member_and_heritage_conflicts_in_class_expressions() {
    parse_error_contains(
        "const Example = class { value: Number; value: String }",
        "duplicate class member `value`",
    );
    parse_error_contains(
        "interface Parent {}\nconst Example = class implements Parent, Parent {}",
        "duplicate inherited type `Parent`",
    );
    for source in [
        "const Example = class Loop extends Loop {}",
        "const Example = class Loop extends (Loop) {}",
    ] {
        let diagnostics = tsp::check(source).diagnostics;
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.diagnostic.message.contains("temporal dead zone")),
            "{source}\n{diagnostics:#?}"
        );
    }
}

#[test]
fn validates_class_expression_heritage_against_the_enclosing_scope() {
    for (source, code, message) in [
        (
            "interface Parent {}\nconst Example = class extends Parent {}",
            "class-extends-interface",
            "cannot extend interface `Parent`",
        ),
        (
            "namespace Parent {}\nconst Example = class extends Parent {}",
            "invalid-heritage",
            "namespace `Parent` cannot be a heritage target",
        ),
        (
            "interface Parent {}\nconst Example = class extends (Parent) {}",
            "class-extends-interface",
            "cannot extend interface `Parent`",
        ),
    ] {
        let diagnostics = parse_error_contains(source, message);
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some(code)),
            "{source}\n{diagnostics:#?}"
        );
    }
}

#[test]
fn rejects_inheritance_cycles_inside_function_and_arrow_bodies() {
    parse_error_contains(
        "class Loop extends (Loop) {}",
        "circular inheritance involving",
    );
    parse_error_contains(
        "function build(): void { class A extends B {} class B extends A {} }",
        "circular inheritance involving",
    );
    parse_error_contains(
        "const build = () => { class A extends B {} class B extends A {} }",
        "circular inheritance involving",
    );
    parse_error_contains(
        "class Container { build(): void { class A extends B {} class B extends A {} } }",
        "circular inheritance involving",
    );
}
