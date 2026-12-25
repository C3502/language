//! Performance regression tests for the TSP lexer and parser.
//!
//! Budgets are generous enough for unoptimized debug builds on slow CI
//! machines, but still catch accidental whole-corpus reparsing regressions
//! and quadratic parser blowups.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tsp_diagnostics::SourceId;
use tsp_syntax::{parse, parse_declaration};

fn stdlib_files() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../stdlib/std");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", dir.display()))
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension().and_then(|ext| ext.to_str()) == Some("tsp")).then_some(path)
        })
        .collect();
    files.sort();
    files
}

fn generated_source(lines: usize) -> String {
    let mut source = String::with_capacity(lines * 32);
    for index in 0..lines {
        source.push_str(&format!("let value{index}: Int = {index};\n"));
    }
    source
}

fn best_parse_time(source: &str, runs: usize) -> Duration {
    let mut best = Duration::MAX;
    for _ in 0..runs {
        let started = Instant::now();
        let result = parse(SourceId(0), source);
        let elapsed = started.elapsed();
        assert!(
            result.diagnostics.is_empty(),
            "benchmark source must parse cleanly: {:?}",
            result.diagnostics.iter().collect::<Vec<_>>()
        );
        best = best.min(elapsed);
    }
    best
}

#[test]
fn parse_all_stdlib_within_budget() {
    let files = stdlib_files();
    assert_eq!(files.len(), 10, "expected 10 stdlib declaration files");

    let started = Instant::now();
    let mut total_lines = 0usize;
    for path in &files {
        let text = fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        total_lines += text.lines().count();
        let result = parse_declaration(SourceId(0), &text);
        assert!(
            result.diagnostics.is_empty(),
            "{} must parse without diagnostics",
            path.display()
        );
    }
    let elapsed = started.elapsed();

    println!("parse_all_stdlib: {total_lines} lines in {elapsed:?}");
    assert!(
        total_lines >= 14_000,
        "expected at least 14,000 stdlib lines, got {total_lines}"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "parsing all stdlib took {elapsed:?}, expected under 10s"
    );
}

#[test]
fn parse_linear_scaling_no_quadratic_blowup() {
    let small = generated_source(200);
    let large = generated_source(1_000);

    // Warm up allocator and parser paths before taking measurements.
    let _ = best_parse_time(&small, 1);
    let small_time = best_parse_time(&small, 5);
    let large_time = best_parse_time(&large, 5);

    let ratio = large_time.as_secs_f64() / small_time.as_secs_f64().max(1e-9);
    println!(
        "parse_scaling: 200 lines {small_time:?}, 1000 lines {large_time:?}, ratio {ratio:.2}x"
    );
    assert!(
        large_time < Duration::from_secs(5),
        "parsing 1,000 lines took {large_time:?}, expected under 5s"
    );
    // Linear scaling predicts 5x and quadratic scaling predicts 25x. Allow a
    // generous 15x ceiling plus a small floor for timer noise on tiny inputs.
    let ceiling = small_time.mul_f64(15.0) + Duration::from_millis(2);
    assert!(
        large_time <= ceiling,
        "1000-line parse {large_time:?} exceeded linear ceiling {ceiling:?} \
         (200-line parse {small_time:?})"
    );
}
