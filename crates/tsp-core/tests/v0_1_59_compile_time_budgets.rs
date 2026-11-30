use tsp::project::ProjectSource;
use tsp::{check_project_sources, CheckPhase};

fn string_growth_source(assignment: &str, iterations: usize) -> ProjectSource {
    ProjectSource::new(
        "main.tsp",
        format!(
            r#"
import {{ Evaluation, EvaluationTarget }} from "std"

@Evaluation(EvaluationTarget.CompileTime)
function amplify(iterations: Number): Number {{
  let text = "é"
  let index = 0
  while (index < iterations) {{
    {assignment}
    index = index + 1
  }}
  if (text[2047] != "é") {{ return 1 / 0 }}
  return 1
}}

annotation Marker {{
  constructor(public value: Number) {{}}
}}

@Marker(amplify({iterations}))
class Subject {{}}
"#
        ),
    )
}

#[test]
fn string_concatenation_respects_cumulative_memory_budget() {
    for (assignment, budget_span) in [
        ("text = text + text", "text + text"),
        ("text += text", "text += text"),
    ] {
        let diagnostics = check_project_sources(&[string_growth_source(assignment, 11)]);
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");

        let source = string_growth_source(assignment, 12);
        let diagnostics = check_project_sources(std::slice::from_ref(&source));
        let [diagnostic] = diagnostics.as_slice() else {
            panic!("expected one budget diagnostic: {diagnostics:#?}");
        };
        assert_eq!(diagnostic.phase, CheckPhase::Validate);
        assert_eq!(
            diagnostic.diagnostic.code.as_deref(),
            Some("compile-time-evaluation")
        );
        assert_eq!(
            diagnostic.diagnostic.message,
            "compile-time evaluation memory budget exceeded"
        );
        let span = diagnostic.diagnostic.span;
        assert_eq!(source.source.get(span.start..span.end), Some(budget_span));
    }
}
