use crate::ast::{ExpressionKind, Statement, StatementKind};
use crate::diagnostic::Diagnostic;
use crate::macros::{node_matches_type_name, MacroNode};
use crate::parser::{
    parse_annotation_fragment, parse_class_member_fragment, parse_expression_fragment,
    parse_interface_member_fragment, parse_parameter_fragment, parse_pattern_fragment,
    parse_syntax, parse_type_fragment,
};
use crate::span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AstParseCategoryKind {
    SourceFile,
    Statement,
    Declaration,
    Expression,
    Literal,
    TypeNode,
    Pattern,
    Identifier,
    Annotation,
    ClassMember,
    InterfaceMember,
    Parameter,
    Generic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AstParseCategory {
    kind: AstParseCategoryKind,
    expected: String,
}

enum AstParseFailure {
    Syntax(Vec<Diagnostic>),
    Category,
}

pub(crate) fn parse_ast_node(
    source: &str,
    category_name: &str,
    span: Span,
    mut report: impl FnMut(Diagnostic),
) -> Option<MacroNode> {
    let category = match categorize(category_name) {
        Ok(category) => category,
        Err(message) => {
            report(Diagnostic::error_with_code(
                span,
                "macro-argument-type",
                message,
            ));
            return None;
        }
    };

    match parse_category(source, &category) {
        Ok(node) if node_matches_category(&node, &category) => Some(node),
        Ok(_) | Err(AstParseFailure::Category) => {
            report(category_mismatch(span, &category.expected));
            None
        }
        Err(AstParseFailure::Syntax(diagnostics)) => {
            for diagnostic in diagnostics {
                report(diagnostic.with_code("ast-parse"));
            }
            None
        }
    }
}

fn categorize(name: &str) -> Result<AstParseCategory, String> {
    let kind = if matches!(name, "SourceFile" | "SourceFileNode") {
        AstParseCategoryKind::SourceFile
    } else if name == "Node" {
        AstParseCategoryKind::Generic
    } else if is_type_category(name) {
        AstParseCategoryKind::TypeNode
    } else if is_class_member_category(name) {
        AstParseCategoryKind::ClassMember
    } else if is_interface_member_category(name) {
        AstParseCategoryKind::InterfaceMember
    } else if name == "Parameter" {
        AstParseCategoryKind::Parameter
    } else if name == "Annotation" {
        AstParseCategoryKind::Annotation
    } else if name == "Identifier" {
        AstParseCategoryKind::Identifier
    } else if is_literal_category(name) {
        AstParseCategoryKind::Literal
    } else if is_declaration_category(name) {
        AstParseCategoryKind::Declaration
    } else if is_statement_category(name) {
        AstParseCategoryKind::Statement
    } else if is_expression_category(name) {
        AstParseCategoryKind::Expression
    } else if is_pattern_category(name) {
        AstParseCategoryKind::Pattern
    } else {
        return Err(format!("`{name}` is not a supported AST parse category"));
    };

    Ok(AstParseCategory {
        kind,
        expected: name.to_owned(),
    })
}

fn parse_category(source: &str, category: &AstParseCategory) -> Result<MacroNode, AstParseFailure> {
    match category.kind {
        AstParseCategoryKind::SourceFile => {
            let source_file = parse_syntax(source).map_err(AstParseFailure::Syntax)?;
            Ok(MacroNode::SourceFile(Box::new(source_file)))
        }
        AstParseCategoryKind::Statement | AstParseCategoryKind::Declaration => {
            parse_top_level_node(source)
        }
        AstParseCategoryKind::Expression | AstParseCategoryKind::Literal => {
            parse_expression_fragment(source)
                .map(|expression| MacroNode::Expression(Box::new(expression)))
                .map_err(AstParseFailure::Syntax)
        }
        AstParseCategoryKind::TypeNode => parse_type_fragment(source)
            .map(|type_node| MacroNode::Type(Box::new(type_node)))
            .map_err(AstParseFailure::Syntax),
        AstParseCategoryKind::Pattern => parse_pattern_fragment(source)
            .map(MacroNode::Pattern)
            .map_err(AstParseFailure::Syntax),
        AstParseCategoryKind::Identifier => {
            let expression = parse_expression_fragment(source).map_err(AstParseFailure::Syntax)?;
            match expression.kind {
                ExpressionKind::Identifier(identifier) => Ok(MacroNode::Identifier(identifier)),
                _ => Ok(MacroNode::Expression(Box::new(expression))),
            }
        }
        AstParseCategoryKind::Annotation => parse_annotation_fragment(source)
            .map(MacroNode::Annotation)
            .map_err(AstParseFailure::Syntax),
        AstParseCategoryKind::ClassMember => parse_class_member_fragment(source)
            .map(MacroNode::ClassMember)
            .map_err(AstParseFailure::Syntax),
        AstParseCategoryKind::InterfaceMember => parse_interface_member_fragment(source)
            .map(MacroNode::InterfaceMember)
            .map_err(AstParseFailure::Syntax),
        AstParseCategoryKind::Parameter => parse_parameter_fragment(source)
            .map(MacroNode::Parameter)
            .map_err(AstParseFailure::Syntax),
        AstParseCategoryKind::Generic => parse_generic_node(source),
    }
}

fn parse_top_level_node(source: &str) -> Result<MacroNode, AstParseFailure> {
    let source_file = parse_syntax(source).map_err(AstParseFailure::Syntax)?;
    if source_file.statements.len() != 1 {
        return Err(AstParseFailure::Category);
    }
    Ok(statement_to_node(
        source_file
            .statements
            .into_iter()
            .next()
            .ok_or(AstParseFailure::Category)?,
    ))
}

fn parse_generic_node(source: &str) -> Result<MacroNode, AstParseFailure> {
    let top_level_error = match parse_syntax(source) {
        Ok(mut source_file) => {
            if source_file.statements.len() == 1 {
                return Ok(generic_statement_to_node(source_file.statements.remove(0)));
            }
            source_file.span = Span::new(0, source.len());
            return Ok(MacroNode::SourceFile(Box::new(source_file)));
        }
        Err(diagnostics) => diagnostics,
    };

    if let Ok(expression) = parse_expression_fragment(source) {
        return Ok(MacroNode::Expression(Box::new(expression)));
    }
    if let Ok(type_node) = parse_type_fragment(source) {
        return Ok(MacroNode::Type(Box::new(type_node)));
    }
    if let Ok(member) = parse_class_member_fragment(source) {
        return Ok(MacroNode::ClassMember(member));
    }
    if let Ok(member) = parse_interface_member_fragment(source) {
        return Ok(MacroNode::InterfaceMember(member));
    }
    if let Ok(parameter) = parse_parameter_fragment(source) {
        return Ok(MacroNode::Parameter(parameter));
    }
    if let Ok(pattern) = parse_pattern_fragment(source) {
        return Ok(MacroNode::Pattern(pattern));
    }
    if let Ok(annotation) = parse_annotation_fragment(source) {
        return Ok(MacroNode::Annotation(annotation));
    }

    Err(AstParseFailure::Syntax(top_level_error))
}

fn generic_statement_to_node(statement: Statement) -> MacroNode {
    if let StatementKind::Expression(expression_statement) = statement.kind {
        MacroNode::Expression(Box::new(expression_statement.expression))
    } else {
        statement_to_node(statement)
    }
}

fn statement_to_node(statement: Statement) -> MacroNode {
    if let StatementKind::Import(import) = statement.kind {
        MacroNode::Import(Box::new(import))
    } else {
        MacroNode::Statement(Box::new(statement))
    }
}

fn node_matches_category(node: &MacroNode, category: &AstParseCategory) -> bool {
    node_matches_type_name(node, &category.expected)
}

fn category_mismatch(span: Span, expected: &str) -> Diagnostic {
    Diagnostic::error_with_code(
        span,
        "ast-parse-category",
        format!("parsed source does not contain the expected `{expected}` AST category"),
    )
}

fn is_type_category(name: &str) -> bool {
    matches!(
        name,
        "TypeNode"
            | "Type"
            | "TypeReference"
            | "NamedType"
            | "ArrayType"
            | "ArrayTypeNode"
            | "TupleType"
            | "TupleTypeNode"
            | "LiteralType"
            | "TypeQuery"
            | "TypeofType"
            | "ConditionalType"
            | "MappedType"
            | "TemplateLiteralType"
            | "FunctionType"
            | "ArrowFunctionType"
            | "ObjectType"
            | "IndexedAccessType"
            | "TypeMatchExpression"
    )
}

fn is_class_member_category(name: &str) -> bool {
    matches!(
        name,
        "ClassMember"
            | "MethodDeclaration"
            | "ClassFieldDeclaration"
            | "ClassGetterDeclaration"
            | "ClassSetterDeclaration"
            | "ClassConstructorDeclaration"
            | "IndexSignatureDeclaration"
            | "StaticBlockDeclaration"
    )
}

fn is_interface_member_category(name: &str) -> bool {
    matches!(
        name,
        "InterfaceMember"
            | "InterfaceFieldDeclaration"
            | "InterfaceMethodDeclaration"
            | "InterfaceGetterDeclaration"
            | "InterfaceSetterDeclaration"
            | "InterfaceCallSignature"
            | "InterfaceConstructSignature"
            | "InterfaceReturnDeclaration"
    )
}

fn is_literal_category(name: &str) -> bool {
    matches!(
        name,
        "Literal"
            | "NumberLiteral"
            | "NumericLiteral"
            | "BigIntLiteral"
            | "StringLiteral"
            | "BooleanLiteral"
            | "NullLiteral"
            | "UndefinedLiteral"
    )
}

fn is_declaration_category(name: &str) -> bool {
    matches!(
        name,
        "Declaration"
            | "DeclarationNode"
            | "ImportDeclaration"
            | "ExportDeclaration"
            | "FunctionDeclaration"
            | "ClassDeclaration"
            | "EnumDeclaration"
            | "InterfaceDeclaration"
            | "TypeAliasDeclaration"
            | "NamespaceDeclaration"
            | "AnnotationDeclaration"
            | "MacroDeclaration"
            | "DeclareGlobalDeclaration"
    )
}

fn is_statement_category(name: &str) -> bool {
    matches!(
        name,
        "Statement"
            | "StatementNode"
            | "VariableStatement"
            | "VariableDeclaration"
            | "ReturnStatement"
            | "IfStatement"
            | "WhileStatement"
            | "DoWhileStatement"
            | "ForStatement"
            | "ForInStatement"
            | "ForOfStatement"
            | "BreakStatement"
            | "ContinueStatement"
            | "TryStatement"
            | "UsingStatement"
            | "BlockStatement"
            | "ExpressionStatement"
            | "EmptyStatement"
    )
}

fn is_expression_category(name: &str) -> bool {
    name == "Expression"
        || name == "ExpressionNode"
        || name.ends_with("Expression")
        || matches!(
            name,
            "IdentifierExpression"
                | "ArrayLiteral"
                | "ArrayLiteralExpression"
                | "ArrayExpression"
                | "TemplateLiteral"
                | "TemplateExpression"
        )
}

fn is_pattern_category(name: &str) -> bool {
    matches!(
        name,
        "Pattern"
            | "PatternNode"
            | "BindingPattern"
            | "TypePattern"
            | "OrPattern"
            | "UnionPattern"
            | "ArrayPattern"
            | "EnumPattern"
            | "EnumMemberPattern"
            | "WildcardPattern"
            | "HolePattern"
            | "RestPattern"
            | "LiteralPattern"
            | "SpecialConstantPattern"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(source: &str, category: &str) -> MacroNode {
        let mut diagnostics = Vec::new();
        let node = parse_ast_node(source, category, Span::new(0, source.len()), |diagnostic| {
            diagnostics.push(diagnostic);
        });
        assert!(
            diagnostics.is_empty(),
            "unexpected diagnostics for `{category}`: {diagnostics:?}"
        );
        node.unwrap_or_else(|| panic!("expected `{category}` to parse `{source}`"))
    }

    fn assert_kind(source: &str, category: &str, expected: &str) {
        let node = parse_ok(source, category);
        assert_eq!(node.kind_name(), expected, "source: {source}");
    }

    #[test]
    fn import_and_export_keep_their_specific_node_kinds() {
        assert_kind(
            r#"import "./module""#,
            "ImportDeclaration",
            "ImportDeclaration",
        );
        assert_kind(
            r#"export class Exported {}"#,
            "ExportDeclaration",
            "ExportDeclaration",
        );
    }

    #[test]
    fn maps_every_declaration_category() {
        for (source, category) in [
            ("class Parsed {}", "ClassDeclaration"),
            ("function parsed(): void {}", "FunctionDeclaration"),
            ("interface Parsed {}", "InterfaceDeclaration"),
            ("enum Parsed { Value }", "EnumDeclaration"),
            ("type Parsed = Number", "TypeAliasDeclaration"),
            ("namespace Parsed {}", "NamespaceDeclaration"),
            (
                "annotation Parsed { constructor() {} }",
                "AnnotationDeclaration",
            ),
            ("macro Parsed(): void {}", "MacroDeclaration"),
            ("declare global {}", "DeclareGlobalDeclaration"),
            ("parsed(): void {}", "MethodDeclaration"),
            ("value: Number", "ClassFieldDeclaration"),
        ] {
            assert_kind(source, category, category);
        }
    }

    #[test]
    fn maps_class_and_interface_member_categories() {
        for (source, category, expected) in [
            (
                "get value(): Number { return 1 }",
                "ClassGetterDeclaration",
                "ClassGetterDeclaration",
            ),
            (
                "set value(next: Number) {}",
                "ClassSetterDeclaration",
                "ClassSetterDeclaration",
            ),
            (
                "constructor(value: Number) {}",
                "ClassConstructorDeclaration",
                "ClassConstructorDeclaration",
            ),
            (
                "[key: String]: Number",
                "IndexSignatureDeclaration",
                "IndexSignatureDeclaration",
            ),
            (
                "static {}",
                "StaticBlockDeclaration",
                "StaticBlockDeclaration",
            ),
            (
                "value: Number",
                "InterfaceFieldDeclaration",
                "InterfaceFieldDeclaration",
            ),
            (
                "value(): Number",
                "InterfaceMethodDeclaration",
                "InterfaceMethodDeclaration",
            ),
            (
                "get value(): Number",
                "InterfaceGetterDeclaration",
                "InterfaceGetterDeclaration",
            ),
            (
                "set value(next: Number)",
                "InterfaceSetterDeclaration",
                "InterfaceSetterDeclaration",
            ),
            (
                "(value: Number): String",
                "InterfaceCallSignature",
                "InterfaceCallSignature",
            ),
            (
                "new (value: Number): String",
                "InterfaceConstructSignature",
                "InterfaceConstructSignature",
            ),
            (
                "return Number",
                "InterfaceReturnDeclaration",
                "InterfaceReturnDeclaration",
            ),
            ("value: Number", "Parameter", "Parameter"),
        ] {
            assert_kind(source, category, expected);
        }
    }

    #[test]
    fn maps_literal_categories_exactly() {
        for (source, category) in [
            ("42", "NumberLiteral"),
            ("42", "NumericLiteral"),
            ("42n", "BigIntLiteral"),
            (r#""text""#, "StringLiteral"),
            ("true", "BooleanLiteral"),
            ("null", "NullLiteral"),
            ("undefined", "UndefinedLiteral"),
            ("42", "Literal"),
        ] {
            assert_kind(
                source,
                category,
                if category == "Literal" {
                    "NumberLiteral"
                } else if category == "NumericLiteral" {
                    "NumberLiteral"
                } else {
                    category
                },
            );
        }
    }

    #[test]
    fn maps_type_categories() {
        for (source, category) in [
            ("Namespace.Model", "TypeReference"),
            ("Number[]", "ArrayType"),
            ("[Number, String]", "TupleType"),
            (r#""ok""#, "LiteralType"),
            ("typeof Namespace.Model", "TypeQuery"),
            ("T extends U ? X : Y", "ConditionalType"),
            ("{ readonly [K in Key]?: Value }", "MappedType"),
            ("`get${K}`", "TemplateLiteralType"),
            ("(value: Number) => String", "FunctionType"),
            ("{ value: Number }", "ObjectType"),
            ("Foo[Key]", "IndexedAccessType"),
        ] {
            assert_kind(source, category, category);
        }
    }

    #[test]
    fn maps_statement_categories() {
        for (source, category) in [
            ("const value = 1", "VariableStatement"),
            ("return value", "ReturnStatement"),
            ("if (true) {}", "IfStatement"),
            ("while (true) {}", "WhileStatement"),
            ("do {} while (true)", "DoWhileStatement"),
            ("for (;;) {}", "ForStatement"),
            ("for (const value in values) {}", "ForInStatement"),
            ("for (const value of values) {}", "ForOfStatement"),
            ("break", "BreakStatement"),
            ("continue", "ContinueStatement"),
            ("try {} catch (error) {}", "TryStatement"),
            ("using value = resource", "UsingStatement"),
            ("{}", "BlockStatement"),
            ("value", "ExpressionStatement"),
            (";", "EmptyStatement"),
        ] {
            assert_kind(source, category, category);
        }
    }

    #[test]
    fn maps_expression_categories() {
        for (source, category) in [
            ("value", "Expression"),
            ("[]", "ArrayLiteral"),
            ("value()", "CallExpression"),
            ("value.name", "MemberExpression"),
            ("value[0]", "IndexExpression"),
            ("() => 1", "ArrowFunctionExpression"),
            ("function* () {}", "FunctionExpression"),
            ("class {}", "ClassExpression"),
            ("match (value) { 0 => 1 }", "MatchExpression"),
            ("quote { class Quoted {} }", "QuoteExpression"),
            ("`value: ${value}`", "TemplateLiteral"),
            ("(value)", "ParenthesizedExpression"),
        ] {
            assert_kind(
                source,
                category,
                if category == "Expression" {
                    "Identifier"
                } else {
                    category
                },
            );
        }
    }

    #[test]
    fn maps_generic_categories_to_their_concrete_node_kind() {
        for (source, category, expected) in [
            ("42", "Node", "NumberLiteral"),
            ("class Parsed {}", "SourceFileNode", "SourceFile"),
            ("class Parsed {}", "Declaration", "ClassDeclaration"),
            ("return value", "Statement", "ReturnStatement"),
            ("[]", "Expression", "ArrayLiteral"),
            ("Number[]", "TypeNode", "ArrayType"),
            ("42", "Literal", "NumberLiteral"),
            ("value", "Identifier", "Identifier"),
            ("value", "Pattern", "Pattern"),
            ("@Route", "Annotation", "Annotation"),
            ("value: Number", "Parameter", "Parameter"),
            ("parsed(): void {}", "ClassMember", "MethodDeclaration"),
            (
                "value: Number",
                "InterfaceMember",
                "InterfaceFieldDeclaration",
            ),
        ] {
            assert_kind(source, category, expected);
        }
    }

    #[test]
    fn rejects_concrete_category_mismatches() {
        for (source, category) in [
            ("42", "CallExpression"),
            (r#""text""#, "NumberLiteral"),
            ("1 + 2", "Literal"),
            ("42", "Declaration"),
            (r#"import "./module""#, "ExportDeclaration"),
            (r#"export class Exported {}"#, "ImportDeclaration"),
        ] {
            let mut diagnostics = Vec::new();
            let node = parse_ast_node(source, category, Span::new(0, source.len()), |diagnostic| {
                diagnostics.push(diagnostic);
            });
            assert!(node.is_none(), "`{category}` must reject `{source}`");
            assert!(diagnostics.iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some("ast-parse-category")
                    && diagnostic
                        .message
                        .contains(&format!("expected `{category}` AST category"))
            }));
        }
    }
}
