//! Contract coverage for `SourcePosition`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn byte_offsets_and_one_based_line_and_column() {
    for separator in ["\n", "\r", "\r\n", "\u{2028}", "\u{2029}"] {
        let source = format!("first{separator}é😀 node");
        let start = source.find("node").unwrap() as u32;
        let node = crate::bridged_node(AstNodeKind::Node, &source, start, start + 4);
        let position = crate::call_node(&node, "getSourcePosition", &[]).unwrap();
        assert_eq!(
            position.ast_node().unwrap().kind(),
            AstNodeKind::SourcePosition
        );
        for (method, expected) in [
            ("getStart", i64::from(start)),
            ("getEnd", i64::from(start + 4)),
            ("getLine", 2),
            ("getColumn", 4),
        ] {
            assert_eq!(
                crate::call_node(&position, method, &[]),
                Ok(RuntimeValue::Int(expected)),
                "{method} with line separator {separator:?}"
            );
        }
        assert_eq!(
            crate::call_node(&position, "clone", &[]),
            Err(AstError::undeclared("SourcePosition", "clone"))
        );
    }
}
