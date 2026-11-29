use super::StdExport;
use std::sync::OnceLock;

pub const AST_NODE_TYPE_NAMES: &[&str] = crate::ast::AST_NODE_TYPE_NAMES;

const AST_AUXILIARY_EXPORTS: &[StdExport] = &[
    StdExport::type_only("Diagnostic"),
    StdExport::type_only("TypeChecker"),
    StdExport::type_only("MacroContext"),
    StdExport::value("createIdentifier"),
    StdExport::value("createAnnotation"),
    StdExport::value("createClassDeclaration"),
    StdExport::value("createInterfaceDeclaration"),
    StdExport::value("createEnumDeclaration"),
    StdExport::value("createTypeAliasDeclaration"),
    StdExport::value("createNamespaceDeclaration"),
    StdExport::value("createImportDeclaration"),
    StdExport::value("createExportDeclaration"),
    StdExport::value("createFunctionDeclaration"),
    StdExport::value("createTypeReference"),
    StdExport::value("createCallExpression"),
    StdExport::value("createArrowFunctionExpression"),
    StdExport::value("createReturnStatement"),
    StdExport::value("createBlockStatement"),
    StdExport::value("parseAst"),
    StdExport::value("useMacroContext"),
    StdExport::builtin_macro("Transparent", "std/ast:BuiltinMacro.Transparent"),
    StdExport::builtin_macro("Evaluation", "std/ast:BuiltinMacro.Evaluation"),
    StdExport::builtin_macro("Platform", "std/ast:BuiltinMacro.Platform"),
    StdExport::builtin_macro("Architecture", "std/ast:BuiltinMacro.Architecture"),
];

pub(crate) fn exports() -> &'static [StdExport] {
    static EXPORTS: OnceLock<Vec<StdExport>> = OnceLock::new();
    EXPORTS.get_or_init(|| {
        let mut exports =
            Vec::with_capacity(AST_NODE_TYPE_NAMES.len() + AST_AUXILIARY_EXPORTS.len());
        exports.extend(
            AST_NODE_TYPE_NAMES
                .iter()
                .copied()
                .map(StdExport::type_only),
        );
        exports.extend_from_slice(AST_AUXILIARY_EXPORTS);
        exports
    })
}
