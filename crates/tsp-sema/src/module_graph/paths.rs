use std::borrow::Cow;

use tsp_pkg::{
    canonicalize_path, directory_of, is_relative_specifier, module_file_candidates, normalize_path,
};

/// Returns the decoded text of a module specifier without changing its source span.
pub fn specifier_text(raw: &str) -> Cow<'_, str> {
    let inner = raw
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .or_else(|| {
            raw.strip_prefix('\'')
                .and_then(|text| text.strip_suffix('\''))
        });
    match inner {
        Some(text) if text.contains('\\') => Cow::Owned(tsp_syntax::decode_string_literal(raw)),
        Some(text) => Cow::Borrowed(text),
        None => Cow::Borrowed(raw),
    }
}

fn candidate_paths(base_dir: &str, specifier: &str) -> Vec<String> {
    module_file_candidates(&normalize_path(base_dir, specifier))
}

/// Returns every filesystem candidate that a relative import from `from_path`
/// may resolve to, including candidates that do not currently exist.
///
/// Language servers use this to remember missing dependencies so creating one
/// later invalidates analyses that previously reported it as unresolved.
pub fn relative_import_candidates(from_path: &str, raw_specifier: &str) -> Vec<String> {
    let specifier = specifier_text(raw_specifier);
    if !is_relative_specifier(&specifier) {
        return Vec::new();
    }
    candidate_paths(&directory_of(&canonicalize_path(from_path)), &specifier)
}
