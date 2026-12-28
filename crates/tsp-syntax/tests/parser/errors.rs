use super::common::*;

// ----------------------------------------------------------------------
// Negative cases: deleted syntax, forbidden commas, invalid placements
// ----------------------------------------------------------------------

#[test]
fn rejects_trailing_commas_everywhere() {
    let cases = [
        "f(1,);",
        "function f(a: Int,) { }",
        "let a = [1,];",
        "type T = [Int,];",
        "type T = Map<Int,>;",
        "function f<T,>() { }",
        "enum E { A, }",
        "enum E { A(Int,), }",
        "import { A, } from \"x\";",
        "export { A, } from \"x\";",
        "let [a,] = xs;",
        "match (x) { [a,] => 1 };",
        "match (x) { 1 => 2, };",
        "let f = (a: Int,) => a;",
        "type T = match (X) { X => Y, };",
    ];
    for source in cases {
        parse_err(source, "trailing comma is not allowed");
    }
}

#[test]
fn rejects_deleted_and_invalid_syntax() {
    parse_err("var x = 1;", "`var` declarations were removed");
    parse_err("switch (x) { case 1: }", "`switch` statements were removed");
    parse_err("case 1:", "`case` clauses");
    parse_err("let x = { a: 1 };", "object literals were removed");
    parse_err(
        "L: if (x) { }",
        "labels are only allowed before loop statements",
    );
    parse_err("delete obj.x;", "`delete` operator was removed");
    parse_err(
        "let x = in y;",
        "the `in` operator is only valid in a `for...in` statement",
    );
    parse_err("let x = a!;", "postfix `!` was removed");
    parse_err("let x = void 0;", "the `void` operator was removed");
    parse_err(
        "let f = function () { };",
        "anonymous `function` expressions were removed",
    );
    parse_err("let C = class { };", "class expressions are not supported");
    parse_err(
        "type T { if (x) { } }",
        "`if`/`else` statements are not allowed in a type block",
    );
    parse_err("type T { { } }", "nested type blocks are not allowed");
    parse_err(
        "type T { export type X = Int; }",
        "`export` is not allowed inside a type block",
    );
    parse_err(
        "enum E { A, B(x: Int) }",
        "cannot mix constant and tagged enum members",
    );
    parse_err(
        "enum E { A(x: Int), B }",
        "cannot mix constant and tagged enum members",
    );
    parse_err(
        "export declare class X { }",
        "`declare` is only allowed before `global`",
    );
    parse_err(
        "declare class X { }",
        "`declare` is only allowed before `global`",
    );
    parse_err(
        "function f(...rest?: Int[]) { }",
        "rest parameter cannot be optional",
    );
    parse_err(
        "function f(...rest: Int[] = []) { }",
        "rest parameter cannot be optional or have a default value",
    );
    parse_err("using [a] = x;", "`using` does not support destructuring");
    parse_err(
        "type T = readonly Int;",
        "`readonly` type modifier must be applied to an array or tuple type",
    );
    parse_err(
        "interface I { default x: Int; }",
        "`default` is only allowed on interface methods and accessors",
    );
    parse_err(
        "@ann class C { @ann static { } }",
        "static blocks cannot carry annotations",
    );
    parse_err(
        "class C { static constructor() { } }",
        "class constructors cannot be static, abstract, or readonly",
    );
}

#[test]
fn rejects_try_without_catch_or_finally() {
    parse_err(
        "try { a(); }",
        "`try` requires at least one `catch` or `finally` clause",
    );
}

#[test]
fn rejects_malformed_generics_and_types_without_panicking() {
    let cases = [
        "type T = Array<>;",
        "let x = f<>(1);",
        "type T = Map<Int, String;",
        "type T = [Int, String;",
        "type T = A extends B;",
        "type T = Array<Int>>;",
        "match (x) { ( || ) => 1 };",
        "quote { ${ } };",
    ];
    for source in cases {
        let _ = parse_err_any(source);
    }
}

#[test]
fn rejects_default_on_non_method_interface_members() {
    parse_err(
        "interface I { default new(): I; }",
        "`default` is only allowed on interface methods and accessors",
    );
    parse_err(
        "interface I { default readonly x: Int; }",
        "`default` is only allowed on interface methods and accessors",
    );
}

// ----------------------------------------------------------------------
