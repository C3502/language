//! Read the showcase as a strict AST workload without rewriting the checkout.

use std::path::PathBuf;

pub fn strict_hello() -> (PathBuf, String) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/fixtures/showcase.tsp")
        .canonicalize()
        .expect("canonical showcase.tsp");
    let text = std::fs::read_to_string(&path).expect("read showcase.tsp");
    let text = text
        .replace(
            "import { Node, useMacroContext } from \"std/ast\"",
            "import { FunctionDeclaration, Node, useMacroContext } from \"std/ast\"",
        )
        .replace(
            "definePlatformValue(fn: Node,",
            "definePlatformValue(fn: FunctionDeclaration,",
        )
        .replace(
            "${fn.name}Value",
            "${fn.getIdentifier()?.getName() ?? \"\"}Value",
        );
    (path, text)
}
