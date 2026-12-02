use tsp::project::ProjectSource;
use tsp::{check_project_sources, ProjectCheckDiagnostic};

fn diagnostics(source: &str) -> Vec<ProjectCheckDiagnostic> {
    check_project_sources(&[ProjectSource::new("main.tsp", source)])
}

fn annotation(expression: &str) -> String {
    format!("annotation Expect {{ constructor(value: true) {{}} }}\n@Expect({expression}) class Subject {{}}")
}

fn compile_time(expression: &str) -> String {
    format!(
        "import {{ Evaluation, EvaluationTarget }} from 'std'\n\
         @Evaluation(EvaluationTarget.CompileTime) function probe(): Boolean {{ return {expression} }}\n{}",
        annotation("probe()")
    )
}

fn macro_program(expression: &str) -> String {
    format!(
        "import type {{ ClassDeclaration }} from 'std/ast'\n\
         import {{ createClassDeclaration }} from 'std/ast'\n\
         macro Probe(target: ClassDeclaration): ClassDeclaration {{\n\
           if ({expression}) {{ return createClassDeclaration('Verified', []) }}\n\
           return target\n}}\n\
         @Probe class Original {{}}\nconst verified = new Verified()"
    )
}

#[test]
fn all_evaluators_compute_the_same_exact_integers() {
    let expression = [
        "0x1_00000000000000000000000000000000n === 340282366920938463463374607431768211456n",
        "BigInt('  +00340282366920938463463374607431768211456  ') == (2n ** 128n)",
        "BigInt('0X100000000000000000000000000000000') == (1n << 128n)",
        "BigInt('0O21') == 0b1_0001n",
        "BigInt(true) == 1n && BigInt('') == 0n && !Boolean(0x0_0n)",
        "((1n << 150n) + 7n - (1n << 150n)) === 7n",
        "(-((1n << 160n) * 3n) - 1n) / 3n == -(1n << 160n)",
        "(-((1n << 160n) * 3n) - 1n) % 3n == -1n",
        "(~(1n << 200n) & -1n) == -((1n << 200n) + 1n)",
        "(((1n << 161n) | 3n) ^ 3n) == (1n << 161n)",
        "(17n << -2n) == 4n && (-17n >> 2n) == -5n && (17n >> -2n) == 68n",
        "(-2n >> (1n << 200n)) == -1n && (1n << -(1n << 200n)) == 0n",
        "(0n << (1n << 200n)) == 0n && 0n ** 0n == 1n",
        "(-1n) ** ((1n << 200n) + 1n) == -1n && 1n ** (1n << 200n) == 1n",
        "String(-(2n ** 128n)) == '-340282366920938463463374607431768211456'",
        "BigInt(Number(2n ** 200n)) == (2n ** 200n)",
        "(2n ** 200n) > (2n ** 200n) - 1n && 0x10n !== 15n",
    ]
    .map(|condition| format!("({condition})"))
    .join(" && ");
    for source in [
        annotation(&expression),
        compile_time(&expression),
        macro_program(&expression),
    ] {
        let errors = diagnostics(&source);
        assert!(errors.is_empty(), "{source}\n{errors:#?}");
    }
}

#[test]
fn invalid_operations_report_the_expression_in_each_evaluator() {
    for (expression, message) in [
        ("1n / 0n", "divide by zero"),
        ("1n % 0n", "divide by zero"),
        ("2n ** -3n", "non-negative"),
        ("1n >>> 1n", "unsigned right shift"),
        ("BigInt('1_2')", "integer String"),
        ("BigInt('-0x1')", "integer String"),
        ("BigInt(1.5)", "finite integral Number"),
        ("2n ** (2n ** 200n)", "BigInt size budget exceeded"),
        ("1n << (1n << 200n)", "BigInt size budget exceeded"),
    ] {
        let comparison = format!("({expression}) == 0n");
        for (source, code) in [
            (annotation(&comparison), "annotation-parameter-type"),
            (compile_time(&comparison), "compile-time-evaluation"),
            (
                macro_program(&comparison),
                if message.contains("budget") {
                    "macro-budget-exceeded"
                } else {
                    "macro-execution"
                },
            ),
        ] {
            let errors = diagnostics(&source);
            assert!(
                errors.iter().any(|error| {
                    let diagnostic = &error.diagnostic;
                    diagnostic.code.as_deref() == Some(code)
                        && diagnostic.message.contains(message)
                        && &source[diagnostic.span.start..diagnostic.span.end] == expression
                }),
                "{expression}: {errors:#?}"
            );
        }
    }
}

#[test]
fn compile_time_updates_and_cache_keys_preserve_values_above_i128() {
    let source = r#"
import { Evaluation, EvaluationTarget } from 'std'
@Evaluation(EvaluationTarget.CompileTime)
function next(value: BigInt): BigInt {
    let n = value
    n++
    const saved = n--
    return saved
}
annotation Expect { constructor(value: true) {} }
@Expect(next((1n << 150n) + 1n) - next(1n << 150n) == 1n)
class Subject {}
"#;
    let errors = diagnostics(source);
    assert!(errors.is_empty(), "{errors:#?}");
}
