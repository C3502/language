use crate::ast::*;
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
        Ok(node) if node_matches_category(&node, &category) => {
            let diagnostics = validate_parsed_node(&node, span);
            if diagnostics.is_empty() {
                Some(node)
            } else {
                for diagnostic in diagnostics {
                    report(diagnostic);
                }
                None
            }
        }
        Ok(_) | Err(AstParseFailure::Category) => {
            report(category_mismatch(span, &category.expected));
            None
        }
        Err(AstParseFailure::Syntax(diagnostics)) => {
            for mut diagnostic in diagnostics {
                diagnostic.span = span;
                report(diagnostic.with_code("ast-parse"));
            }
            None
        }
    }
}

fn validate_parsed_node(node: &MacroNode, span: Span) -> Vec<Diagnostic> {
    let mut diagnostics = match node {
        MacroNode::SourceFile(source_file) => crate::validation::validate(source_file),
        MacroNode::Statement(statement) => {
            crate::validation::validate_statement_fragment(statement)
        }
        MacroNode::Import(import) => {
            let statement = Statement {
                span: import.span,
                kind: StatementKind::Import((**import).clone()),
            };
            crate::validation::validate_statement_fragment(&statement)
        }
        MacroNode::Type(type_node) => {
            crate::validation::validate(&validation_type_source_file(type_node))
        }
        MacroNode::Expression(expression) => {
            crate::validation::validate_expression_fragment(expression)
        }
        MacroNode::Identifier(identifier) => {
            let expression = Expression {
                span: identifier.span,
                kind: ExpressionKind::Identifier(identifier.clone()),
            };
            crate::validation::validate_expression_fragment(&expression)
        }
        MacroNode::Pattern(pattern) => crate::validation::validate_pattern_fragment(pattern),
        MacroNode::Annotation(annotation) => {
            crate::validation::validate_annotation_fragment(annotation)
        }
        MacroNode::ClassMember(member) => {
            crate::validation::validate(&validation_class_member_source_file(member))
        }
        MacroNode::InterfaceMember(member) => {
            crate::validation::validate(&validation_interface_member_source_file(member))
        }
        MacroNode::Parameter(parameter) => {
            crate::validation::validate_parameter_fragment(parameter)
        }
    };
    for diagnostic in &mut diagnostics {
        diagnostic.span = span;
    }
    diagnostics
}

fn validation_type_source_file(type_node: &TypeNode) -> SourceFile {
    source_file_with_statements(Statement {
        span: type_node.span,
        kind: StatementKind::TypeAlias(TypeAliasDeclaration {
            span: type_node.span,
            annotations: Vec::new(),
            name: synthetic_identifier(type_node.span, "__parsed_type"),
            type_parameters: Vec::new(),
            return_type: None,
            body: TypeAliasBody::Alias(type_node.clone()),
        }),
    })
}

fn validation_class_member_source_file(member: &ClassMember) -> SourceFile {
    let span = member.span;
    source_file_with_statements(Statement {
        span,
        kind: StatementKind::Class(ClassDeclaration {
            span,
            annotations: Vec::new(),
            name: synthetic_identifier(span, "__parsed_member_class"),
            is_abstract: true,
            type_parameters: Vec::new(),
            extends: Some(ClassHeritage::Type(TypeNode {
                span,
                kind: TypeNodeKind::Named {
                    name: synthetic_identifier(span, "Object"),
                    arguments: Vec::new(),
                },
            })),
            implements: Vec::new(),
            members: vec![member.clone()],
        }),
    })
}

fn validation_interface_member_source_file(member: &InterfaceMember) -> SourceFile {
    let span = member.span;
    source_file_with_statements(Statement {
        span,
        kind: StatementKind::Interface(InterfaceDeclaration {
            span,
            annotations: Vec::new(),
            name: synthetic_identifier(span, "__parsed_member_interface"),
            type_parameters: Vec::new(),
            extends: Vec::new(),
            members: vec![member.clone()],
        }),
    })
}

fn source_file_with_statements(statement: Statement) -> SourceFile {
    SourceFile::new(
        statement.span,
        vec![statement],
        SourceFileKind::Source,
        Vec::new(),
    )
}

fn synthetic_identifier(span: Span, name: &str) -> Identifier {
    Identifier::new(span, name)
}

fn categorize(name: &str) -> Result<AstParseCategory, String> {
    let kind = if name == "SourceFile" {
        AstParseCategoryKind::SourceFile
    } else if matches!(
        name,
        "Node"
            | "TypeParameter"
            | "EnumMember"
            | "ImportSpecifier"
            | "ExportSpecifier"
            | "TypeMatchArm"
            | "MatchArm"
            | "CatchClause"
            | "TupleElement"
    ) {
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
    } else if is_statement_category(name) || name == "IterationStatement" {
        AstParseCategoryKind::Statement
    } else if is_expression_category(name) || name == "Interpolation" {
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
            let candidate = if category.expected == "Interpolation" {
                source
                    .strip_prefix('$')
                    .map(|rest| rest.strip_prefix("...").unwrap_or(rest))
                    .unwrap_or(source)
            } else {
                source
            };
            parse_expression_fragment(candidate)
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
            | "TypeReference"
            | "QualifiedName"
            | "UnionType"
            | "IntersectionType"
            | "ArrayType"
            | "TupleType"
            | "LiteralType"
            | "KeywordType"
            | "TypeQuery"
            | "IndexedAccessType"
            | "InferType"
            | "TypeMatch"
            | "ConditionalType"
            | "ParenthesizedType"
    )
}

fn is_class_member_category(name: &str) -> bool {
    matches!(
        name,
        "ClassMember"
            | "ClassFieldDeclaration"
            | "ClassMethodDeclaration"
            | "ClassGetterDeclaration"
            | "ClassSetterDeclaration"
            | "ClassConstructorDeclaration"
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
    )
}

fn is_literal_category(name: &str) -> bool {
    matches!(
        name,
        "Literal"
            | "IntLiteral"
            | "FloatLiteral"
            | "StringLiteral"
            | "BooleanLiteral"
            | "RegExpLiteral"
            | "NullLiteral"
            | "UndefinedLiteral"
    )
}

fn is_declaration_category(name: &str) -> bool {
    matches!(
        name,
        "Declaration"
            | "ImportDeclaration"
            | "ExportDeclaration"
            | "ExportDefaultDeclaration"
            | "FunctionDeclaration"
            | "ClassDeclaration"
            | "EnumDeclaration"
            | "InterfaceDeclaration"
            | "TypeDeclaration"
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
            | "VariableStatement"
            | "TypeStatement"
            | "BlockStatement"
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
            | "ExpressionStatement"
    )
}

fn is_expression_category(name: &str) -> bool {
    name == "Expression"
        || name.ends_with("Expression")
        || matches!(name, "ArrayLiteral" | "TemplateLiteral")
}

fn is_pattern_category(name: &str) -> bool {
    matches!(
        name,
        "Pattern"
            | "BindingPattern"
            | "IdentifierPattern"
            | "TypePattern"
            | "OrPattern"
            | "ArrayPattern"
            | "EnumPattern"
            | "WildcardPattern"
            | "LiteralPattern"
            | "FloatConstantPattern"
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
    fn every_catalogued_ast_type_is_a_parse_category() {
        for name in AST_NODE_TYPE_NAMES {
            assert!(
                categorize(name).is_ok(),
                "`{name}` is exported by std/ast but is not supported by parseAst"
            );
        }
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
            ("enum Parsed { Value = 0 }", "EnumDeclaration"),
            ("type Parsed = Number", "TypeStatement"),
            ("type Parsed { return Number }", "TypeDeclaration"),
            ("namespace Parsed {}", "NamespaceDeclaration"),
            (
                "annotation Parsed { constructor() {} }",
                "AnnotationDeclaration",
            ),
            (
                "macro Parsed(_target: ClassDeclaration): void {}",
                "MacroDeclaration",
            ),
            ("declare global {}", "DeclareGlobalDeclaration"),
            ("parsed(): void {}", "ClassMethodDeclaration"),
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
            ("value: Number", "Parameter", "Parameter"),
        ] {
            assert_kind(source, category, expected);
        }
    }

    #[test]
    fn maps_literal_categories_exactly() {
        for (source, category) in [
            ("42", "IntLiteral"),
            ("1.5", "FloatLiteral"),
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
                    "IntLiteral"
                } else {
                    category
                },
            );
        }
    }

    #[test]
    fn maps_type_categories() {
        for (source, category, expected) in [
            ("Namespace.Model", "TypeReference", "TypeReference"),
            ("Namespace.Model", "QualifiedName", "TypeReference"),
            ("Number | String", "UnionType", "UnionType"),
            ("A & B", "IntersectionType", "IntersectionType"),
            ("Number[]", "ArrayType", "ArrayType"),
            ("[Number, String]", "TupleType", "TupleType"),
            (r#""ok""#, "LiteralType", "LiteralType"),
            ("unknown", "KeywordType", "KeywordType"),
            ("typeof Namespace.Model", "TypeQuery", "TypeQuery"),
            ("T extends U ? X : Y", "ConditionalType", "ConditionalType"),
            ("Foo[Key]", "IndexedAccessType", "IndexedAccessType"),
            ("(Number)", "ParenthesizedType", "ParenthesizedType"),
        ] {
            assert_kind(source, category, expected);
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
            ("using value = resource", "VariableStatement"),
            ("type Parsed = Number", "TypeStatement"),
            ("type Parsed { return Number }", "TypeDeclaration"),
            ("{}", "BlockStatement"),
            ("value", "ExpressionStatement"),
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
            ("1 + 2", "BinaryExpression"),
            ("flag ? 1 : 2", "ConditionalExpression"),
            ("value = 1", "AssignmentExpression"),
            ("new Value()", "CallExpression"),
            ("await value", "AwaitExpression"),
            ("this", "ThisExpression"),
            ("import(\"module\")", "ImportExpression"),
            ("() => 1", "ArrowFunctionExpression"),
            ("function* () {}", "GeneratorFunctionExpression"),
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
    fn maps_pattern_categories_to_their_concrete_node_kind() {
        for (source, category) in [
            ("value", "BindingPattern"),
            ("value", "IdentifierPattern"),
            ("[value]", "ArrayPattern"),
            ("1", "LiteralPattern"),
            ("_", "WildcardPattern"),
            ("Infinity", "FloatConstantPattern"),
        ] {
            assert_kind(
                source,
                category,
                match category {
                    "BindingPattern" => "IdentifierPattern",
                    _ => category,
                },
            );
        }
    }

    #[test]
    fn rejects_semantically_invalid_nodes() {
        for (source, category, expected) in [
            (
                "enum Duplicate { Value = 0, Value }",
                "EnumDeclaration",
                "duplicate enum member `Value`",
            ),
            (
                "class Duplicate { value: Number; value: String }",
                "ClassDeclaration",
                "duplicate class member `value`",
            ),
            (
                "interface Duplicate { value: Number; value: String }",
                "InterfaceDeclaration",
                "duplicate interface member `value`",
            ),
        ] {
            let mut diagnostics = Vec::new();
            let node = parse_ast_node(source, category, Span::new(0, source.len()), |diagnostic| {
                diagnostics.push(diagnostic);
            });
            assert!(node.is_none(), "`{category}` must reject `{source}`");
            assert!(
                diagnostics.iter().any(|diagnostic| {
                    diagnostic.code.as_deref() == Some("duplicate-member")
                        && diagnostic.message.contains(expected)
                }),
                "expected validation diagnostic containing `{expected}`, got {diagnostics:?}"
            );
        }
    }

    #[test]
    fn validates_fragments_without_requiring_a_synthetic_outer_context() {
        for (source, category) in [
            ("abstract value: Number", "ClassFieldDeclaration"),
            ("override run(): void {}", "ClassMethodDeclaration"),
            ("yield value", "Statement"),
            ("yield value", "Expression"),
            ("yield* value", "Expression"),
            ("await value", "Expression"),
            ("this", "Expression"),
            ("super", "Expression"),
        ] {
            parse_ok(source, category);
        }
    }

    #[test]
    fn still_rejects_invalid_member_modifier_combinations() {
        let source = "static abstract value: Number";
        let mut diagnostics = Vec::new();
        let node = parse_ast_node(
            source,
            "ClassFieldDeclaration",
            Span::new(0, source.len()),
            |diagnostic| diagnostics.push(diagnostic),
        );
        assert!(node.is_none(), "static abstract members must be rejected");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("cannot be abstract")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn validates_pattern_bindings_and_reports_diagnostics_at_the_call_site() {
        let call_span = Span::new(40, 80);
        let mut diagnostics = Vec::new();
        let node = parse_ast_node("[value, value]", "Pattern", call_span, |diagnostic| {
            diagnostics.push(diagnostic)
        });
        assert!(node.is_none(), "repeated pattern bindings must be rejected");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("binding `value` is repeated")),
            "{diagnostics:?}"
        );
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.span == call_span),
            "fragment diagnostics must point at the parseAst call: {diagnostics:?}"
        );

        let mut syntax_diagnostics = Vec::new();
        let node = parse_ast_node(
            "class Broken {",
            "ClassDeclaration",
            call_span,
            |diagnostic| syntax_diagnostics.push(diagnostic),
        );
        assert!(node.is_none());
        assert!(
            syntax_diagnostics
                .iter()
                .all(|diagnostic| diagnostic.span == call_span),
            "syntax diagnostics must point at the parseAst call: {syntax_diagnostics:?}"
        );
    }

    #[test]
    fn maps_generic_categories_to_their_concrete_node_kind() {
        for (source, category, expected) in [
            ("42", "Node", "IntLiteral"),
            ("class Parsed {}", "SourceFile", "SourceFile"),
            ("class Parsed {}", "Declaration", "ClassDeclaration"),
            ("return value", "Statement", "ReturnStatement"),
            ("[]", "Expression", "ArrayLiteral"),
            ("Number[]", "TypeNode", "ArrayType"),
            ("42", "Literal", "IntLiteral"),
            ("value", "Identifier", "Identifier"),
            ("value", "Pattern", "IdentifierPattern"),
            ("@Route", "Annotation", "Annotation"),
            ("value: Number", "Parameter", "Parameter"),
            ("parsed(): void {}", "ClassMember", "ClassMethodDeclaration"),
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
            (r#""text""#, "IntLiteral"),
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
