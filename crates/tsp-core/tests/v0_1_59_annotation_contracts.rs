use tsp::{check_project_sources, project::ProjectSource};

fn check(files: &[(&str, &str)]) -> Vec<tsp::ProjectCheckDiagnostic> {
    let sources = files
        .iter()
        .map(|(p, s)| ProjectSource::new(*p, *s))
        .collect::<Vec<_>>();
    check_project_sources(&sources)
}

const DECL: &str = r#"
export enum Shade { Red = 0, Blue }
export annotation Inner { constructor(public n: Int = 1) {} }
export annotation Outer { constructor(public inner: Inner, shades: Shade[]) {} }
"#;
const BARREL: &str = r#"export { Shade as Color, Inner as Leaf, Outer as Tree } from "./decl""#;

#[test]
fn annotation_types_and_enum_values_keep_their_defining_identity() {
    let main = r#"
import { Color, Leaf as Alias, Tree } from "./barrel"
import * as B from "./barrel"
import type { Shade as T } from "./decl"
annotation Local { constructor(shade: T, leaf: B.Leaf) {} }
@Tree(@Alias, [Color.Red, B.Color.Blue]) class One {}
@Local(B.Color.Red, @B.Leaf(2)) class Two {}
"#;
    let errors = check(&[
        ("main.tsp", main),
        ("barrel.tsp", BARREL),
        ("decl.tsp", DECL),
    ]);
    assert!(errors.is_empty(), "{errors:#?}");
    for (arg, wrong) in [("@Inner", "Color.Red"), ("@Alias", "Shade.Red")] {
        let main = format!(
            r#"
import {{ Leaf as Alias, Tree, Color }} from "./barrel"
annotation Inner {{}}
enum Shade {{ Red = 0 }}
@Tree({arg}, [{wrong}]) class Bad {{}}
"#
        );
        let errors = check(&[
            ("main.tsp", &main),
            ("barrel.tsp", BARREL),
            ("decl.tsp", DECL),
        ]);
        assert!(
            errors.iter().any(|e| e.diagnostic.code.as_deref()
                == Some("annotation-parameter-type")
                && e.diagnostic.message.contains("not assignable")),
            "{errors:#?}"
        );
    }
}

#[test]
fn nested_annotations_follow_reexported_type_aliases_to_their_declaration() {
    let decl = "export annotation Inner {}
export type Leaf = Inner";
    let barrel = r#"export type { Leaf as Renamed } from "./decl""#;
    let outer = r#"import type { Renamed } from "./barrel"
export annotation Outer { constructor(value: Renamed) {} }"#;
    let main = r#"import { Inner as Real } from "./decl"
import { Outer } from "./outer"
annotation Inner {}
@Outer(@Real) class C {}"#;
    for (input, valid) in [
        (main.to_string(), true),
        (main.replace("@Real", "@Inner"), false),
    ] {
        let errors = check(&[
            ("main.tsp", &input),
            ("outer.tsp", outer),
            ("barrel.tsp", barrel),
            ("decl.tsp", decl),
        ]);
        if valid {
            assert!(errors.is_empty(), "{errors:#?}");
        } else {
            assert!(
                errors.iter().any(|e| e.path.ends_with("main.tsp")
                    && e.diagnostic.code.as_deref() == Some("annotation-parameter-type")),
                "{errors:#?}"
            );
        }
    }
}

#[test]
fn different_namespace_annotations_can_share_a_name_on_one_target() {
    let source = "namespace A { export annotation Tag {} }
namespace B { export annotation Tag {} }
@A.Tag @B.Tag class C {}";
    assert!(tsp::check(source).is_empty());
    let errors = check(&[("main.tsp", source)]);
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn annotation_parameter_properties_are_readonly_through_imports_and_namespaces() {
    let pre = r#"import type { Leaf as A } from "./barrel"
import * as B from "./barrel""#;
    for (ty, write) in [
        ("A", "a.n = 3"),
        ("B.Leaf", "a.n++"),
        ("A", r#"a["n"] += 2"#),
        ("A", r#"const k = "n"; a[k] = 2"#),
    ] {
        let main = format!("{pre}\nfunction f(a: {ty}): Int {{ {write}; return a.n }}");
        let errors = check(&[
            ("main.tsp", &main),
            ("barrel.tsp", BARREL),
            ("decl.tsp", DECL),
        ]);
        assert!(
            errors
                .iter()
                .any(|e| e.diagnostic.code.as_deref() == Some("readonly-assignment")),
            "{main}: {errors:#?}"
        );
    }
    let errors = check(&[(
        "main.tsp",
        "annotation A { constructor(public n: Int) {} }\nfunction get(a: A): Int { return a.n }",
    )]);
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn compile_time_only_annotation_defaults_are_checked_in_their_declaration_phase() {
    let dep = r#"import { Evaluation, EvaluationTarget } from "std"
@Evaluation(EvaluationTarget.CompileTime) function pick(): Int { return 3 }
export annotation A { constructor(n: 3 = pick()) {} }"#;
    let main = r#"import { A } from "./dep"
@A class Good {}
@A(undefined) class AlsoGood {}"#;
    assert!(check(&[("dep.tsp", dep), ("main.tsp", main)]).is_empty());
    tsp::parse(dep).unwrap();
    tsp::expand(&format!("{dep}\n@A class C {{}}")).unwrap();
    tsp::resolve_source_with_target(&format!("{dep}\n@A class C {{}}"), Default::default())
        .unwrap();
    let bad = dep.replace("return 3", "return 4");
    let errors = check(&[("dep.tsp", &bad), ("main.tsp", main)]);
    assert!(
        errors.iter().any(|e| e
            .diagnostic
            .message
            .contains("annotation default value type")),
        "{errors:#?}"
    );
}

#[test]
fn enum_constants_flow_through_helpers_and_match_by_identity() {
    let main = r#"import { Evaluation, EvaluationTarget } from "std"
import * as B from "./barrel"
import { Color as C } from "./barrel"
@Evaluation(EvaluationTarget.CompileTime) function read(): C { return B.Color.Red }
@Evaluation(EvaluationTarget.CompileTime) function pick(x: C): Int {
 return match (x) { C.Red => 1, _ => 0 }
}
annotation Tag { constructor(x: C, n: 1) {} }
@Tag(read(), pick(C.Red)) class Subject {}
"#;
    let errors = check(&[
        ("main.tsp", main),
        ("barrel.tsp", BARREL),
        ("decl.tsp", DECL),
    ]);
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn retention_and_inheritance_are_observable_on_project_analysis() {
    use tsp::check::{
        analyze_project_sources_with_target, AnnotationRetention::*, AnnotationTarget::*,
    };
    let defs = r#"import { AnnotationRetention, Inherited, Repeatable, Retention } from "std"
@Inherited @Repeatable @Retention(AnnotationRetention.Binary)
export annotation Tag { constructor(n: Int) {} }
@Inherited @Retention(AnnotationRetention.Runtime) export annotation Flag {}
export annotation Local {}
"#;
    let base = r#"import { Tag, Flag, Local } from "./defs"
@Tag(1) @Tag(2) @Flag @Local export class Base { @Flag method(): void {} }
@Flag export interface Contract {}
"#;
    let leaf = r#"import { Parent } from "./barrel"
import type { Contract } from "./base"
import { Flag } from "./defs"
@Flag class Middle extends Parent {}
class Leaf extends Middle {}
class OnlyInterface implements Contract {}
"#;
    let files = [
        ProjectSource::new("leaf.tsp", leaf),
        ProjectSource::new("base.tsp", base),
        ProjectSource::new("barrel.tsp", r#"export { Base as Parent } from "./base""#),
        ProjectSource::new("defs.tsp", defs),
    ];
    let analysis = analyze_project_sources_with_target(&files, Default::default());
    assert!(
        analysis.diagnostics.is_empty(),
        "{:#?}",
        analysis.diagnostics
    );
    let effective = &analysis.effective_annotations;
    let on = |name: &str| {
        effective
            .iter()
            .filter(|a| {
                a.effective_on.path.ends_with("leaf.tsp")
                    && &leaf[a.effective_on.span.start..a.effective_on.span.end] == name
            })
            .collect::<Vec<_>>()
    };
    let instances = on("Leaf");
    assert_eq!(instances.len(), 3, "{instances:#?}");
    let tags: Vec<_> = instances
        .iter()
        .filter(|a| a.identity.ends_with("::Tag"))
        .collect();
    assert_eq!(tags.len(), 2);
    for (tag, text) in tags.iter().zip(["@Tag(1)", "@Tag(2)"]) {
        assert_eq!(tag.retention, Binary);
        assert_eq!(tag.target, ClassDeclaration);
        assert_eq!(
            &base[tag.application_span.start..tag.application_span.end],
            text
        );
        assert!(tag.declared_on.path.ends_with("base.tsp"));
    }
    assert!(instances
        .iter()
        .any(|a| a.retention == Runtime && a.declared_on.path.ends_with("leaf.tsp")));
    assert!(on("OnlyInterface").is_empty());
    assert_eq!(
        effective.iter().filter(|a| a.retention == Source).count(),
        1
    );
    assert!(effective
        .iter()
        .any(|a| a.target == ClassMethodDeclaration && a.declared_on == a.effective_on));
    assert!(effective
        .iter()
        .any(|a| a.target == InterfaceDeclaration && a.declared_on == a.effective_on));
}

#[test]
fn unused_annotation_checks_a_nonconstant_default_at_its_declaration() {
    let source = "annotation Bad { constructor(value: Int = getDefault()) {} }";
    let single = tsp::check(source);
    let project = check(&[("unused.tsp", source)]);
    for diagnostics in [
        single
            .diagnostics
            .iter()
            .map(|e| (e.phase, &e.diagnostic))
            .collect::<Vec<_>>(),
        project.iter().map(|e| (e.phase, &e.diagnostic)).collect(),
    ] {
        assert!(
            diagnostics.iter().any(|(phase, d)| {
                *phase == tsp::CheckPhase::Validate
                    && d.code.as_deref() == Some("annotation-parameter-type")
                    && &source[d.span.start..d.span.end] == "getDefault()"
            }),
            "{diagnostics:#?}"
        );
    }
}

#[test]
fn applying_a_default_still_type_checks_the_compile_time_helper_arguments() {
    let source = r#"import { Evaluation, EvaluationTarget } from "std"
@Evaluation(EvaluationTarget.CompileTime) function pick(n: Int): Int { return 3 }
annotation A { constructor(value: 3 = pick("wrong")) {} }
@A class Use {}
"#;
    let errors = check(&[("main.tsp", source)]);
    let single = tsp::check(source);
    let resolved = tsp::resolve_source_with_target(source, Default::default()).unwrap_err();
    assert!(
        resolved
            .iter()
            .any(|d| d.code.as_deref() == Some("argument-type")),
        "{resolved:#?}"
    );
    for diagnostics in [
        single
            .diagnostics
            .iter()
            .map(|e| (e.phase, &e.diagnostic))
            .collect::<Vec<_>>(),
        errors.iter().map(|e| (e.phase, &e.diagnostic)).collect(),
    ] {
        assert!(
            diagnostics.iter().any(|(phase, d)| {
                *phase == tsp::CheckPhase::Resolve
                    && d.code.as_deref() == Some("argument-type")
                    && &source[d.span.start..d.span.end] == "pick"
            }),
            "{diagnostics:#?}"
        );
    }
}

#[test]
fn array_data_read_from_an_annotation_stays_readonly_through_aliases() {
    let source = "type Numbers = Int[][]
annotation A { constructor(public n: Numbers) {} }
function edit(a: A): void { const xs = a.n; xs[0][0] = 2 }";
    let errors = check(&[("app.tsp", source)]);
    assert!(
        errors.iter().any(
            |e| e.diagnostic.code.as_deref() == Some("operator-protocol")
                && e.diagnostic.message.contains("IndexWritable")
        ),
        "{errors:#?}"
    );
}
