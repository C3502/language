use tsp::check;

fn codes(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|d| d.code().to_owned())
        .collect()
}

#[test]
fn int_patterns_compare_values_across_radices_without_truncation() {
    for (value, equivalent) in [
        ("16", "0x10"),
        ("-16", "-0o20"),
        ("0", "-0b0"),
        ("9223372036854775807", "0x7fff_ffff_ffff_ffff"),
    ] {
        assert_eq!(
            codes(&format!(
                "function f(x: Int) {{ match(x) {{ {value} => 1, {equivalent} => 2, _ => 0 }} }}"
            )),
            ["duplicate-match-pattern"]
        );
        assert!(codes(&format!(
            "function f(x: {equivalent}): Int {{ return match(x) {{ {equivalent} => 1 }} }}"
        ))
        .is_empty());
    }
    assert!(codes("function f(x: Int) { match(x){0x10=>1,17=>2,_=>0} }").is_empty());
    assert_eq!(
        codes("type F<T> { return match(T) { 0x10=>Int, 16=>String, _=>never } }"),
        ["duplicate-match-pattern"]
    );
}

#[test]
fn constant_enum_aliases_cover_the_same_value_but_guards_do_not() {
    for (members, first, alias) in [("A=0, B=0", "A", "B"), ("A=\"x\", B=\"x\"", "B", "A")] {
        let prefix = format!("enum E {{ {members} }} function f(x:E):Int ");
        assert!(codes(&format!("{prefix}{{ return match(x) {{ E.{first}=>1 }} }}")).is_empty());
        assert_eq!(
            codes(&format!(
                "{prefix}{{ return match(x) {{ E.{first}=>1,E.{alias}=>2 }} }}"
            )),
            ["duplicate-match-pattern"]
        );
        assert!(codes(&format!(
            "{prefix}{{ return match(x) {{ E.{first} if(false)=>1,E.{alias}=>2 }} }}"
        ))
        .is_empty());
    }
    assert!(
        codes("enum E { A=0, B=1 } function f(x:E):Int {return match(x){E.A=>1,E.B=>2}}")
            .is_empty()
    );
    assert_eq!(
        codes("enum E {A=0,B=0} function f(x:unknown):Int {return match(x){E.A=>1,E.B=>2,_=>0}}"),
        ["duplicate-match-pattern"]
    );
    assert!(codes(
        "enum E {A=0} enum F {B=0} function f(x:unknown):Int {return match(x){E.A=>1,F.B=>2,_=>0}}"
    )
    .is_empty());
}

#[test]
fn evaluated_functions_accept_special_number_patterns() {
    let source = r#"
import { Evaluation, EvaluationTarget } from "std"
@Evaluation(EvaluationTarget.CompileTime)
function classify(x: Float): Int {
    return match(x) { NaN=>1, Infinity=>2, -Infinity=>3, _=>4 }
}
annotation Expected { constructor(value: 4) {} }
@Expected(classify(1.0))
class Result {}
"#;
    assert_eq!(codes(source), Vec::<String>::new());
}

#[test]
fn fixed_tuple_length_rules_apply_even_before_a_catch_all_or_guard() {
    for pattern in ["[]", "[a,b]", "[_,_,..._]", "[_,...[a]]", "[a,b] if(true)"] {
        let source = format!(
            "function f(x: readonly [Int]):Int {{ return match(x) {{ {pattern}=>1,_=>0 }} }}"
        );
        assert_eq!(codes(&source), ["unreachable-match-arm"], "{source}");
    }
    assert!(codes("function f(x:[Int]):Int {return match(x){[n,..._]=>1}}").is_empty());
    assert!(codes("function f(x:Int[]):Int {return match(x){[a,b]=>1,_=>0}}").is_empty());
}

#[test]
fn constant_enum_patterns_preserve_identity_and_work_in_nested_and_imported_domains() {
    let library =
        tsp::project::ProjectSource::new("lib.tsp", "export enum E { A=1-1, B=E.A, C=1 }");
    let source = tsp::project::ProjectSource::new(
        "app.tsp",
        r#"
import { E as Alias } from "./lib"
function simple(x:Alias):Int {return match(x){Alias.B=>1,Alias.C=>2}}
function nested(x:[Alias]):Int {return match(x){[Alias.A]=>1,[Alias.C]=>2}}
"#,
    );
    let result = tsp::check_project_sources(&[library, source]);
    assert!(result.is_empty(), "{result:?}");

    assert_eq!(
        codes("enum E {A=0,B=0,C=1} function f(x:E):Int {return match(x){(E.A || E.B)=>1,E.C=>2}}"),
        ["duplicate-match-pattern"]
    );
    assert!(codes("enum E { A, B=0 } function f(x:E):Int {return match(x){E.A=>1}}").is_empty());
    assert!(
        codes("enum E { A=1, B, C=2 } function f(x:E):Int {return match(x){E.A=>1,E.C=>2}}")
            .is_empty()
    );
}

#[test]
fn enum_aliases_match_when_a_compile_time_value_is_required() {
    let result = check(
        r#"
import { Evaluation, EvaluationTarget } from "std"
enum E { A=0, B=0, C=1 }
@Evaluation(EvaluationTarget.CompileTime)
function read(): Int { return match(E.B) { E.A=>7, E.C=>8 } }
annotation Expected { constructor(value: 7) {} }
@Expected(read())
class Subject {}
"#,
    );
    assert!(result.is_empty(), "{:?}", result.diagnostics);
}

#[test]
fn tuple_length_checks_respect_tuple_unions_and_nested_lengths() {
    let result = check(
        r#"

function read(x: [Int] | [Int,Int]): Int {
    return match(x) { [n]=>n, [a,b]=>a+b }
}
"#,
    );
    assert!(result.is_empty(), "{:?}", result.diagnostics);
    assert_eq!(
        codes("function f(x:[[Int]]):Int {return match(x){[[a,b]]=>1,_=>0}}"),
        ["unreachable-match-arm"]
    );
}

#[test]
fn macro_matches_float_and_int_patterns_by_value() {
    let result = check(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
macro Rename(target: ClassDeclaration): ClassDeclaration {
    const floating = match(1.5) { 1.5=>"F", _=>"Wrong" }
    const integer = match(0x10) { 16=>"B", _=>"Wrong" }
    return ClassDeclaration.create(Identifier.create(floating + integer))
}
@Rename
class Original {}
"#,
    );
    assert!(result.is_empty(), "{:?}", result.diagnostics);
}
