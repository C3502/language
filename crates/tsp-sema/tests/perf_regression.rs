//! Performance regression tests for semantic analysis and position queries.
//!
//! These tests print their measured timings and enforce generous upper bounds
//! so that cache regressions, linear position scans, and quadratic overload or
//! enum handling fail loudly instead of silently slowing the compiler down.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tsp_sema::{
    ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget, SemanticModel,
};

fn hello_source() -> (String, String) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello.tsp");
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
    (path.to_string_lossy().into_owned(), text)
}

fn entry_source_id(model: &SemanticModel) -> tsp_diagnostics::SourceId {
    model.modules().module(model.modules().entry).source_id
}

fn identifier_offsets(text: &str) -> Vec<u32> {
    let mut offsets = Vec::new();
    let mut previous_is_ident = false;
    for (index, byte) in text.bytes().enumerate() {
        let is_ident = byte.is_ascii_alphanumeric() || byte == b'_';
        if is_ident && !previous_is_ident && !byte.is_ascii_digit() {
            offsets.push(index as u32);
        }
        previous_is_ident = is_ident;
    }
    offsets
}

fn overload_and_enum_source() -> String {
    let mut source = String::new();
    for index in 0..150 {
        source.push_str(&format!("class Param{index} {{ tag: Int = 0; }}\n"));
        source.push_str(&format!(
            "function overloaded(value: Param{index}): Int {{ return {index} }}\n"
        ));
    }
    source.push_str("enum Many {\n");
    for index in 0..100 {
        let suffix = if index + 1 == 100 { "" } else { "," };
        source.push_str(&format!("  Variant{index}{suffix}\n"));
    }
    source.push_str("}\n");
    source.push_str("let picked = overloaded(Param149());\n");
    source.push_str("let variant = Many.Variant99;\n");
    source
}

#[test]
fn warm_analyze_file_uses_stdlib_cache() {
    let (hello_path, hello_text) = hello_source();
    let small_source = "let value: Int = 1;\nlet doubled = value + value;\n";

    // Dedicated targets keep each workload's first analysis genuinely cold
    // even when other tests in this binary run concurrently on the host target.
    let small_target = CompilationTarget {
        platform: PlatformTarget::Linux,
        architecture: ArchitectureTarget::X64,
        evaluation: EvaluationPhase::Runtime,
    };
    let cold_small_started = Instant::now();
    let cold_small =
        SemanticModel::analyze_file_with_target("/small.tsp", small_source, small_target);
    let cold_small_elapsed = cold_small_started.elapsed();
    assert!(cold_small.symbols().symbol_count() > 0);

    let mut warm_small = Duration::MAX;
    for _ in 0..5 {
        let started = Instant::now();
        let model =
            SemanticModel::analyze_file_with_target("/small.tsp", small_source, small_target);
        warm_small = warm_small.min(started.elapsed());
        assert!(model.symbols().symbol_count() > 0);
    }

    let hello_target = CompilationTarget {
        platform: PlatformTarget::Windows,
        architecture: ArchitectureTarget::ARM64,
        evaluation: EvaluationPhase::Runtime,
    };
    let cold_hello_started = Instant::now();
    let cold_hello =
        SemanticModel::analyze_file_with_target(&hello_path, &hello_text, hello_target);
    let cold_hello_elapsed = cold_hello_started.elapsed();
    // `hello.tsp` contains a user macro whose generated helper only exists
    // after macro expansion, so the raw semantic model may report that
    // missing helper; only timing matters here.
    assert!(cold_hello.symbols().symbol_count() > 0);

    let mut warm_hello = Duration::MAX;
    for _ in 0..3 {
        let started = Instant::now();
        let model = SemanticModel::analyze_file_with_target(&hello_path, &hello_text, hello_target);
        warm_hello = warm_hello.min(started.elapsed());
        assert!(model.symbols().symbol_count() > 0);
    }

    println!(
        "warm_analyze: cold small {cold_small_elapsed:?}, warm small {warm_small:?}, \
         cold hello {cold_hello_elapsed:?}, warm hello {warm_hello:?}"
    );
    assert!(
        warm_small * 5 < cold_small_elapsed * 4,
        "warm small analysis {warm_small:?} should be well below cold start \
         {cold_small_elapsed:?}"
    );
    assert!(
        warm_hello * 5 < cold_hello_elapsed * 4,
        "warm hello analysis {warm_hello:?} should beat cold start {cold_hello_elapsed:?}"
    );
    assert!(
        warm_hello < Duration::from_secs(5),
        "warm hello analysis took {warm_hello:?}, expected under 5s"
    );
}

#[test]
fn symbol_at_and_type_at_indexed_queries_are_fast() {
    let (hello_path, hello_text) = hello_source();
    let model = SemanticModel::analyze_file(&hello_path, &hello_text);
    assert!(model.symbols().symbol_count() > 0);

    let source = entry_source_id(&model);
    let offsets = identifier_offsets(&hello_text);
    assert!(!offsets.is_empty(), "hello.tsp should contain identifiers");

    let queries = 2_000usize;
    let mut symbol_hits = 0usize;
    let mut type_hits = 0usize;
    let started = Instant::now();
    for step in 0..queries {
        let offset = offsets[step % offsets.len()];
        if model.symbol_at(source, offset).is_some() {
            symbol_hits += 1;
        }
    }
    for step in 0..queries {
        let offset = offsets[step % offsets.len()];
        if model.type_at(source, offset).is_some() {
            type_hits += 1;
        }
    }
    let elapsed = started.elapsed();

    let total_queries = queries * 2;
    let average_micros = elapsed.as_secs_f64() * 1_000_000.0 / total_queries as f64;
    println!(
        "indexed_queries: {total_queries} queries in {elapsed:?} \
         ({average_micros:.2} us/query, symbol hits {symbol_hits}, type hits {type_hits})"
    );
    assert!(symbol_hits > 0, "expected some symbol_at queries to hit");
    assert!(type_hits > 0, "expected some type_at queries to hit");
    assert!(
        elapsed < Duration::from_secs(2),
        "{total_queries} indexed queries took {elapsed:?}, expected under 2s"
    );
}

#[test]
fn many_overloads_and_enum_variants_scale_cleanly() {
    let source = overload_and_enum_source();
    let started = Instant::now();
    let model = SemanticModel::analyze_file("/many.tsp", &source);
    let elapsed = started.elapsed();

    println!(
        "many_overloads: 150 overloads + 100 variants analyzed in {elapsed:?} \
         ({} symbols)",
        model.symbols().symbol_count()
    );
    assert!(
        !model.has_errors(),
        "generated overload/enum source should analyze cleanly: {:?}",
        model.diagnostics()
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "overload/enum analysis took {elapsed:?}, expected under 10s"
    );
}
