//! Full-corpus parse validation for the standard library declarations.
//!
//! Every `stdlib/std/*.d.tsp` file is parsed unchanged and must produce zero
//! diagnostics against the current `grammar.ebnf`.

use std::fs;
use std::path::PathBuf;

use tsp_diagnostics::SourceId;
use tsp_syntax::parse_declaration;

fn stdlib_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../stdlib/std")
}

fn line_of(text: &str, offset: u32) -> usize {
    1 + text.as_bytes()[..offset as usize]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count()
}

#[test]
fn parses_every_stdlib_declaration() {
    let dir = stdlib_dir();
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", dir.display()))
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension().and_then(|ext| ext.to_str()) == Some("tsp")).then_some(path)
        })
        .collect();
    files.sort();
    assert_eq!(files.len(), 10, "expected 10 stdlib .d.tsp files");

    for path in files {
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("stdlib file name is valid UTF-8");
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        let result = parse_declaration(SourceId(0), &text);
        let diagnostics: Vec<_> = result.diagnostics.iter().collect();

        println!(
            "=== {file_name}: {} item(s), {} diagnostic(s) ===",
            result.file.items.len(),
            diagnostics.len()
        );
        for diagnostic in &diagnostics {
            let offset = diagnostic
                .labels
                .iter()
                .find(|label| label.is_primary)
                .or_else(|| diagnostic.labels.first())
                .map_or(0, |label| label.span.start);
            println!("  line {}: {}", line_of(&text, offset), diagnostic.message);
        }

        assert!(
            diagnostics.is_empty(),
            "{file_name} must parse without diagnostics, got {diagnostics:#?}"
        );
    }
}
