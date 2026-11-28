use crate::annotations::AnnotationValidation;
use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::resolve::type_key;
use crate::span::Span;
use std::collections::{HashMap, HashSet};

pub(crate) fn validate(source_file: &SourceFile) -> Vec<Diagnostic> {
    let AnnotationValidation {
        diagnostics: annotation_diagnostics,
        shadowed_builtins,
    } = crate::annotations::validate(source_file);
    let mut validator = Validator {
        shadowed_builtins,
        ..Validator::default()
    };
    validator.statements(&source_file.statements, YieldContext::default(), false);
    validator.default_export_limit(&source_file.statements);
    let mut declare_global_diagnostics = Vec::new();
    validate_statement_placement(
        &source_file.statements,
        StatementScope::Module,
        &mut declare_global_diagnostics,
    );
    validate_heritage_declarations(&source_file.statements, &mut declare_global_diagnostics);
    validate_member_conflicts(&source_file.statements, &mut declare_global_diagnostics);
    let mut diagnostics = validator.diagnostics;
    diagnostics.extend(annotation_diagnostics);
    diagnostics.extend(declare_global_diagnostics);
    diagnostics
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClassMemberShape {
    Field,
    Method,
    Getter,
    Setter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParameterShape {
    optional: bool,
    is_rest: bool,
    type_key: Option<String>,
}

fn access_key(access: Option<AccessModifier>) -> u8 {
    match access {
        Some(AccessModifier::Private) => 2,
        Some(AccessModifier::Protected) => 1,
        Some(AccessModifier::Public) | None => 0,
    }
}

fn validate_member_conflicts(statements: &[Statement], diagnostics: &mut Vec<Diagnostic>) {
    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => declaration.as_ref(),
                _ => statement,
            },
            _ => statement,
        };

        match &statement.kind {
            StatementKind::Class(class) => {
                let mut members: HashMap<(bool, String), ClassMemberShape> = HashMap::new();
                let mut constructor_access: Option<u8> = None;
                for member in &class.members {
                    let (shape, name) = match &member.kind {
                        ClassMemberKind::Field(field) => {
                            (ClassMemberShape::Field, member_name_key(&field.name))
                        }
                        ClassMemberKind::Method(method) => {
                            (ClassMemberShape::Method, member_name_key(&method.name))
                        }
                        ClassMemberKind::Getter(accessor) => {
                            (ClassMemberShape::Getter, member_name_key(&accessor.name))
                        }
                        ClassMemberKind::Setter(accessor) => {
                            (ClassMemberShape::Setter, member_name_key(&accessor.name))
                        }
                        ClassMemberKind::Constructor(constructor) => {
                            let access = access_key(constructor.modifiers.access);
                            if let Some(previous) = constructor_access {
                                if previous != access {
                                    diagnostics.push(Diagnostic::error_with_code(
                                        member.span,
                                        "constructor-access-mismatch",
                                        "constructor overloads must use the same access modifier",
                                    ));
                                }
                            } else {
                                constructor_access = Some(access);
                            }
                            continue;
                        }
                        ClassMemberKind::IndexSignature(_) | ClassMemberKind::StaticBlock(_) => {
                            continue;
                        }
                    };
                    let Some(name) = name else {
                        continue;
                    };
                    let modifiers = match &member.kind {
                        ClassMemberKind::Field(field) => Some(&field.modifiers),
                        ClassMemberKind::Method(method) => Some(&method.modifiers),
                        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                            Some(&accessor.modifiers)
                        }
                        _ => None,
                    };
                    let key = (
                        modifiers.is_some_and(|modifiers| modifiers.is_static),
                        name.clone(),
                    );
                    if let Some(existing) = members.get(&key).copied() {
                        let compatible = matches!(
                            (existing, shape),
                            (ClassMemberShape::Method, ClassMemberShape::Method)
                                | (ClassMemberShape::Getter, ClassMemberShape::Setter)
                                | (ClassMemberShape::Setter, ClassMemberShape::Getter)
                        );
                        if !compatible {
                            let message = if existing == shape
                                && matches!(
                                    shape,
                                    ClassMemberShape::Getter | ClassMemberShape::Setter
                                ) {
                                format!("duplicate class accessor `{name}`")
                            } else {
                                format!("duplicate class member `{name}`")
                            };
                            diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "duplicate-member",
                                message,
                            ));
                        }
                    } else {
                        members.insert(key, shape);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                let mut members: HashMap<String, ClassMemberShape> = HashMap::new();
                let mut method_signatures: HashMap<String, Vec<Vec<ParameterShape>>> =
                    HashMap::new();
                for member in &interface.members {
                    let (shape, name) = match &member.kind {
                        InterfaceMemberKind::Field(field) => {
                            (ClassMemberShape::Field, member_name_key(&field.name))
                        }
                        InterfaceMemberKind::Method(method) => {
                            (ClassMemberShape::Method, member_name_key(&method.name))
                        }
                        InterfaceMemberKind::Getter(method) => {
                            (ClassMemberShape::Getter, member_name_key(&method.name))
                        }
                        InterfaceMemberKind::Setter(method) => {
                            (ClassMemberShape::Setter, member_name_key(&method.name))
                        }
                        InterfaceMemberKind::IndexSignature(_)
                        | InterfaceMemberKind::CallSignature(_)
                        | InterfaceMemberKind::ConstructSignature(_)
                        | InterfaceMemberKind::Return(_)
                        | InterfaceMemberKind::TypeAlias(_) => continue,
                    };
                    let Some(name) = name else {
                        continue;
                    };
                    if let InterfaceMemberKind::Method(method) = &member.kind {
                        let signature = method
                            .parameters
                            .iter()
                            .map(|parameter| ParameterShape {
                                optional: parameter.optional,
                                is_rest: parameter.is_rest,
                                type_key: parameter
                                    .type_node
                                    .as_ref()
                                    .map(crate::resolve::type_key),
                            })
                            .collect::<Vec<_>>();
                        let signatures = method_signatures.entry(name.clone()).or_default();
                        if signatures.contains(&signature) {
                            diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "duplicate-overload",
                                format!(
                                    "duplicate interface overload `{name}` with the same parameter signature"
                                ),
                            ));
                        } else {
                            signatures.push(signature);
                        }
                    }
                    if let Some(existing) = members.get(&name).copied() {
                        let compatible = matches!(
                            (existing, shape),
                            (ClassMemberShape::Method, ClassMemberShape::Method)
                                | (ClassMemberShape::Getter, ClassMemberShape::Setter)
                                | (ClassMemberShape::Setter, ClassMemberShape::Getter)
                        );
                        if !compatible {
                            diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "duplicate-member",
                                format!("duplicate interface member `{name}`"),
                            ));
                        }
                    } else {
                        members.insert(name, shape);
                    }
                }
            }
            _ => {}
        }

        for child in validation_child_statements(statement) {
            validate_member_conflicts(std::slice::from_ref(child), diagnostics);
        }
    }
}

fn member_name_key(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

fn collect_pattern_coverage(
    pattern: &Pattern,
    keys: &mut Vec<(String, Span)>,
    catch_all: &mut bool,
) {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => *catch_all = true,
        PatternKind::Literal(literal) => {
            keys.push((pattern_literal_key(literal), pattern.span));
        }
        PatternKind::SpecialConstant(identifier) => {
            keys.push((format!("special:{}", identifier.name), pattern.span));
        }
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let prefix = format!("enum:{}.{}", entity_name_key(name), member.name);
            if let Some(payload) = payload.as_ref().filter(|payload| !payload.is_empty()) {
                for signature in pattern_payload_signatures(payload) {
                    keys.push((format!("{prefix}({signature})"), pattern.span));
                }
            } else {
                keys.push((prefix, pattern.span));
            }
        }
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                collect_pattern_coverage(alternative, keys, catch_all);
            }
        }
        PatternKind::Rest(inner) => collect_pattern_coverage(inner, keys, catch_all),
        PatternKind::Hole | PatternKind::Type { .. } | PatternKind::Array(_) => {}
    }
}

fn pattern_payload_signatures(patterns: &[Pattern]) -> Vec<String> {
    let mut signatures = vec![Vec::new()];
    for pattern in patterns {
        let options = pattern_payload_keys(pattern);
        let mut next = Vec::new();
        for signature in &signatures {
            for option in &options {
                let mut signature = signature.clone();
                signature.push(option.clone());
                next.push(signature);
            }
        }
        signatures = next;
    }
    signatures
        .into_iter()
        .map(|signature| signature.join(","))
        .collect()
}

fn pattern_payload_keys(pattern: &Pattern) -> Vec<String> {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole | PatternKind::Binding(_) => {
            vec!["*".to_owned()]
        }
        PatternKind::Literal(literal) => vec![pattern_literal_key(literal)],
        PatternKind::SpecialConstant(identifier) => {
            vec![format!("special:{}", identifier.name)]
        }
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let prefix = format!("enum:{}.{}", entity_name_key(name), member.name);
            if let Some(payload) = payload.as_ref().filter(|payload| !payload.is_empty()) {
                pattern_payload_signatures(payload)
                    .into_iter()
                    .map(|signature| format!("{prefix}({signature})"))
                    .collect()
            } else {
                vec![prefix]
            }
        }
        PatternKind::Or(alternatives) => {
            alternatives.iter().flat_map(pattern_payload_keys).collect()
        }
        PatternKind::Rest(inner) => pattern_payload_keys(inner),
        PatternKind::Type { type_node, .. } => match &type_node.kind {
            TypeNodeKind::Wildcard => vec!["*".to_owned()],
            _ => vec![format!("type:{}", type_key(type_node))],
        },
        PatternKind::Array(_) => vec![format!("array:{}", pattern.span.start)],
    }
}

fn pattern_literal_key(literal: &PatternLiteral) -> String {
    match literal {
        PatternLiteral::Number(text) => format!("number:{}", canonical_number(text)),
        PatternLiteral::BigInt(text) => {
            format!("bigint:{}", text.replace('_', "").trim_end_matches('n'))
        }
        PatternLiteral::String(string) => format!("string:{}", string.value),
        PatternLiteral::Boolean(value) => format!("boolean:{value}"),
        PatternLiteral::Null => "null".to_owned(),
        PatternLiteral::Undefined => "undefined".to_owned(),
    }
}

fn collect_type_pattern_coverage(
    type_node: &TypeNode,
    keys: &mut Vec<(String, Span)>,
    catch_all: &mut bool,
) {
    match &type_node.kind {
        TypeNodeKind::Wildcard | TypeNodeKind::Infer { .. } => *catch_all = true,
        TypeNodeKind::Literal(literal) => {
            keys.push((type_literal_key(literal), type_node.span));
        }
        TypeNodeKind::Named { name, arguments } if arguments.is_empty() => {
            keys.push((format!("type:{}", name.name), type_node.span));
        }
        TypeNodeKind::Qualified { name, arguments } if arguments.is_empty() => {
            keys.push((format!("type:{}", entity_name_key(name)), type_node.span));
        }
        TypeNodeKind::Parenthesized(inner) => {
            collect_type_pattern_coverage(inner, keys, catch_all);
        }
        _ => {}
    }
}

fn type_literal_key(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(string) => format!("type:string:{}", string.value),
        TypeLiteral::Number(text) => format!("type:number:{}", canonical_number(text)),
        TypeLiteral::BigInt(text) => format!(
            "type:bigint:{}",
            text.replace('_', "").trim_end_matches('n')
        ),
        TypeLiteral::Boolean(value) => format!("type:boolean:{value}"),
        TypeLiteral::Null => "type:null".to_owned(),
        TypeLiteral::Undefined => "type:undefined".to_owned(),
    }
}

fn canonical_number(text: &str) -> String {
    let normalized = text.replace('_', "");
    match normalized.parse::<f64>() {
        Ok(0.0) => 0f64.to_bits().to_string(),
        Ok(value) if value.is_finite() => value.to_bits().to_string(),
        _ => normalized,
    }
}

fn entity_name_key(name: &EntityName) -> String {
    name.segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

#[derive(Debug)]
struct HeritageDeclaration {
    name: String,
    kind: HeritageDeclarationKind,
    extends: Vec<(String, Span)>,
    parents: Vec<(String, Span)>,
    type_parameters: HashSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeritageDeclarationKind {
    Class,
    Interface,
}

fn validate_heritage_declarations(statements: &[Statement], diagnostics: &mut Vec<Diagnostic>) {
    let mut declarations = Vec::new();
    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration) => declaration.as_ref(),
                _ => statement,
            },
            _ => statement,
        };
        match &statement.kind {
            StatementKind::Class(class) => {
                let mut extends = Vec::new();
                let mut parents = Vec::new();
                if let Some(heritage) = &class.extends {
                    if let Some((name, span)) = class_heritage_name(heritage) {
                        extends.push((name.clone(), span));
                        parents.push((name, span));
                    }
                }
                parents.extend(class.implements.iter().filter_map(type_heritage_name));
                declarations.push(HeritageDeclaration {
                    name: class.name.name.clone(),
                    kind: HeritageDeclarationKind::Class,
                    extends,
                    parents,
                    type_parameters: class
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.name.clone())
                        .collect(),
                });
            }
            StatementKind::Interface(interface) => {
                let extends = interface
                    .extends
                    .iter()
                    .filter_map(type_heritage_name)
                    .collect::<Vec<_>>();
                declarations.push(HeritageDeclaration {
                    name: interface.name.name.clone(),
                    kind: HeritageDeclarationKind::Interface,
                    extends: extends.clone(),
                    parents: extends,
                    type_parameters: interface
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.name.clone())
                        .collect(),
                });
            }
            StatementKind::Namespace(namespace) => {
                validate_heritage_declarations(&namespace.body, diagnostics);
            }
            StatementKind::DeclareGlobal(declare_global) => {
                validate_heritage_declarations(&declare_global.body, diagnostics);
            }
            _ => {}
        }
    }

    for declaration in &declarations {
        let mut seen = HashSet::new();
        for (parent, span) in &declaration.parents {
            if !seen.insert(parent.as_str()) {
                diagnostics.push(Diagnostic::error(
                    *span,
                    format!(
                        "duplicate inherited type `{parent}` in `{}`",
                        declaration.name
                    ),
                ));
            }
        }
    }

    let declaration_indices = declarations
        .iter()
        .enumerate()
        .map(|(index, declaration)| (declaration.name.as_str(), index))
        .collect::<HashMap<_, _>>();
    for declaration in &declarations {
        let mut seen = HashSet::new();
        for (parent, span) in &declaration.extends {
            if declaration.type_parameters.contains(parent) || !seen.insert(parent.as_str()) {
                continue;
            }
            let Some(parent_index) = declaration_indices.get(parent.as_str()).copied() else {
                continue;
            };
            let parent_kind = declarations[parent_index].kind;
            match (declaration.kind, parent_kind) {
                (HeritageDeclarationKind::Interface, HeritageDeclarationKind::Class) => {
                    diagnostics.push(Diagnostic::error_with_code(
                        *span,
                        "interface-extends-class",
                        format!(
                            "interface `{}` cannot extend class `{parent}`",
                            declaration.name
                        ),
                    ));
                }
                (HeritageDeclarationKind::Class, HeritageDeclarationKind::Interface) => {
                    diagnostics.push(Diagnostic::error_with_code(
                        *span,
                        "class-extends-interface",
                        format!(
                            "class `{}` cannot extend interface `{parent}`",
                            declaration.name
                        ),
                    ));
                }
                _ => {}
            }
        }
    }
    let mut states = vec![0_u8; declarations.len()];
    for index in 0..declarations.len() {
        if states[index] == 0 {
            visit_heritage(
                index,
                &declarations,
                &declaration_indices,
                &mut states,
                diagnostics,
            );
        }
    }
}

fn visit_heritage(
    index: usize,
    declarations: &[HeritageDeclaration],
    declaration_indices: &HashMap<&str, usize>,
    states: &mut [u8],
    diagnostics: &mut Vec<Diagnostic>,
) {
    states[index] = 1;
    for (parent, span) in &declarations[index].parents {
        if declarations[index].type_parameters.contains(parent) {
            continue;
        }
        let Some(parent_index) = declaration_indices.get(parent.as_str()).copied() else {
            continue;
        };
        if states[parent_index] == 1 {
            diagnostics.push(Diagnostic::error(
                *span,
                format!("circular inheritance involving `{parent}`"),
            ));
        } else if states[parent_index] == 0 {
            visit_heritage(
                parent_index,
                declarations,
                declaration_indices,
                states,
                diagnostics,
            );
        }
    }
    states[index] = 2;
}

fn class_heritage_name(heritage: &ClassHeritage) -> Option<(String, Span)> {
    match heritage {
        ClassHeritage::Type(type_node) => type_heritage_name(type_node),
        ClassHeritage::Expression(expression) => {
            let ExpressionKind::Identifier(identifier) = &expression.kind else {
                return None;
            };
            Some((identifier.name.clone(), identifier.span))
        }
    }
}

fn type_heritage_name(type_node: &TypeNode) -> Option<(String, Span)> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some((name.name.clone(), name.span)),
        TypeNodeKind::Qualified { name, .. } => Some((
            name.segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
            type_node.span,
        )),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct YieldContext {
    generator: bool,
    match_target: bool,
    generator_finally: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeComputationFlow {
    Returns,
    FallsThrough,
}

#[derive(Default)]
struct Validator {
    diagnostics: Vec<Diagnostic>,
    interface_depth: usize,
    infer_allowed: usize,
    wildcard_allowed: usize,
    annotation_value_depth: usize,
    shadowed_builtins: HashSet<String>,
}

impl Validator {
    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    fn error_with_code(&mut self, span: Span, code: impl Into<String>, message: impl Into<String>) {
        self.diagnostics
            .push(Diagnostic::error_with_code(span, code, message));
    }

    fn check_match_reachability(&mut self, match_expression: &MatchExpression) {
        let mut covered = HashSet::new();
        let mut covered_all = false;
        for arm in &match_expression.arms {
            if covered_all {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arm.pattern.span,
                    "unreachable-match-arm",
                    "unreachable match arm after an unguarded catch-all pattern",
                ));
                continue;
            }

            let mut keys = Vec::new();
            let mut catch_all = false;
            collect_pattern_coverage(&arm.pattern, &mut keys, &mut catch_all);
            let mut seen_in_arm = HashSet::new();
            for (key, span) in keys {
                if !seen_in_arm.insert(key.clone()) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "duplicate match pattern in the same arm",
                    ));
                } else if arm.guard.is_none() && !covered.insert(key) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "match pattern is already covered by an earlier arm",
                    ));
                }
            }
            if arm.guard.is_none() && catch_all {
                covered_all = true;
            }
        }
    }

    fn check_type_match_reachability(&mut self, match_expression: &TypeMatchExpression) {
        let mut covered = HashSet::new();
        let mut covered_all = false;
        for arm in &match_expression.arms {
            if covered_all {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arm.pattern.span,
                    "unreachable-match-arm",
                    "unreachable type match arm after an unguarded wildcard pattern",
                ));
                continue;
            }

            let mut keys = Vec::new();
            let mut catch_all = false;
            collect_type_pattern_coverage(&arm.pattern, &mut keys, &mut catch_all);
            let mut seen_in_arm = HashSet::new();
            for (key, span) in keys {
                if !seen_in_arm.insert(key.clone()) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "duplicate type match pattern in the same arm",
                    ));
                } else if arm.guard.is_none() && !covered.insert(key) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "type match pattern is already covered by an earlier arm",
                    ));
                }
            }
            if arm.guard.is_none() && catch_all {
                covered_all = true;
            }
        }
    }

    fn default_export_limit(&mut self, statements: &[Statement]) {
        let mut seen_default_export = false;
        let mut exported_names = HashSet::new();

        for statement in statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };

            match &export.kind {
                ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => {
                    if seen_default_export {
                        self.error(
                            statement.span,
                            "a module may contain at most one `export default`",
                        );
                    } else {
                        seen_default_export = true;
                    }
                    exported_names.insert("default".to_owned());
                }
                ExportKind::Declaration(declaration) => {
                    for name in declaration_export_names(declaration) {
                        if !exported_names.insert(name.clone()) {
                            self.error(statement.span, format!("duplicate export name `{name}`"));
                        }
                    }
                }
                ExportKind::Named { specifiers, .. } => {
                    for specifier in specifiers {
                        let name = specifier.exported.as_ref().unwrap_or(&specifier.local);
                        let name = module_export_name_value(name);
                        if name == "default" {
                            if seen_default_export {
                                self.error(
                                    specifier.span,
                                    "a module may contain at most one `export default`",
                                );
                            } else {
                                seen_default_export = true;
                            }
                        }
                        if !exported_names.insert(name.clone()) {
                            self.error(specifier.span, format!("duplicate export name `{name}`"));
                        }
                    }
                }
                ExportKind::All {
                    namespace: Some(namespace),
                    ..
                } => {
                    let name = module_export_name_value(namespace);
                    if name == "default" {
                        if seen_default_export {
                            self.error(
                                statement.span,
                                "a module may contain at most one `export default`",
                            );
                        } else {
                            seen_default_export = true;
                        }
                    }
                    if !exported_names.insert(name.clone()) {
                        self.error(statement.span, format!("duplicate export name `{name}`"));
                    }
                }
                ExportKind::All {
                    namespace: None, ..
                } => {}
            }
        }
    }

    fn statements(
        &mut self,
        statements: &[Statement],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for statement in statements {
            self.statement(statement, context, in_trailing_closure);
        }
    }

    fn statement(
        &mut self,
        statement: &Statement,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        if !matches!(&statement.kind, StatementKind::Interface(_)) {
            if let Some(span) = self.transparent_annotation_span(statement) {
                self.error(
                    span,
                    "`@Transparent` is only allowed on interface declarations",
                );
            }
        }

        match &statement.kind {
            StatementKind::Import(_) | StatementKind::Empty => {}
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.statement(inner, context, in_trailing_closure);
                }
                ExportKind::DefaultExpression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Function(function) => {
                self.function_declaration(function, context, in_trailing_closure);
            }
            StatementKind::Class(class) => {
                self.class(class, context, in_trailing_closure);
            }
            StatementKind::Enum(enum_declaration) => {
                self.type_parameters(&enum_declaration.type_parameters);
                for member in &enum_declaration.members {
                    for argument in &member.type_arguments {
                        self.type_node(argument);
                    }
                    if let Some(fields) = &member.fields {
                        for field in fields {
                            self.type_node(&field.type_node);
                        }
                    }
                    if let Some(initializer) = &member.initializer {
                        self.expression(initializer, context, in_trailing_closure);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.interface(interface, context, in_trailing_closure);
            }
            StatementKind::TypeAlias(type_alias) => {
                self.type_parameters(&type_alias.type_parameters);
                self.type_node(&type_alias.type_node);
            }
            StatementKind::Namespace(namespace) => {
                self.statements(&namespace.body, context, in_trailing_closure);
            }
            StatementKind::Annotation(annotation) => {
                if let Some(constructor) = &annotation.constructor {
                    self.parameters(&constructor.parameters, context, in_trailing_closure);
                    self.statements(&constructor.body.statements, YieldContext::default(), false);
                }
            }
            StatementKind::Macro(macro_declaration) => {
                self.type_parameters(&macro_declaration.type_parameters);
                self.parameters(&macro_declaration.parameters, context, in_trailing_closure);
                if let Some(return_type) = &macro_declaration.return_type {
                    self.type_node(return_type);
                }
                self.statements(
                    &macro_declaration.body.statements,
                    YieldContext::default(),
                    false,
                );
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.statements(&declare_global.body, context, in_trailing_closure);
            }
            StatementKind::Variable(variable) => {
                self.variable(variable, context, in_trailing_closure)
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.expression(argument, context, in_trailing_closure);
                }
            }
            StatementKind::If(if_statement) => {
                self.expression(&if_statement.condition, context, in_trailing_closure);
                self.statement(&if_statement.then_branch, context, in_trailing_closure);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.statement(else_branch, context, in_trailing_closure);
                }
            }
            StatementKind::While(while_statement) => {
                self.expression(&while_statement.condition, context, in_trailing_closure);
                self.statement(&while_statement.body, context, in_trailing_closure);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.statement(&do_while_statement.body, context, in_trailing_closure);
                self.expression(&do_while_statement.condition, context, in_trailing_closure);
            }
            StatementKind::For(for_statement) => {
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.variable(variable, context, in_trailing_closure);
                        }
                        ForInitializer::Expression(expression) => {
                            self.expression(expression, context, in_trailing_closure);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.expression(condition, context, in_trailing_closure);
                }
                if let Some(update) = &for_statement.update {
                    self.expression(update, context, in_trailing_closure);
                }
                self.statement(&for_statement.body, context, in_trailing_closure);
            }
            StatementKind::ForIn(for_in_statement) => {
                self.for_each_binding(&for_in_statement.binding, context, in_trailing_closure);
                self.expression(&for_in_statement.expression, context, in_trailing_closure);
                self.statement(&for_in_statement.body, context, in_trailing_closure);
            }
            StatementKind::ForOf(for_of_statement) => {
                if for_of_statement.is_await && in_trailing_closure {
                    self.error(
                        for_of_statement.span,
                        "`for await` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                }
                self.for_each_binding(&for_of_statement.binding, context, in_trailing_closure);
                self.expression(&for_of_statement.expression, context, in_trailing_closure);
                self.statement(&for_of_statement.body, context, in_trailing_closure);
            }
            StatementKind::Break(_) | StatementKind::Continue(_) => {}
            StatementKind::Try(try_statement) => {
                self.block(&try_statement.body, context, in_trailing_closure);
                for (index, clause) in try_statement.catch_clauses.iter().enumerate() {
                    if clause.parameter.is_none() && index + 1 != try_statement.catch_clauses.len()
                    {
                        self.error(
                            clause.span,
                            "a catch-all clause must be the last catch clause",
                        );
                    }
                    if let Some(parameter) = &clause.parameter {
                        if let Some(pattern) = &parameter.pattern {
                            self.pattern(pattern);
                        }
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                        if let Some(guard) = &parameter.guard {
                            self.expression(guard, context, in_trailing_closure);
                        }
                    }
                    self.block(&clause.body, context, in_trailing_closure);
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.block(
                        finally_body,
                        YieldContext {
                            generator: context.generator,
                            match_target: context.match_target,
                            generator_finally: context.generator,
                        },
                        in_trailing_closure,
                    );
                }
            }
            StatementKind::Using(using_statement) => {
                if using_statement.is_await && in_trailing_closure {
                    self.error(
                        using_statement.span,
                        "`await using` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                }
                for declaration in &using_statement.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        self.type_node(type_node);
                    }
                    self.expression(&declaration.initializer, context, in_trailing_closure);
                }
            }
            StatementKind::Block(block) => {
                self.block(block, context, in_trailing_closure);
            }
            StatementKind::Expression(expression_statement) => {
                self.expression(
                    &expression_statement.expression,
                    context,
                    in_trailing_closure,
                );
            }
        }
    }

    fn variable(
        &mut self,
        variable: &VariableStatement,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for declaration in &variable.declarations {
            self.binding_pattern(&declaration.pattern, context, in_trailing_closure);
            if let Some(type_node) = &declaration.type_node {
                self.type_node(type_node);
            }
            if let Some(initializer) = &declaration.initializer {
                self.expression(initializer, context, in_trailing_closure);
            }
        }
    }

    fn for_each_binding(
        &mut self,
        binding: &ForEachBinding,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        match binding {
            ForEachBinding::Variable(variable) => {
                self.variable(variable, context, in_trailing_closure);
            }
            ForEachBinding::Expression(expression) => {
                self.expression(expression, context, in_trailing_closure);
            }
        }
    }

    fn block(&mut self, block: &BlockStatement, context: YieldContext, in_trailing_closure: bool) {
        self.statements(&block.statements, context, in_trailing_closure);
    }

    fn function_declaration(
        &mut self,
        function: &FunctionDeclaration,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.type_parameters(&function.type_parameters);
        self.parameters(&function.parameters, outer_context, in_trailing_closure);
        if let Some(return_type) = &function.return_type {
            self.type_node(return_type);
        }
        self.statements(
            &function.body.statements,
            YieldContext {
                generator: function.is_generator,
                match_target: false,
                generator_finally: false,
            },
            false,
        );
    }

    fn function_expression(
        &mut self,
        function: &FunctionExpression,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.type_parameters(&function.type_parameters);
        self.parameters(&function.parameters, outer_context, in_trailing_closure);
        if let Some(return_type) = &function.return_type {
            self.type_node(return_type);
        }
        self.statements(
            &function.body.statements,
            YieldContext {
                generator: function.is_generator,
                match_target: false,
                generator_finally: false,
            },
            false,
        );
    }

    fn arrow(
        &mut self,
        arrow: &ArrowFunctionExpression,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.type_parameters(&arrow.type_parameters);
        for parameter in &arrow.parameters {
            for annotation in &parameter.annotations {
                self.error(
                    annotation.span,
                    "annotations are not allowed on arrow function parameters",
                );
            }
        }
        self.parameters(&arrow.parameters, outer_context, in_trailing_closure);
        if let Some(return_type) = &arrow.return_type {
            self.type_node(return_type);
        }
        match &arrow.body {
            ArrowFunctionBody::Expression(expression) => {
                self.expression(expression, YieldContext::default(), in_trailing_closure);
            }
            ArrowFunctionBody::Block(block) => {
                self.block(block, YieldContext::default(), in_trailing_closure);
            }
        }
    }

    fn class(
        &mut self,
        class: &ClassDeclaration,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.class_parts(
            class.is_abstract,
            &class.type_parameters,
            class.extends.as_ref(),
            &class.implements,
            &class.members,
            context,
            in_trailing_closure,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn class_parts(
        &mut self,
        is_abstract_class: bool,
        type_parameters: &[TypeParameter],
        extends: Option<&ClassHeritage>,
        implements: &[TypeNode],
        members: &[ClassMember],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.type_parameters(type_parameters);
        if let Some(extends) = extends {
            match extends {
                ClassHeritage::Type(type_node) => self.type_node(type_node),
                ClassHeritage::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
            }
        }
        for interface in implements {
            self.type_node(interface);
        }

        for member in members {
            self.reject_transparent_annotations(&member.annotations, member.span);
            let member_modifiers = match &member.kind {
                ClassMemberKind::Field(field) => Some(&field.modifiers),
                ClassMemberKind::Method(method) => Some(&method.modifiers),
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    Some(&accessor.modifiers)
                }
                ClassMemberKind::Constructor(constructor) => Some(&constructor.modifiers),
                ClassMemberKind::IndexSignature(_) | ClassMemberKind::StaticBlock(_) => None,
            };
            if member_modifiers.is_some_and(|modifiers| modifiers.is_override) && extends.is_none()
            {
                self.error(
                    member.span,
                    "`override` is only valid in a class with a base class",
                );
            }
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.member_name(&field.name, in_trailing_closure);
                    if field.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if field.initializer.is_some() {
                            self.error(field.span, "an abstract field cannot have an initializer");
                        }
                        if field.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if field.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                    }
                    if field.definite && field.initializer.is_some() {
                        self.error(
                            field.span,
                            "a definitely assigned field cannot have an initializer",
                        );
                    }
                    if field.definite && field.modifiers.is_abstract {
                        self.error(
                            field.span,
                            "an abstract field cannot use a definite assignment assertion",
                        );
                    }
                    if let Some(type_node) = &field.type_node {
                        self.type_node(type_node);
                    }
                    if let Some(initializer) = &field.initializer {
                        self.expression(initializer, YieldContext::default(), in_trailing_closure);
                    }
                }
                ClassMemberKind::Method(method) => {
                    self.member_name(&method.name, in_trailing_closure);
                    if method.modifiers.is_readonly {
                        self.error(
                            member.span,
                            "`readonly` is only valid on class fields and parameter properties",
                        );
                    }
                    if method.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if method.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if !method.body.span.is_empty() {
                            self.error(method.body.span, "an abstract method cannot have a body");
                        }
                        if method.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                        if method.is_async {
                            self.error(member.span, "an abstract method cannot be async");
                        }
                        if method.is_generator {
                            self.error(member.span, "an abstract method cannot be a generator");
                        }
                    }
                    self.type_parameters(&method.type_parameters);
                    self.parameters(&method.parameters, context, in_trailing_closure);
                    if let Some(return_type) = &method.return_type {
                        self.type_node(return_type);
                    }
                    self.statements(
                        &method.body.statements,
                        YieldContext {
                            generator: method.is_generator,
                            match_target: false,
                            generator_finally: false,
                        },
                        false,
                    );
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    self.member_name(&accessor.name, in_trailing_closure);
                    if accessor.is_async {
                        self.error(member.span, "class accessors cannot be async");
                    }
                    if accessor.modifiers.is_readonly {
                        self.error(
                            member.span,
                            "`readonly` is only valid on class fields and parameter properties",
                        );
                    }
                    if accessor.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if accessor.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if accessor.body.is_some() {
                            self.error(member.span, "an abstract accessor cannot have a body");
                        }
                        if accessor.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                    }
                    if matches!(member.kind, ClassMemberKind::Getter(_)) {
                        if !accessor.parameters.is_empty() {
                            self.error(member.span, "a getter cannot declare parameters");
                        }
                    } else {
                        if accessor.parameters.len() != 1 {
                            self.error(member.span, "a setter must declare exactly one parameter");
                        } else {
                            let parameter = &accessor.parameters[0];
                            if parameter.is_rest
                                || parameter.optional
                                || parameter.default_value.is_some()
                            {
                                self.error(
                                    parameter.span,
                                    "a setter parameter cannot be optional, rest, or have a default value",
                                );
                            }
                        }
                        if accessor.return_type.is_some() {
                            self.error(member.span, "a setter cannot declare a return type");
                        }
                    }
                    self.parameters(&accessor.parameters, context, in_trailing_closure);
                    if let Some(return_type) = &accessor.return_type {
                        self.type_node(return_type);
                    }
                    if let Some(body) = &accessor.body {
                        self.statements(&body.statements, YieldContext::default(), false);
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    if constructor.modifiers.is_readonly {
                        self.error(member.span, "a constructor cannot be readonly");
                    }
                    self.type_parameters(&constructor.type_parameters);
                    self.parameters(&constructor.parameters, context, in_trailing_closure);
                    self.statements(&constructor.body.statements, YieldContext::default(), false);
                }
                ClassMemberKind::IndexSignature(signature) => {
                    self.type_node(&signature.parameter_type);
                    self.type_node(&signature.type_node);
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.statements(&block.body.statements, YieldContext::default(), false);
                }
            }
        }
    }

    fn interface(
        &mut self,
        interface: &InterfaceDeclaration,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.interface_depth += 1;
        for parameter in &interface.type_parameters {
            if let Some(constraint) = &parameter.constraint {
                self.type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.type_node(default);
            }
        }
        for parent in &interface.extends {
            self.type_node(parent);
        }

        let transparent = self.annotations_contain_transparent(&interface.annotations);
        if transparent && (!interface.members.is_empty() || interface.type_computation.is_some()) {
            self.error(
                interface.span,
                "a `@Transparent` interface must have an empty body",
            );
        }

        let has_type_computation = interface.type_computation.is_some();
        let has_call = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::CallSignature(_)));
        let has_construct = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::ConstructSignature(_)));
        let has_return = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::Return(_)))
            || interface
                .type_computation
                .as_ref()
                .is_some_and(type_computation_contains_return);
        let has_type_alias = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::TypeAlias(_)))
            || interface
                .type_computation
                .as_ref()
                .is_some_and(type_computation_contains_type_alias);

        if has_type_computation && !interface.extends.is_empty() {
            self.error(
                interface.span,
                "type calculation interfaces cannot extend other interfaces",
            );
        }

        if has_type_alias && !has_return {
            self.error_with_code(
                interface.span,
                "type-computation-return",
                "local `type` aliases are only allowed in type calculation interfaces with a `return` member",
            );
        } else if has_type_computation
            && interface.members.iter().any(|member| {
                !matches!(
                    member.kind,
                    InterfaceMemberKind::Return(_) | InterfaceMemberKind::TypeAlias(_)
                )
            })
        {
            self.error(
                interface.span,
                "type calculation interfaces may only contain local `type` aliases and `return <Type>` members",
            );
        } else if has_call && has_construct {
            self.error(
                interface.span,
                "function signature and constructor signature interfaces cannot be mixed",
            );
        } else if has_call
            && interface
                .members
                .iter()
                .any(|member| !matches!(member.kind, InterfaceMemberKind::CallSignature(_)))
        {
            self.error(
                interface.span,
                "function signature interfaces may only contain call signatures",
            );
        } else if has_construct {
            for member in &interface.members {
                if matches!(member.kind, InterfaceMemberKind::CallSignature(_)) {
                    self.error(
                        member.span,
                        "function signature and constructor signature interfaces cannot be mixed",
                    );
                }
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if method.body.is_some() {
                        self.error(
                            member.span,
                            "constructor signature interfaces may only declare static-side member contracts",
                        );
                    }
                }
            }
        }

        if let Some(type_computation) = &interface.type_computation {
            let flow = self.validate_type_computation_block(type_computation);
            if flow == TypeComputationFlow::FallsThrough && (has_return || !has_type_alias) {
                self.error_with_code(
                    interface.span,
                    "type-computation-return",
                    "type calculation interface must return a type on all normal paths",
                );
            }
        }

        for member in &interface.members {
            self.reject_transparent_annotations(&member.annotations, member.span);
            match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    self.member_name(&field.name, in_trailing_closure);
                    self.type_node(&field.type_node);
                }
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => {
                    self.member_name(&method.name, in_trailing_closure);
                    if matches!(member.kind, InterfaceMemberKind::Getter(_)) {
                        if !method.parameters.is_empty() {
                            self.error(
                                member.span,
                                "an interface getter cannot declare parameters",
                            );
                        }
                    } else if matches!(member.kind, InterfaceMemberKind::Setter(_)) {
                        if method.parameters.len() != 1 {
                            self.error(
                                member.span,
                                "an interface setter must declare exactly one parameter",
                            );
                        } else {
                            let parameter = &method.parameters[0];
                            if parameter.is_rest
                                || parameter.optional
                                || parameter.default_value.is_some()
                            {
                                self.error(
                                    parameter.span,
                                    "an interface setter parameter cannot be optional, rest, or have a default value",
                                );
                            }
                        }
                        if method.return_type.is_some() {
                            self.error(
                                member.span,
                                "an interface setter cannot declare a return type",
                            );
                        }
                    }
                    self.type_parameters(&method.type_parameters);
                    for parameter in &method.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                    }
                    if let Some(return_type) = &method.return_type {
                        self.type_node(return_type);
                    }
                    if let Some(body) = &method.body {
                        self.statements(
                            &body.statements,
                            YieldContext {
                                generator: method.is_generator,
                                match_target: false,
                                generator_finally: false,
                            },
                            false,
                        );
                    }
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    self.type_parameters(&signature.type_parameters);
                    for parameter in &signature.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                    }
                    self.type_node(&signature.return_type);
                }
                InterfaceMemberKind::Return(return_type) => {
                    if !has_type_computation {
                        self.type_node(&return_type.type_node);
                    }
                }
                InterfaceMemberKind::TypeAlias(type_alias) => {
                    if !has_type_computation {
                        self.type_parameters(&type_alias.type_parameters);
                        self.type_node(&type_alias.type_node);
                    }
                }
                InterfaceMemberKind::IndexSignature(signature) => {
                    self.type_node(&signature.parameter_type);
                    self.type_node(&signature.type_node);
                }
            }
        }

        let _ = (context, in_trailing_closure);
        self.interface_depth -= 1;
    }

    fn validate_type_computation_block(
        &mut self,
        block: &TypeComputationBlock,
    ) -> TypeComputationFlow {
        let mut returns = false;
        let mut saw_return_never = false;
        let mut reported_unreachable = false;

        for statement in &block.statements {
            if saw_return_never && !reported_unreachable {
                self.error_with_code(
                    statement.span(),
                    "unreachable-type-computation",
                    "unreachable statement after `return never` in a type computation block",
                );
                reported_unreachable = true;
            }

            if self.validate_type_computation_statement(statement) == TypeComputationFlow::Returns {
                returns = true;
            }
            if matches!(
                statement,
                TypeComputationStatement::Return(return_type)
                    if type_node_is_never(&return_type.type_node)
            ) {
                saw_return_never = true;
            }
        }

        if returns {
            TypeComputationFlow::Returns
        } else {
            TypeComputationFlow::FallsThrough
        }
    }

    fn validate_type_computation_statement(
        &mut self,
        statement: &TypeComputationStatement,
    ) -> TypeComputationFlow {
        match statement {
            TypeComputationStatement::TypeAlias(type_alias) => {
                self.type_parameters(&type_alias.type_parameters);
                self.type_node(&type_alias.type_node);
                TypeComputationFlow::FallsThrough
            }
            TypeComputationStatement::Return(return_type) => {
                self.type_node(&return_type.type_node);
                TypeComputationFlow::Returns
            }
            TypeComputationStatement::If(if_statement) => {
                self.type_node(&if_statement.condition);
                let then_flow = self.validate_type_computation_block(&if_statement.then_branch);
                let else_flow = if_statement
                    .else_branch
                    .as_ref()
                    .map_or(TypeComputationFlow::FallsThrough, |else_branch| {
                        self.validate_type_computation_statement(else_branch)
                    });
                if then_flow == TypeComputationFlow::Returns
                    && else_flow == TypeComputationFlow::Returns
                {
                    TypeComputationFlow::Returns
                } else {
                    TypeComputationFlow::FallsThrough
                }
            }
            TypeComputationStatement::Block(block) => self.validate_type_computation_block(block),
        }
    }

    fn type_parameters(&mut self, parameters: &[TypeParameter]) {
        for parameter in parameters {
            if let Some(constraint) = &parameter.constraint {
                self.type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.type_node(default);
            }
        }
    }

    fn member_name(&mut self, name: &MemberName, in_trailing_closure: bool) {
        if let MemberName::Computed(expression) = name {
            self.expression(expression, YieldContext::default(), in_trailing_closure);
        }
    }

    fn parameters(
        &mut self,
        parameters: &[Parameter],
        _context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for parameter in parameters {
            self.reject_transparent_annotations(&parameter.annotations, parameter.span);
            self.binding_pattern(
                &parameter.pattern,
                YieldContext::default(),
                in_trailing_closure,
            );
            if let Some(type_node) = &parameter.type_node {
                self.type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.expression(default_value, YieldContext::default(), in_trailing_closure);
            }
        }
    }

    fn binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        let BindingPattern::Array(array) = pattern else {
            return;
        };
        for element in &array.elements {
            match element {
                ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    self.binding_pattern(pattern, context, in_trailing_closure);
                    if let Some(default_value) = default_value {
                        self.expression(default_value, context, in_trailing_closure);
                    }
                }
                ArrayBindingElement::Hole(_) => {}
                ArrayBindingElement::Rest(rest) => {
                    self.binding_pattern(&rest.pattern, context, in_trailing_closure);
                }
            }
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => self.type_node(type_node),
            PatternKind::Or(alternatives) => {
                let mut expected = None;
                for alternative in alternatives {
                    self.pattern(alternative);
                    let mut bindings = Vec::new();
                    pattern_bindings(alternative, &mut bindings);
                    let mut names = HashSet::new();
                    for binding in &bindings {
                        if !names.insert(binding.name.clone()) {
                            self.error(
                                binding.span,
                                format!(
                                    "binding `{}` is repeated within one pattern alternative",
                                    binding.name
                                ),
                            );
                        }
                    }
                    if let Some(expected) = &expected {
                        if names != *expected {
                            self.error(
                                alternative.span,
                                "all `||` pattern alternatives must bind the same variable names",
                            );
                        }
                    } else {
                        expected = Some(names);
                    }
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.pattern(element);
                }
                self.reject_duplicate_pattern_bindings(&array.elements);
            }
            PatternKind::Enum { payload, .. } => {
                if let Some(payload) = payload {
                    for element in payload {
                        self.pattern(element);
                    }
                    self.reject_duplicate_pattern_bindings(payload);
                }
            }
            PatternKind::Rest(inner) => {
                self.pattern(inner);
            }
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::SpecialConstant(_) => {}
        }
    }

    fn reject_duplicate_pattern_bindings(&mut self, patterns: &[Pattern]) {
        let mut bindings = Vec::new();
        for pattern in patterns {
            pattern_bindings(pattern, &mut bindings);
        }
        let mut names = HashSet::new();
        for binding in bindings {
            if !names.insert(binding.name.clone()) {
                self.error(
                    binding.span,
                    format!(
                        "binding `{}` is repeated within one pattern alternative",
                        binding.name
                    ),
                );
            }
        }
    }

    fn expression(
        &mut self,
        expression: &Expression,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        match &expression.kind {
            ExpressionKind::Identifier(_)
            | ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.expression(expression, context, in_trailing_closure);
                        }
                        ArrayElement::Spread(spread) => {
                            self.expression(&spread.argument, context, in_trailing_closure);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => {
                self.expression(inner, context, in_trailing_closure);
            }
            ExpressionKind::Unary { operand, .. } => {
                self.expression(operand, context, in_trailing_closure);
            }
            ExpressionKind::Update { operand, .. } => {
                if !is_valid_update_target(operand) {
                    self.error(operand.span, "invalid update target");
                }
                self.expression(operand, context, in_trailing_closure);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.expression(left, context, in_trailing_closure);
                self.expression(right, context, in_trailing_closure);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.expression(value, context, in_trailing_closure);
                self.type_node(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.expression(condition, context, in_trailing_closure);
                self.expression(when_true, context, in_trailing_closure);
                self.expression(when_false, context, in_trailing_closure);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                if !is_valid_assignment_target(target) {
                    self.error(target.span, "invalid assignment target");
                }
                self.expression(target, context, in_trailing_closure);
                self.expression(value, context, in_trailing_closure);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional: _,
            } => {
                self.expression(callee, context, in_trailing_closure);
                for type_argument in type_arguments {
                    self.type_node(type_argument);
                }
                self.call_arguments(arguments, context, in_trailing_closure);
                if let Some(closure) = trailing_closure {
                    self.arrow(closure, context, true);
                }
            }
            ExpressionKind::Member { object, .. } => {
                self.expression(object, context, in_trailing_closure);
            }
            ExpressionKind::Index {
                object,
                index,
                optional: _,
            } => {
                self.expression(object, context, in_trailing_closure);
                self.expression(index, context, in_trailing_closure);
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                if let Some(identifier) = callee_identifier(callee) {
                    if identifier.name == "Function" {
                        self.error(
                            expression.span,
                            "`new Function` dynamic function construction is removed",
                        );
                    }
                    if matches!(identifier.name.as_str(), "Number" | "String" | "Boolean") {
                        self.error(
                            expression.span,
                            format!(
                                "`new {}` is not allowed; use the `{}` conversion function without `new`",
                                identifier.name, identifier.name
                            ),
                        );
                    }
                }
                self.expression(callee, context, in_trailing_closure);
                for type_argument in type_arguments {
                    self.type_node(type_argument);
                }
                self.call_arguments(arguments, context, in_trailing_closure);
                if let Some(closure) = trailing_closure {
                    self.arrow(closure, context, true);
                }
            }
            ExpressionKind::Await(inner) => {
                if in_trailing_closure {
                    self.error(
                        expression.span,
                        "`await` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                }
                self.expression(inner, context, in_trailing_closure);
            }
            ExpressionKind::Yield(yield_expression) => {
                if yield_expression.delegate && yield_expression.argument.is_none() {
                    self.error(
                        yield_expression.span,
                        "`yield*` requires a delegation operand",
                    );
                }
                if context.generator_finally && !context.match_target {
                    self.error(
                        yield_expression.span,
                        "a generator cannot yield from a `finally` block",
                    );
                }
                if yield_expression.delegate {
                    if context.match_target {
                        self.error(
                            yield_expression.span,
                            "`yield*` is not allowed in a match branch",
                        );
                    } else if !context.generator {
                        self.error(
                            yield_expression.span,
                            "`yield*` is only allowed inside a generator function",
                        );
                    }
                } else if !context.match_target && !context.generator {
                    self.error(
                        yield_expression.span,
                        "`yield` is only allowed in a generator function or match branch",
                    );
                }
                if let Some(argument) = &yield_expression.argument {
                    self.expression(argument, context, in_trailing_closure);
                }
            }
            ExpressionKind::Arrow(arrow) => {
                self.arrow(arrow, context, false);
            }
            ExpressionKind::Function(function) => {
                self.function_expression(function, context, in_trailing_closure);
            }
            ExpressionKind::Class(class) => {
                self.class_parts(
                    class.is_abstract,
                    &class.type_parameters,
                    class.extends.as_ref(),
                    &class.implements,
                    &class.members,
                    context,
                    in_trailing_closure,
                );
            }
            ExpressionKind::Import(import) => {
                if !is_compile_time_module_path(&import.argument) {
                    self.error(
                        import.argument.span,
                        "dynamic import requires a compile-time determinable module path",
                    );
                }
                self.expression(&import.argument, context, in_trailing_closure);
            }
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                self.expression(inner, context, in_trailing_closure);
                self.type_node(type_node);
            }
            ExpressionKind::Match(match_expression) => {
                self.expression(&match_expression.subject, context, in_trailing_closure);
                self.check_match_reachability(match_expression);
                for arm in &match_expression.arms {
                    self.pattern(&arm.pattern);
                    let arm_context = YieldContext {
                        generator: context.generator,
                        match_target: true,
                        generator_finally: context.generator_finally,
                    };
                    if let Some(guard) = &arm.guard {
                        self.expression(guard, arm_context, in_trailing_closure);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.expression(expression, arm_context, in_trailing_closure);
                        }
                        MatchArmBody::Block(block) => {
                            self.block(block, arm_context, in_trailing_closure);
                        }
                    }
                }
            }
            ExpressionKind::Template(template) => {
                for embedded in &template.expressions {
                    self.expression(embedded, context, in_trailing_closure);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.expression(&interpolation.expression, context, in_trailing_closure);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                if self.annotation_value_depth == 0 {
                    self.error(
                        expression.span,
                        "annotations are not expressions; use `@` only in declaration positions or nested annotation arguments",
                    );
                } else {
                    self.annotation_arguments(annotation, context, in_trailing_closure);
                }
            }
        }
    }

    fn call_arguments(
        &mut self,
        arguments: &[CallArgument],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                CallArgument::Spread(spread) => {
                    self.expression(&spread.argument, context, in_trailing_closure);
                }
            }
        }
    }

    fn annotation_arguments(
        &mut self,
        annotation: &Annotation,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.annotation_value_depth += 1;
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                AnnotationArgument::Type(type_node) => {
                    self.type_node(type_node);
                }
                AnnotationArgument::Spread(spread) => {
                    self.expression(&spread.argument, context, in_trailing_closure);
                }
            }
        }
        self.annotation_value_depth -= 1;
    }

    fn type_node(&mut self, type_node: &TypeNode) {
        if self.interface_depth > 0 && matches!(type_node.kind, TypeNodeKind::Function(_)) {
            self.error(
                type_node.span,
                "interface declarations cannot use inline arrow function types; refer to a named function interface",
            );
        }

        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if matches!(name.name.as_str(), "number" | "string" | "boolean") {
                    let replacement = match name.name.as_str() {
                        "number" => "Number",
                        "string" => "String",
                        _ => "Boolean",
                    };
                    self.error(
                        name.span,
                        format!(
                            "lowercase type `{}` is removed; use `{replacement}`",
                            name.name
                        ),
                    );
                }
                for argument in arguments {
                    self.type_node(argument);
                }
            }
            TypeNodeKind::Qualified { arguments, .. } => {
                for argument in arguments {
                    self.type_node(argument);
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if self.infer_allowed == 0 {
                    self.error(
                        type_node.span,
                        "`infer` is only valid in conditional `extends` clauses and type-match patterns",
                    );
                }
                if let Some(constraint) = constraint {
                    self.type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard => {
                if self.wildcard_allowed == 0 {
                    self.error(
                        type_node.span,
                        "the wildcard type is only valid in type-match patterns",
                    );
                }
            }
            TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.type_node(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.type_node(object_type);
                self.type_node(index_type);
            }
            TypeNodeKind::Readonly(inner) => {
                if !is_readonly_type_operand(inner) {
                    self.error(
                        type_node.span,
                        "`readonly` is only valid on array and tuple types",
                    );
                }
                self.type_node(inner);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.type_node(element);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.type_node(type_node),
            TypeNodeKind::Function(function) => {
                self.type_parameters(&function.type_parameters);
                for parameter in &function.parameters {
                    self.type_node(&parameter.type_node);
                }
                self.type_node(&function.type_node);
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.type_node(check_type);
                self.infer_allowed += 1;
                self.type_node(extends_type);
                self.infer_allowed -= 1;
                self.type_node(true_type);
                self.type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.type_node(left);
                self.type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    match &member.kind {
                        TypeMemberKind::Property(property) => {
                            self.type_node(&property.type_node);
                        }
                        TypeMemberKind::Method(method) => {
                            self.type_parameters(&method.type_parameters);
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::Getter(method) => {
                            if !method.parameters.is_empty() {
                                self.error(method.span, "a getter cannot declare parameters");
                            }
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::Setter(method) => {
                            if method.parameters.len() != 1 {
                                self.error(
                                    method.span,
                                    "a setter must declare exactly one parameter",
                                );
                            } else {
                                let parameter = &method.parameters[0];
                                if parameter.is_rest || parameter.optional {
                                    self.error(
                                        parameter.span,
                                        "a setter parameter cannot be optional or rest",
                                    );
                                }
                            }
                            if method.return_type.is_some() {
                                self.error(method.span, "a setter cannot declare a return type");
                            }
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::CallSignature(signature)
                        | TypeMemberKind::ConstructSignature(signature) => {
                            self.type_parameters(&signature.type_parameters);
                            for parameter in &signature.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            self.type_node(&signature.type_node);
                        }
                        TypeMemberKind::IndexSignature(signature) => {
                            self.type_node(&signature.parameter_type);
                            self.type_node(&signature.type_node);
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.type_node(&mapped.constraint);
                if let Some(name_type) = &mapped.name_type {
                    self.type_node(name_type);
                }
                self.type_node(&mapped.value_type);
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.type_node(type_node);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.type_node(&match_expression.subject);
                self.check_type_match_reachability(match_expression);
                for arm in &match_expression.arms {
                    if let Some(span) = first_inline_function_type(&arm.pattern)
                        .or_else(|| first_anonymous_callable_signature(&arm.pattern))
                    {
                        self.error(
                            span,
                            "type match patterns must refer to a named function interface instead of an inline arrow function type",
                        );
                    }
                    self.infer_allowed += 1;
                    self.wildcard_allowed += 1;
                    self.type_node(&arm.pattern);
                    self.wildcard_allowed -= 1;
                    self.infer_allowed -= 1;
                    if let Some(guard) = &arm.guard {
                        self.type_node(guard);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => self.type_node(type_node),
                        TypeMatchArmBody::Block(block) => {
                            for (index, statement) in block.statements.iter().enumerate() {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. } => {
                                        self.type_node(type_node);
                                    }
                                    TypeMatchBlockStatement::Expression {
                                        span,
                                        type_node,
                                        has_semicolon,
                                    } => {
                                        if !has_semicolon && index + 1 != block.statements.len() {
                                            self.error(
                                                *span,
                                                "a type match block expression without a semicolon must be the final statement",
                                            );
                                        }
                                        self.type_node(type_node);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn reject_transparent_annotations(&mut self, annotations: &[Annotation], span: Span) {
        if self.annotations_contain_transparent(annotations) {
            self.error(
                span,
                "`@Transparent` is only allowed on interface declarations",
            );
        }
    }

    fn annotations_contain_transparent(&self, annotations: &[Annotation]) -> bool {
        if !crate::annotations::checks_builtin("Transparent", &self.shadowed_builtins) {
            return false;
        }
        annotations.iter().any(|annotation| {
            annotation.name.segments.len() == 1 && annotation.name.segments[0].name == "Transparent"
        })
    }

    fn transparent_annotation_span(&self, statement: &Statement) -> Option<Span> {
        let annotations = match &statement.kind {
            StatementKind::Import(import) => &import.annotations,
            StatementKind::Function(function) => &function.annotations,
            StatementKind::Class(class) => &class.annotations,
            StatementKind::Enum(enum_declaration) => &enum_declaration.annotations,
            StatementKind::Interface(_) => return None,
            StatementKind::TypeAlias(type_alias) => &type_alias.annotations,
            StatementKind::Namespace(namespace) => &namespace.annotations,
            StatementKind::Annotation(annotation) => &annotation.annotations,
            StatementKind::Macro(macro_declaration) => &macro_declaration.annotations,
            _ => return None,
        };

        if self.annotations_contain_transparent(annotations) {
            Some(statement.span)
        } else {
            None
        }
    }
}

fn first_inline_function_type(type_node: &TypeNode) -> Option<Span> {
    match &type_node.kind {
        TypeNodeKind::Function(_) => Some(type_node.span),
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            arguments.iter().find_map(first_inline_function_type)
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => first_inline_function_type(inner),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => first_inline_function_type(object_type)
            .or_else(|| first_inline_function_type(index_type)),
        TypeNodeKind::Tuple(elements) => elements.iter().find_map(first_inline_function_type),
        TypeNodeKind::NamedTupleElement { type_node, .. } => first_inline_function_type(type_node),
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => first_inline_function_type(check_type)
            .or_else(|| first_inline_function_type(extends_type))
            .or_else(|| first_inline_function_type(true_type))
            .or_else(|| first_inline_function_type(false_type)),
        TypeNodeKind::Comparison { left, right, .. } => {
            first_inline_function_type(left).or_else(|| first_inline_function_type(right))
        }
        TypeNodeKind::Object(object) => {
            object.members.iter().find_map(|member| match &member.kind {
                TypeMemberKind::Property(property) => {
                    first_inline_function_type(&property.type_node)
                }
                TypeMemberKind::Method(method)
                | TypeMemberKind::Getter(method)
                | TypeMemberKind::Setter(method) => method
                    .parameters
                    .iter()
                    .find_map(|parameter| first_inline_function_type(&parameter.type_node))
                    .or_else(|| {
                        method
                            .return_type
                            .as_ref()
                            .and_then(first_inline_function_type)
                    }),
                TypeMemberKind::CallSignature(signature)
                | TypeMemberKind::ConstructSignature(signature) => signature
                    .parameters
                    .iter()
                    .find_map(|parameter| first_inline_function_type(&parameter.type_node))
                    .or_else(|| first_inline_function_type(&signature.type_node)),
                TypeMemberKind::IndexSignature(signature) => {
                    first_inline_function_type(&signature.parameter_type)
                        .or_else(|| first_inline_function_type(&signature.type_node))
                }
            })
        }
        TypeNodeKind::Mapped(mapped) => first_inline_function_type(&mapped.constraint)
            .or_else(|| {
                mapped
                    .name_type
                    .as_deref()
                    .and_then(first_inline_function_type)
            })
            .or_else(|| first_inline_function_type(&mapped.value_type)),
        TypeNodeKind::TemplateLiteral(template) => {
            template.types.iter().find_map(first_inline_function_type)
        }
        TypeNodeKind::Match(match_expression) => {
            first_inline_function_type(&match_expression.subject).or_else(|| {
                match_expression.arms.iter().find_map(|arm| {
                    first_inline_function_type(&arm.pattern)
                        .or_else(|| arm.guard.as_ref().and_then(first_inline_function_type))
                        .or_else(|| match &arm.body {
                            TypeMatchArmBody::Type(type_node) => {
                                first_inline_function_type(type_node)
                            }
                            TypeMatchArmBody::Block(block) => {
                                block
                                    .statements
                                    .iter()
                                    .find_map(|statement| match statement {
                                        TypeMatchBlockStatement::Yield { type_node, .. }
                                        | TypeMatchBlockStatement::Return { type_node, .. } => {
                                            first_inline_function_type(type_node)
                                        }
                                        TypeMatchBlockStatement::Expression {
                                            type_node, ..
                                        } => first_inline_function_type(type_node),
                                    })
                            }
                        })
                })
            })
        }
        TypeNodeKind::Infer { .. }
        | TypeNodeKind::Wildcard
        | TypeNodeKind::Literal(_)
        | TypeNodeKind::TypeQuery(_) => None,
    }
}

fn first_anonymous_callable_signature(type_node: &TypeNode) -> Option<Span> {
    match &type_node.kind {
        TypeNodeKind::Object(object) => {
            object.members.iter().find_map(|member| match &member.kind {
                TypeMemberKind::CallSignature(_) | TypeMemberKind::ConstructSignature(_) => {
                    Some(member.span)
                }
                _ => None,
            })
        }
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            arguments
                .iter()
                .find_map(first_anonymous_callable_signature)
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => first_anonymous_callable_signature(inner),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => first_anonymous_callable_signature(object_type)
            .or_else(|| first_anonymous_callable_signature(index_type)),
        TypeNodeKind::Tuple(elements) => {
            elements.iter().find_map(first_anonymous_callable_signature)
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            first_anonymous_callable_signature(type_node)
        }
        _ => None,
    }
}

fn is_compile_time_module_path(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::StringLiteral(_) => true,
        ExpressionKind::Template(template) => template.expressions.is_empty(),
        ExpressionKind::Parenthesized(inner) => is_compile_time_module_path(inner),
        _ => false,
    }
}

fn callee_identifier(expression: &Expression) -> Option<&Identifier> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => Some(identifier),
        ExpressionKind::Parenthesized(inner) => callee_identifier(inner),
        _ => None,
    }
}

fn pattern_bindings<'a>(pattern: &'a Pattern, bindings: &mut Vec<&'a Identifier>) {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => bindings.push(identifier),
        PatternKind::Or(alternatives) => {
            if let Some(alternative) = alternatives.first() {
                pattern_bindings(alternative, bindings);
            }
        }
        PatternKind::Array(array) => {
            for element in &array.elements {
                pattern_bindings(element, bindings);
            }
        }
        PatternKind::Enum { payload, .. } => {
            if let Some(payload) = payload {
                for element in payload {
                    pattern_bindings(element, bindings);
                }
            }
        }
        PatternKind::Rest(inner) => pattern_bindings(inner, bindings),
        PatternKind::Type { binding: None, .. }
        | PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::SpecialConstant(_) => {}
    }
}

fn module_export_name_value(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

fn declaration_export_names(statement: &Statement) -> Vec<String> {
    match &statement.kind {
        StatementKind::Function(function) => {
            if function.name.name.is_empty() {
                Vec::new()
            } else {
                vec![function.name.name.clone()]
            }
        }
        StatementKind::Class(class) => {
            if class.name.name.is_empty() {
                Vec::new()
            } else {
                vec![class.name.name.clone()]
            }
        }
        StatementKind::Enum(enum_declaration) => vec![enum_declaration.name.name.clone()],
        StatementKind::Interface(interface) => vec![interface.name.name.clone()],
        StatementKind::TypeAlias(type_alias) => vec![type_alias.name.name.clone()],
        StatementKind::Namespace(namespace) => namespace
            .name
            .segments
            .first()
            .map(|segment| vec![segment.name.clone()])
            .unwrap_or_default(),
        StatementKind::Annotation(annotation) => vec![annotation.name.name.clone()],
        StatementKind::Macro(macro_declaration) => vec![macro_declaration.name.name.clone()],
        StatementKind::Variable(variable) => {
            let mut names = Vec::new();
            for declaration in &variable.declarations {
                binding_pattern_names(&declaration.pattern, &mut names);
            }
            names
        }
        _ => Vec::new(),
    }
}

fn binding_pattern_names(pattern: &BindingPattern, names: &mut Vec<String>) {
    match pattern {
        BindingPattern::Identifier(identifier) => names.push(identifier.name.clone()),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        binding_pattern_names(pattern, names);
                    }
                    ArrayBindingElement::Hole(_) => {}
                    ArrayBindingElement::Rest(rest) => {
                        binding_pattern_names(&rest.pattern, names);
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatementScope {
    Module,
    Namespace,
    Local,
}

fn validate_statement_placement(
    statements: &[Statement],
    scope: StatementScope,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(_) if scope == StatementScope::Local => {
                diagnostics.push(Diagnostic::error(
                    statement.span,
                    "`import` declarations are only allowed at module or namespace scope",
                ));
            }
            StatementKind::TypeAlias(_) if scope == StatementScope::Local => {
                diagnostics.push(Diagnostic::error(
                    statement.span,
                    "`type` aliases are only allowed at module or namespace scope, or inside a type calculation interface",
                ));
            }
            StatementKind::Export(export) => {
                if scope == StatementScope::Local {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`export` declarations are only allowed at module or namespace scope",
                    ));
                }
                if scope != StatementScope::Module && export_declares_default(export) {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`export default` is only allowed at module top level",
                    ));
                }
            }
            StatementKind::DeclareGlobal(declare_global) => {
                if scope != StatementScope::Module {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`declare global` is only allowed at module top level",
                    ));
                }
                for body_statement in &declare_global.body {
                    if !matches!(body_statement.kind, StatementKind::Interface(_)) {
                        diagnostics.push(Diagnostic::error(
                            body_statement.span,
                            "`declare global` may only contain global interface extensions",
                        ));
                    }
                }
            }
            _ => {}
        }

        if let StatementKind::Namespace(namespace) = &statement.kind {
            validate_statement_placement(&namespace.body, StatementScope::Namespace, diagnostics);
            continue;
        }

        if let StatementKind::Export(export) = &statement.kind {
            if let ExportKind::Declaration(declaration)
            | ExportKind::DefaultDeclaration(declaration) = &export.kind
            {
                validate_statement_placement(
                    std::slice::from_ref(declaration.as_ref()),
                    scope,
                    diagnostics,
                );
            }
            continue;
        }

        for child in validation_child_statements(statement) {
            validate_statement_placement(
                std::slice::from_ref(child),
                StatementScope::Local,
                diagnostics,
            );
        }
    }
}

fn export_declares_default(export: &ExportDeclaration) -> bool {
    match &export.kind {
        ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => true,
        ExportKind::Named { specifiers, .. } => specifiers.iter().any(|specifier| {
            specifier
                .exported
                .as_ref()
                .unwrap_or(&specifier.local)
                .as_identifier()
                .is_some_and(|identifier| identifier.name == "default")
                || matches!(
                    specifier.exported.as_ref().unwrap_or(&specifier.local),
                    ModuleExportName::String(string) if string.value == "default"
                )
        }),
        ExportKind::All {
            namespace: Some(namespace),
            ..
        } => match namespace {
            ModuleExportName::Identifier(identifier) => identifier.name == "default",
            ModuleExportName::String(string) => string.value == "default",
        },
        ExportKind::Declaration(_)
        | ExportKind::All {
            namespace: None, ..
        } => false,
    }
}

fn validation_child_statements(statement: &Statement) -> Vec<&Statement> {
    let mut children = Vec::new();
    match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                children.push(inner.as_ref());
            }
            ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => {}
        },
        StatementKind::Function(function) => {
            children.extend(function.body.statements.iter());
        }
        StatementKind::Class(class) => {
            for member in &class.members {
                match &member.kind {
                    ClassMemberKind::Method(method) => {
                        children.extend(method.body.statements.iter());
                    }
                    ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                        if let Some(body) = &accessor.body {
                            children.extend(body.statements.iter());
                        }
                    }
                    ClassMemberKind::Constructor(constructor) => {
                        children.extend(constructor.body.statements.iter());
                    }
                    ClassMemberKind::StaticBlock(block) => {
                        children.extend(block.body.statements.iter());
                    }
                    ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => {}
                }
            }
        }
        StatementKind::Interface(interface) => {
            for member in &interface.members {
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if let Some(body) = &method.body {
                        children.extend(body.statements.iter());
                    }
                }
            }
        }
        StatementKind::TypeAlias(_) => {}
        StatementKind::Namespace(namespace) => {
            children.extend(namespace.body.iter());
        }
        StatementKind::Macro(macro_declaration) => {
            children.extend(macro_declaration.body.statements.iter());
        }
        StatementKind::DeclareGlobal(declare_global) => {
            children.extend(declare_global.body.iter());
        }
        StatementKind::If(if_statement) => {
            children.push(&if_statement.then_branch);
            if let Some(else_branch) = &if_statement.else_branch {
                children.push(else_branch);
            }
        }
        StatementKind::While(while_statement) => {
            children.push(&while_statement.body);
        }
        StatementKind::DoWhile(do_while_statement) => {
            children.push(&do_while_statement.body);
        }
        StatementKind::For(for_statement) => {
            children.push(&for_statement.body);
        }
        StatementKind::ForIn(for_in_statement) => {
            children.push(&for_in_statement.body);
        }
        StatementKind::ForOf(for_of_statement) => {
            children.push(&for_of_statement.body);
        }
        StatementKind::Try(try_statement) => {
            children.extend(try_statement.body.statements.iter());
            for clause in &try_statement.catch_clauses {
                children.extend(clause.body.statements.iter());
            }
            if let Some(finally_body) = &try_statement.finally_body {
                children.extend(finally_body.statements.iter());
            }
        }
        StatementKind::Block(block) => {
            children.extend(block.statements.iter());
        }
        StatementKind::Import(_)
        | StatementKind::Enum(_)
        | StatementKind::Annotation(_)
        | StatementKind::Variable(_)
        | StatementKind::Return(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Using(_)
        | StatementKind::Expression(_)
        | StatementKind::Empty => {}
    }
    children
}

fn is_valid_assignment_target(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Identifier(_)
        | ExpressionKind::ArrayLiteral(_)
        | ExpressionKind::Parenthesized(_) => true,
        ExpressionKind::Member { optional, .. } | ExpressionKind::Index { optional, .. } => {
            !optional
        }
        _ => false,
    }
}

fn is_valid_update_target(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Identifier(_) | ExpressionKind::Parenthesized(_) => true,
        ExpressionKind::Member { optional, .. } | ExpressionKind::Index { optional, .. } => {
            !optional
        }
        _ => false,
    }
}

fn is_readonly_type_operand(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Array(_) | TypeNodeKind::Tuple(_) => true,
        TypeNodeKind::Parenthesized(inner) => is_readonly_type_operand(inner),
        _ => false,
    }
}

fn type_node_is_never(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => name.name == "never" && arguments.is_empty(),
        TypeNodeKind::Parenthesized(inner) => type_node_is_never(inner),
        _ => false,
    }
}

fn type_computation_contains_return(block: &TypeComputationBlock) -> bool {
    block
        .statements
        .iter()
        .any(type_computation_statement_contains_return)
}

fn type_computation_statement_contains_return(statement: &TypeComputationStatement) -> bool {
    match statement {
        TypeComputationStatement::Return(_) => true,
        TypeComputationStatement::If(if_statement) => {
            type_computation_contains_return(&if_statement.then_branch)
                || if_statement
                    .else_branch
                    .as_ref()
                    .is_some_and(|else_branch| {
                        type_computation_statement_contains_return(else_branch)
                    })
        }
        TypeComputationStatement::Block(block) => type_computation_contains_return(block),
        TypeComputationStatement::TypeAlias(_) => false,
    }
}

fn type_computation_contains_type_alias(block: &TypeComputationBlock) -> bool {
    block
        .statements
        .iter()
        .any(type_computation_statement_contains_type_alias)
}

fn type_computation_statement_contains_type_alias(statement: &TypeComputationStatement) -> bool {
    match statement {
        TypeComputationStatement::TypeAlias(_) => true,
        TypeComputationStatement::If(if_statement) => {
            type_computation_contains_type_alias(&if_statement.then_branch)
                || if_statement
                    .else_branch
                    .as_ref()
                    .is_some_and(|else_branch| {
                        type_computation_statement_contains_type_alias(else_branch)
                    })
        }
        TypeComputationStatement::Block(block) => type_computation_contains_type_alias(block),
        TypeComputationStatement::Return(_) => false,
    }
}
