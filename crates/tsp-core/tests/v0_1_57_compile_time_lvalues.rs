use tsp::check_project_sources;
use tsp::project::ProjectSource;

fn diagnostics(sources: &[ProjectSource]) -> Vec<(String, String)> {
    check_project_sources(sources)
        .into_iter()
        .map(|diagnostic| {
            (
                diagnostic
                    .diagnostic
                    .code
                    .unwrap_or_else(|| diagnostic.phase.label().to_owned()),
                diagnostic.diagnostic.message,
            )
        })
        .collect()
}

fn assert_clean(sources: &[ProjectSource]) {
    let found = diagnostics(sources);
    assert!(found.is_empty(), "expected no diagnostics: {found:#?}");
}

fn assert_diagnostic(sources: &[ProjectSource], code: &str, message: &str) {
    let found = diagnostics(sources);
    assert!(
        found.iter().any(|(found_code, found_message)| {
            found_code == code && found_message.contains(message)
        }),
        "expected [{code}] {message:?}: {found:#?}"
    );
}

fn project(lib: &str, main: &str) -> Vec<ProjectSource> {
    vec![
        ProjectSource::new("lib.tsp", lib),
        ProjectSource::new("main.tsp", main),
    ]
}

const CT: &str = "@Evaluation(EvaluationTarget.CompileTime)";
const IMPL: &str = "import { Evaluation, EvaluationTarget } from \"std\"\n";

fn marker_main(imports: &str, calls: &[(&str, &str)]) -> String {
    let markers = calls
        .iter()
        .map(|(function, class)| format!("@Marker({function}())\nclass {class} {{}}\n"))
        .collect::<String>();
    format!(
        r#"
import {{ {imports} }} from "./lib"

annotation Marker {{
  constructor(public value: Number) {{}}
}}

{markers}
"#
    )
}

#[test]
fn writes_array_index_assignments_during_compile_time_evaluation() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function indexWrite(): Number {{
  let values = [1, 2, 3]
  values[1] = 40
  if (values[1] != 40) {{ return 1 / 0 }}
  if (values[0] != 1) {{ return 1 / 0 }}
  if (values[2] != 3) {{ return 1 / 0 }}
  return values[1]
}}
"#
        ),
        &marker_main("indexWrite", &[("indexWrite", "Subject")]),
    );
    assert_clean(&sources);
}

#[test]
fn writes_compound_and_update_array_lvalues() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function compoundAndUpdate(): Number {{
  let values = [1, 2, 3]
  values[2] += 1
  let postIncrement = values[0]++
  let preDecrement = --values[0]
  if (postIncrement != 1) {{ return 1 / 0 }}
  if (preDecrement != 1) {{ return 1 / 0 }}
  if (values[0] != 1) {{ return 1 / 0 }}
  if (values[1] != 2) {{ return 1 / 0 }}
  if (values[2] != 4) {{ return 1 / 0 }}
  return values[2]
}}
"#
        ),
        &marker_main("compoundAndUpdate", &[("compoundAndUpdate", "Subject")]),
    );
    assert_clean(&sources);
}

#[test]
fn reports_stable_compile_time_errors_for_invalid_write_indices() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function outOfBounds(): Number {{
  let values = [1]
  values[2] = 3
  return 0
}}

{CT}
export function negative(): Number {{
  let values = [1]
  values[-1] = 3
  return 0
}}

{CT}
export function fractional(): Number {{
  let values = [1]
  values[0.5] = 3
  return 0
}}
"#
        ),
        &marker_main(
            "outOfBounds, negative, fractional",
            &[
                ("outOfBounds", "OutOfBounds"),
                ("negative", "Negative"),
                ("fractional", "Fractional"),
            ],
        ),
    );
    let found = diagnostics(&sources);
    assert_eq!(found.len(), 3, "unexpected diagnostics: {found:#?}");
    assert!(
        found
            .iter()
            .all(|(code, _)| code == "compile-time-evaluation"),
        "unexpected diagnostics: {found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|(_, message)| message.contains("out of bounds")),
        "missing out-of-bounds diagnostic: {found:#?}"
    );
    assert_eq!(
        found
            .iter()
            .filter(|(_, message)| message.contains("non-negative integer"))
            .count(),
        2,
        "expected negative and fractional index diagnostics: {found:#?}"
    );
}

#[test]
fn reports_clear_errors_for_read_only_write_targets() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function writeString(): Number {{
  let text = "abc"
  text[0] = "z"
  return 0
}}

{CT}
export function writeNonArray(): Number {{
  let value = 1
  value[0] = 2
  return 0
}}

{CT}
export function writeMember(): Number {{
  let value = 1
  value.field = 2
  return 0
}}
"#
        ),
        &marker_main(
            "writeString, writeNonArray, writeMember",
            &[
                ("writeString", "StringTarget"),
                ("writeNonArray", "NumberTarget"),
                ("writeMember", "MemberTarget"),
            ],
        ),
    );
    let found = diagnostics(&sources);
    assert_eq!(found.len(), 3, "unexpected diagnostics: {found:#?}");
    assert!(
        found
            .iter()
            .all(|(code, _)| code == "compile-time-evaluation"),
        "unexpected diagnostics: {found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|(_, message)| message.contains("String") && message.contains("immutable")),
        "missing immutable String diagnostic: {found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|(_, message)| message.contains("Number") && message.contains("index")),
        "missing non-array index diagnostic: {found:#?}"
    );
    assert!(
        found.iter().any(|(_, message)| message.contains("member")),
        "missing member assignment diagnostic: {found:#?}"
    );
}

#[test]
fn writes_nested_array_indices_and_shares_array_arguments() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
function replaceFirst(values: Array<Number>): Array<Number> {{
  values[0] = 99
  return values
}}

{CT}
export function nestedWrite(): Number {{
  let matrix = [[1, 2], [3, 4]]
  matrix[0][1] = 9
  if (matrix[0][1] != 9) {{ return 1 / 0 }}
  if (matrix[0][0] != 1) {{ return 1 / 0 }}
  if (matrix[1][0] != 3) {{ return 1 / 0 }}
  if (matrix[1][1] != 4) {{ return 1 / 0 }}
  return matrix[0][1]
}}

{CT}
export function argumentReferenceSemantics(): Number {{
  let original = [1, 2, 3]
  let updated = replaceFirst(original)
  if (original[0] != 99) {{ return 1 / 0 }}
  if (updated[0] != 99) {{ return 1 / 0 }}
  if (updated[1] != 2) {{ return 1 / 0 }}
  return updated[0]
}}
"#
        ),
        &marker_main(
            "nestedWrite, argumentReferenceSemantics",
            &[
                ("nestedWrite", "Nested"),
                ("argumentReferenceSemantics", "Arguments"),
            ],
        ),
    );
    assert_clean(&sources);
}

#[test]
fn keeps_identifier_assignment_short_circuits_and_budgets_intact() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function identifierWrite(): Number {{
  let value = 1
  value = value + 41
  if (value != 42) {{ return 1 / 0 }}
  return value
}}

{CT}
export function logicalShortCircuits(): Number {{
  let values = [0, 1]
  values[0] ||= 2
  values[1] &&= 3
  let missing = null
  missing ??= values[0] + values[1]
  if (values[0] != 2) {{ return 1 / 0 }}
  if (values[1] != 3) {{ return 1 / 0 }}
  if (missing != 5) {{ return 1 / 0 }}
  return values[1]
}}
"#
        ),
        &marker_main(
            "identifierWrite, logicalShortCircuits",
            &[
                ("identifierWrite", "Identifier"),
                ("logicalShortCircuits", "Logical"),
            ],
        ),
    );
    assert_clean(&sources);
}

#[test]
fn index_writes_still_respect_instruction_and_result_size_budgets() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function endlessWrite(): Number {{
  let values = [0]
  let index = 0
  while (true) {{
    values[index] = index
    index = (index + 1) % 1
  }}
  return 0
}}
"#
        ),
        &marker_main("endlessWrite", &[("endlessWrite", "Endless")]),
    );
    assert_diagnostic(&sources, "compile-time-evaluation", "instruction budget");
}

#[test]
fn index_writes_still_respect_result_size_budget() {
    let oversized = std::iter::repeat_n("0", 1001)
        .collect::<Vec<_>>()
        .join(", ");
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function oversizedResult(): Array<Number> {{
  let values = [{oversized}]
  values[0] = 1
  return values
}}
"#
        ),
        &marker_main("oversizedResult", &[("oversizedResult", "Oversized")]),
    );
    assert_diagnostic(&sources, "compile-time-evaluation", "result-size budget");
}
