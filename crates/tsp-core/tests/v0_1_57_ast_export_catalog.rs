use std::collections::HashSet;

use tsp::stdlib::{export, module_exports, StdExportKind};
use tsp::{check, CheckPhase};

const AST_NODE_TYPES: &[&str] = &[
    "Node",
    "Declaration",
    "Statement",
    "Expression",
    "TypeNode",
    "Identifier",
    "Literal",
    "Annotation",
    "Pattern",
    "BindingPattern",
    "SourceFile",
    "SourceFileNode",
    "ClassMember",
    "InterfaceMember",
    "Parameter",
    "TypeReference",
    "ArrayType",
    "TupleType",
    "LiteralType",
    "TypeQuery",
    "ConditionalType",
    "MappedType",
    "TemplateLiteralType",
    "FunctionType",
    "ObjectType",
    "IndexedAccessType",
    "TypeMatchExpression",
    "ImportDeclaration",
    "ExportDeclaration",
    "FunctionDeclaration",
    "ClassDeclaration",
    "EnumDeclaration",
    "InterfaceDeclaration",
    "TypeAliasDeclaration",
    "NamespaceDeclaration",
    "AnnotationDeclaration",
    "MacroDeclaration",
    "DeclareGlobalDeclaration",
    "VariableStatement",
    "ReturnStatement",
    "IfStatement",
    "WhileStatement",
    "DoWhileStatement",
    "ForStatement",
    "ForInStatement",
    "ForOfStatement",
    "BreakStatement",
    "ContinueStatement",
    "TryStatement",
    "UsingStatement",
    "BlockStatement",
    "ExpressionStatement",
    "EmptyStatement",
    "MethodDeclaration",
    "ClassFieldDeclaration",
    "ClassGetterDeclaration",
    "ClassSetterDeclaration",
    "ClassConstructorDeclaration",
    "IndexSignatureDeclaration",
    "StaticBlockDeclaration",
    "InterfaceFieldDeclaration",
    "InterfaceMethodDeclaration",
    "InterfaceGetterDeclaration",
    "InterfaceSetterDeclaration",
    "InterfaceCallSignature",
    "InterfaceConstructSignature",
    "TypePattern",
    "OrPattern",
    "ArrayPattern",
    "EnumPattern",
    "WildcardPattern",
    "HolePattern",
    "RestPattern",
    "LiteralPattern",
    "FloatConstantPattern",
    "IntLiteral",
    "StringLiteral",
    "BooleanLiteral",
    "FloatLiteral",
    "NullLiteral",
    "UndefinedLiteral",
    "ThisExpression",
    "SuperExpression",
    "UnaryExpression",
    "UpdateExpression",
    "BinaryExpression",
    "InstanceOfExpression",
    "ConditionalExpression",
    "AssignmentExpression",
    "NewExpression",
    "AwaitExpression",
    "YieldExpression",
    "ImportExpression",
    "AsExpression",
    "AnnotationExpression",
    "ArrayLiteral",
    "CallExpression",
    "MemberExpression",
    "IndexExpression",
    "ArrowFunctionExpression",
    "FunctionExpression",
    "ClassExpression",
    "QuoteExpression",
    "MatchExpression",
    "TemplateLiteral",
    "ParenthesizedExpression",
];

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn std_ast_exports_the_complete_node_category_catalog_once() {
    let exports = module_exports("std/ast").expect("std/ast module");
    let type_exports = exports
        .iter()
        .filter(|export| export.kind == StdExportKind::Type)
        .map(|export| export.name)
        .collect::<Vec<_>>();

    assert_eq!(
        &type_exports[..AST_NODE_TYPES.len()],
        AST_NODE_TYPES,
        "std/ast node categories must match the canonical catalog"
    );

    let unique = AST_NODE_TYPES.iter().copied().collect::<HashSet<_>>();
    assert_eq!(
        unique.len(),
        AST_NODE_TYPES.len(),
        "std/ast node categories must not contain duplicates"
    );

    for name in AST_NODE_TYPES {
        let found = export("std/ast", name)
            .unwrap_or_else(|| panic!("std/ast must export AST type `{name}`"));
        assert_eq!(found.kind, StdExportKind::Type, "std/ast.{name}");
    }
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn every_node_category_imports_without_unknown_export_diagnostics() {
    let source = format!(
        "import type {{ {} }} from \"std/ast\"\n",
        AST_NODE_TYPES.join(", ")
    );
    let result = check(&source);

    assert!(
        result.diagnostics.iter().all(|diagnostic| {
            diagnostic.phase != CheckPhase::Resolve
                || !matches!(
                    diagnostic.diagnostic.code.as_deref(),
                    Some("unknown-std-export" | "unknown-type")
                )
        }),
        "all AST categories must resolve, got {:?}",
        result.diagnostics
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn method_declaration_extends_the_class_member_category() {
    let source = tsp::stdlib_sources::source("std/ast").expect("std/ast source");
    assert!(source.contains("export interface MethodDeclaration extends ClassMember {"));
}
