use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tsp::project::{check_modules, normalize_project_path, ProjectSource};
use tsp::{check_project, CheckPhase};

static NEXT_PROJECT: AtomicUsize = AtomicUsize::new(0);

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "tsp parse failure project {} {}",
            std::process::id(),
            NEXT_PROJECT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create temporary project");
        Self { root }
    }

    fn write(&self, relative: &str, source: &str) {
        fs::write(self.root.join(relative), source).expect("write temporary project file");
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn check_modules_includes_parse_failures() {
    let diagnostics = check_modules(&[ProjectSource::new("src/bad.tsp", "class Broken {")]);

    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.path == normalize_project_path(std::path::Path::new("src/bad.tsp"))
                && diagnostic.diagnostic.code.as_deref() == Some("parse-error")
        }),
        "expected a parse-error diagnostic, got {diagnostics:#?}"
    );
}

#[test]
fn check_modules_does_not_duplicate_parse_failures() {
    let diagnostics = check_modules(&[ProjectSource::new("src/bad.tsp", "class Broken {")]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some("parse-error"))
            .count(),
        1,
        "expected exactly one parse-error diagnostic, got {diagnostics:#?}"
    );
}

#[test]
fn check_project_reports_parse_failures_in_the_parse_phase() {
    let project = TempProject::new();
    project.write("bad.tsp", "class Broken {");

    let checked = check_project(&project.root, "bad.tsp");
    let parse_diagnostics = checked
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Parse)
        .collect::<Vec<_>>();
    assert_eq!(
        parse_diagnostics.len(),
        1,
        "expected exactly one parse diagnostic, got {:#?}",
        checked.diagnostics
    );
    assert_eq!(
        parse_diagnostics[0].diagnostic.code.as_deref(),
        Some("parse-error"),
        "{:#?}",
        checked.diagnostics
    );
}

#[test]
fn importing_a_malformed_file_reports_the_cause_at_its_opening_brace() {
    let project = TempProject::new();
    let bad = "export const value = { key: 1 }";
    project.write("bad.tsp", bad);
    project.write(
        "main.tsp",
        r#"import { value } from "./bad"
           export * from "./bad"
           const load = import("./bad")"#,
    );
    let result = check_project(&project.root, "main.tsp");
    let [only] = result.diagnostics.as_slice() else {
        panic!("{:#?}", result.diagnostics);
    };
    assert_eq!(only.phase, CheckPhase::Parse);
    assert_eq!(only.diagnostic.message, "expected an expression, found `{`");
    let span = only.diagnostic.span;
    assert_eq!(&bad[span.start..span.end], "{");
}

#[test]
fn ambiguous_imports_count_all_files_even_when_a_candidate_has_invalid_syntax() {
    let project = TempProject::new();
    project.write("lib.tsp", "const value = {}");
    project.write("lib.d.tsp", "export declare const value: Number");
    project.write("main.tsp", r#"import { value } from "./lib""#);
    let result = check_project(&project.root, "main.tsp");
    let mut codes: Vec<_> = result.diagnostics.iter().map(|d| d.code()).collect();
    codes.sort();
    assert_eq!(codes, ["ambiguous-module", "parse-error"]);
}
