use std::collections::HashSet;
use std::path::{Path, PathBuf};

use tsp::stdlib::module_exports;
use tsp::stdlib_sources::{source, sources, STDLIB_SOURCES};

const STDLIB_FILE_NAMES: &[&str] = &[
    "index.tsp",
    "collections.tsp",
    "async.tsp",
    "binary.tsp",
    "utils.tsp",
    "ast.tsp",
];

fn strip_comments(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_block_comment = false;
    let mut in_line_comment = false;
    let mut in_string = false;
    let mut escaped = false;

    while let Some(char) = chars.next() {
        if in_line_comment {
            if char == '\n' {
                in_line_comment = false;
                output.push(char);
            }
            continue;
        }
        if in_block_comment {
            if char == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block_comment = false;
            }
            continue;
        }
        if in_string {
            output.push(char);
            if escaped {
                escaped = false;
            } else if char == '\\' {
                escaped = true;
            } else if char == '"' {
                in_string = false;
            }
            continue;
        }
        match char {
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                in_line_comment = true;
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                in_block_comment = true;
            }
            '"' => {
                in_string = true;
                output.push(char);
            }
            _ => output.push(char),
        }
    }
    output
}

fn exported_names(text: &str) -> HashSet<&str> {
    let mut names = HashSet::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("export { ") {
            if let Some(name) = rest.strip_suffix(" }") {
                names.insert(name.trim());
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("export ") else {
            continue;
        };
        let name = rest
            .strip_prefix("declare ")
            .unwrap_or(rest)
            .trim_start_matches("type ")
            .trim_start_matches("interface ")
            .trim_start_matches("class ")
            .trim_start_matches("enum ")
            .trim_start_matches("annotation ")
            .trim_start_matches("macro ")
            .trim_start_matches("function ")
            .trim_start_matches("const ")
            .trim_start_matches("let ")
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .next()
            .unwrap_or_default();
        if !name.is_empty() {
            names.insert(name);
        }
    }
    names
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/tsp-core must live two levels below the repository root")
        .to_path_buf()
}

fn stdlib_file_name(specifier: &str) -> String {
    let stem = specifier
        .strip_prefix("std/")
        .unwrap_or_else(|| specifier.strip_prefix("std").unwrap_or(specifier));
    let stem = if stem.is_empty() { "index" } else { stem };
    format!("{stem}.tsp")
}

fn assert_no_implementations(specifier: &str, text: &str) {
    let code = strip_comments(text);
    for (line_number, line) in code.lines().enumerate() {
        let trimmed = line.trim();
        assert!(
            !trimmed.contains("return"),
            "{specifier}:{} must not contain `return` in a declaration-only source",
            line_number + 1
        );
        assert!(
            !trimmed.starts_with('{'),
            "{specifier}:{} must not contain a runtime body in a declaration-only source",
            line_number + 1
        );
    }

    let declarations = without_initializers(&code);
    for (line_number, line) in declarations.lines().enumerate() {
        let trimmed = line.trim();
        assert!(
            !trimmed.contains('='),
            "{specifier}:{} must not contain an initializer in a declaration-only source",
            line_number + 1
        );
    }

    for line in code.lines() {
        let trimmed = line.trim();
        if trimmed.contains("function ") {
            assert!(
                trimmed.starts_with("export declare function ")
                    || trimmed.starts_with("declare function ")
                    || trimmed.contains("): (")
                    || trimmed.contains("=> Awaitable<")
                    || trimmed.contains("onFulfilled?: (")
                    || trimmed.contains("onRejected?: (")
                    || trimmed.contains("onRejected: (")
                    || trimmed.contains("onFinally?: ("),
                "{specifier} must use `declare function` for functions: {trimmed}"
            );
        }
    }
}

fn without_initializers(code: &str) -> String {
    let stripped = strip_comments(code);
    let mut output = Vec::new();
    let mut in_enum_body = false;
    let mut enum_brace_depth = 0usize;
    let mut in_type_parameters = 0usize;

    for line in stripped.lines() {
        let trimmed = line.trim();
        let mut transformed = line.to_string();
        if !in_enum_body
            && (trimmed.starts_with("export enum ") || trimmed.starts_with("enum "))
            && trimmed.contains('{')
        {
            in_enum_body = true;
            enum_brace_depth = 1;
        }
        if in_enum_body {
            transformed = transformed.replace('=', "<initializer-equals>");
            enum_brace_depth = enum_brace_depth + transformed.matches('{').count()
                - transformed.matches('}').count();
            if enum_brace_depth == 0 {
                in_enum_body = false;
            }
        } else {
            let mut sanitized = String::with_capacity(transformed.len());
            for char in transformed.chars() {
                match char {
                    '<' if !trimmed.starts_with("export declare const ")
                        && !trimmed.starts_with("export declare let ") =>
                    {
                        in_type_parameters += 1;
                        sanitized.push(char);
                    }
                    '>' if in_type_parameters > 0 => {
                        in_type_parameters -= 1;
                        sanitized.push(char);
                    }
                    '=' if in_type_parameters > 0 => {}
                    '=' if !trimmed.starts_with("export declare ")
                        && !trimmed.starts_with("export type ") =>
                    {
                        sanitized.push_str("<initializer-equals>");
                    }
                    _ => sanitized.push(char),
                }
            }
            transformed = sanitized;
        }
        output.push(transformed);
    }
    output.join("\n")
}

#[test]
fn all_embedded_sources_are_non_empty() {
    assert_eq!(STDLIB_SOURCES.len(), 6);
    for (specifier, text) in sources() {
        assert!(!text.trim().is_empty(), "{specifier} must not be empty");
        assert!(tsp::parse_syntax(text).is_ok(), "{specifier} must parse");
    }
}

#[test]
fn sources_are_declaration_only() {
    for (specifier, text) in sources() {
        assert_no_implementations(specifier, text);
        let declarations = without_initializers(&strip_comments(text));
        for (line_number, line) in declarations.lines().enumerate() {
            let trimmed = line.trim();
            assert!(
                !trimmed.starts_with("export const ") && !trimmed.starts_with("export let "),
                "{specifier}:{} must use `declare` for constants",
                line_number + 1
            );
        }
    }
}

#[test]
fn npm_and_embedded_sources_are_byte_identical() {
    let root = repository_root();
    for (specifier, embedded) in sources() {
        let file_name = stdlib_file_name(specifier);
        let path = root.join("packages/stdlib/std").join(&file_name);
        let npm_source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        assert_eq!(
            npm_source, embedded,
            "{specifier} differs between embedded and npm sources"
        );
    }
    assert_eq!(STDLIB_FILE_NAMES.len(), 6);
}

#[test]
fn exported_names_match_frontend_stdlib_tables() {
    for (specifier, text) in sources() {
        let expected: HashSet<&str> = module_exports(specifier)
            .unwrap_or_else(|| panic!("missing stdlib table for {specifier}"))
            .iter()
            .map(|item| item.name)
            .collect();
        let actual = exported_names(text);
        assert_eq!(actual, expected, "export mismatch in {specifier}");
    }
}

#[test]
fn source_lookup_uses_reserved_specifiers() {
    for (specifier, text) in sources() {
        assert_eq!(source(specifier), Some(text));
    }
    assert_eq!(source("std/missing"), None);
}

#[test]
fn sources_express_confirmed_cross_module_and_protocol_contracts() {
    let index = source("std").expect("std source");
    assert!(index.contains("import type { Awaitable } from \"std/async\""));
    assert!(index.contains("import type { Iterable, Iterator } from \"std/collections\""));
    for name in ["Number", "Boolean"] {
        assert!(
            index.contains(&format!("export interface {name} {{")),
            "{name} must expose its conversion entry on the declaration"
        );
        assert!(
            index.contains(&format!("(value?: unknown): {name}")),
            "{name} must declare its conversion call signature"
        );
    }
    assert!(index.contains("interface StringMembers {"));
    assert!(index.contains("export interface String extends StringMembers {"));
    assert!(index.contains("(value?: unknown): String"));

    let collections = source("std/collections").expect("std/collections source");
    assert!(collections.contains(
        "import type { Disposable, Hashable, IndexReadable, IndexWritable, Optional } from \"std\""
    ));
    assert!(collections.contains("import type { Awaitable } from \"std/async\""));
    assert!(collections
        .contains("extends Iterator<T, R, Output>, Iterable<T, R, Output>, Disposable<void>"));
    assert!(collections.contains("export enum IteratorResult<T, R = void>"));

    let async_source = source("std/async").expect("std/async source");
    assert!(
        async_source.contains("import type { Disposable, Error, Optional, Union } from \"std\"")
    );
    assert!(async_source.contains("export enum Awaitable<T, E extends Error = never>"));
    assert!(
        async_source.contains("export declare class AbortController implements Disposable<void>")
    );
    assert!(async_source.contains("dispose(): void"));
}
