use super::StdExport;
use std::sync::OnceLock;

pub const AST_NODE_TYPE_NAMES: &[&str] = crate::ast::AST_NODE_TYPE_NAMES;

const AST_ABSTRACT_NODE_NAMES: &[&str] = &[
    "Node",
    "Statement",
    "Declaration",
    "IterationStatement",
    "ClassMember",
    "InterfaceMember",
    "Expression",
    "Literal",
    "TypeNode",
    "Pattern",
    "BindingPattern",
    "SourceFile",
];

const AST_AUXILIARY_EXPORTS: &[StdExport] = &[
    StdExport::type_only("SourcePosition"),
    StdExport::type_and_value("Diagnostic"),
    StdExport::type_and_value("DiagnosticSeverity"),
    StdExport::type_and_value("Type"),
    StdExport::type_only("TypeChecker"),
    StdExport::type_only("MacroContext"),
    StdExport::value("useMacroContext"),
    StdExport::type_and_value("AccessModifier"),
    StdExport::type_and_value("VariableKind"),
    StdExport::type_and_value("UnaryOperator"),
    StdExport::type_and_value("UpdateOperator"),
    StdExport::type_and_value("BinaryOperator"),
    StdExport::type_and_value("AssignmentOperator"),
    StdExport::type_and_value("KeywordTypeKind"),
    StdExport::type_and_value("FloatConstantKind"),
];

pub(crate) fn exports() -> &'static [StdExport] {
    static EXPORTS: OnceLock<Vec<StdExport>> = OnceLock::new();
    EXPORTS.get_or_init(|| {
        let mut exports =
            Vec::with_capacity(AST_NODE_TYPE_NAMES.len() + AST_AUXILIARY_EXPORTS.len());
        exports.extend(AST_NODE_TYPE_NAMES.iter().copied().map(|name| {
            if AST_ABSTRACT_NODE_NAMES.contains(&name) {
                StdExport::type_only(name)
            } else {
                StdExport::type_and_value(name)
            }
        }));
        exports.extend(
            crate::ast::AST_READONLY_NODE_TYPE_NAMES
                .iter()
                .copied()
                .map(StdExport::type_only),
        );
        exports.extend_from_slice(AST_AUXILIARY_EXPORTS);
        exports
    })
}
