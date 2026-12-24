//! Annotations: validator submodule.

use super::*;

impl<'a> AnnotationValidator<'a> {
    pub(crate) fn check_annotation_declaration(&mut self, declaration: &'a AnnotationDeclaration) {
        let mut seen = HashSet::new();
        for annotation in &declaration.annotations {
            let name = annotation_name(annotation);
            let AnnotationSymbol::MetaAnnotation(kind) =
                self.semantics.resolve_annotation(&annotation.name)
            else {
                self.error(
                    annotation.span,
                    format!(
                        "`@{name}` must refer to a built-in meta-annotation imported from `std`"
                    ),
                );
                continue;
            };
            if kind != MetaAnnotation::Target && !seen.insert(kind) {
                self.error(
                    annotation.span,
                    format!("built-in meta-annotation `@{name}` is not repeatable"),
                );
            }
            match kind {
                MetaAnnotation::Target => self.validate_target_meta_arguments(annotation),
                MetaAnnotation::Retention => self.validate_retention_meta_arguments(annotation),
                MetaAnnotation::Repeatable | MetaAnnotation::Inherited
                    if !annotation.arguments.is_empty() =>
                {
                    self.error(
                        annotation.span,
                        format!("`@{name}` does not accept arguments"),
                    );
                }
                _ => {}
            }
        }
        if let Some(constructor) = &declaration.constructor {
            if !constructor.body.statements.is_empty() {
                self.error_with_code(
                    constructor.body.span,
                    ANNOTATION_CONSTRUCTOR_CODE,
                    "annotation constructors must have an empty body",
                );
            }
            for (index, parameter) in constructor.parameters.iter().enumerate() {
                if parameter.is_rest && index + 1 != constructor.parameters.len() {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_CONSTRUCTOR_CODE,
                        "rest parameters must be the last annotation constructor parameter",
                    );
                }
                let later_required = constructor.parameters[index + 1..]
                    .iter()
                    .take_while(|later| !later.is_rest)
                    .any(|later| !later.optional && later.default_value.is_none());
                if later_required && (parameter.optional || parameter.default_value.is_some()) {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_CONSTRUCTOR_CODE,
                        "required annotation constructor parameters must precede optional and default parameters",
                    );
                }
                if !parameter
                    .modifiers
                    .iter()
                    .all(|modifier| annotation_parameter_modifier_is_allowed(*modifier))
                {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_CONSTRUCTOR_CODE,
                        "annotation constructor parameters only allow parameter-property modifiers",
                    );
                }
                let Some(type_node) = &parameter.type_node else {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        "annotation constructor parameters must declare an explicit compile-time type",
                    );
                    continue;
                };
                if !self.annotation_type_accepts(type_node, None, self.declaration_scope()) {
                    self.error_with_code(
                        type_node.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        "annotation constructor parameter types must be Int, Float, String, Boolean, null, undefined, a literal, a constant enum, a transparent type, an array, a tuple, or a nested annotation",
                    );
                }
                if let Some(default_value) = &parameter.default_value {
                    self.validate_annotation_default(default_value, type_node);
                }
            }
            self.check_parameters(&constructor.parameters, None);
        }
    }

    pub(crate) fn check_macro_declaration(&mut self, declaration: &'a MacroDeclaration) {
        self.check_macro_annotations(&declaration.annotations);
        self.check_parameters(&declaration.parameters, None);

        let constraints: HashMap<String, Option<TypeNode>> = declaration
            .type_parameters
            .iter()
            .map(|parameter| (parameter.name.name.clone(), parameter.constraint.clone()))
            .collect();

        match declaration.parameters.first() {
            None => {
                self.error_with_code(
                    declaration.name.span,
                    MACRO_TARGET_TYPE_CODE,
                    "macro declarations require a first parameter whose type is a std/ast AST node",
                );
            }
            Some(parameter) => {
                let Some(type_node) = &parameter.type_node else {
                    self.error_with_code(
                        parameter.span,
                        MACRO_TARGET_TYPE_CODE,
                        "the first macro parameter must declare an AST node type",
                    );
                    self.validate_macro_return_type(declaration, &constraints);
                    return;
                };
                if !self.macro_target_type_is_valid(
                    type_node,
                    &constraints,
                    &HashMap::new(),
                    &mut HashSet::new(),
                ) {
                    self.error_with_code(
                        type_node.span,
                        MACRO_TARGET_TYPE_CODE,
                        "the first macro parameter must be a std/ast AST node type such as ClassDeclaration, ImportDeclaration, or TypeNode",
                    );
                }
            }
        }

        self.validate_macro_return_type(declaration, &constraints);
    }

    pub(crate) fn validate_macro_return_type(
        &mut self,
        declaration: &'a MacroDeclaration,
        constraints: &HashMap<String, Option<TypeNode>>,
    ) {
        let Some(return_type) = &declaration.return_type else {
            if declaration.body.span.is_empty() {
                self.error_with_code(
                    declaration.name.span,
                    MACRO_RETURN_TYPE_CODE,
                    "a macro signature without an implementation requires an explicit return type",
                );
            }
            return;
        };
        let valid = if declaration.is_async {
            self.async_macro_return_type_is_valid(
                return_type,
                constraints,
                &HashMap::new(),
                &mut HashSet::new(),
            )
        } else {
            self.macro_return_type_is_valid(
                return_type,
                constraints,
                &HashMap::new(),
                &mut HashSet::new(),
            )
        };
        if !valid {
            self.error_with_code(
                return_type.span,
                MACRO_RETURN_TYPE_CODE,
                if declaration.is_async {
                    "async macro return types must be Promise<AST node | AST node sequence | void, Error>"
                } else {
                    "macro return types must be an AST node, an AST node sequence, or void"
                },
            );
        }
    }

    pub(crate) fn async_macro_return_type_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.async_macro_return_type_is_valid(inner, constraints, substitutions, seen)
            }
            TypeNodeKind::Named { name, arguments } => {
                let canonical = self
                    .environment
                    .imports
                    .get(&name.name)
                    .map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                if canonical != "Promise" {
                    return false;
                }
                if arguments.is_empty() || arguments.len() > 2 {
                    return false;
                }
                if !self.macro_return_type_is_valid(&arguments[0], constraints, substitutions, seen)
                {
                    return false;
                }
                arguments.get(1).is_none_or(|error| {
                    self.async_macro_error_type_is_valid(error, constraints, substitutions)
                })
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let Some(last) = name.segments.last() else {
                    return false;
                };
                let Some(first) = name.segments.first() else {
                    return false;
                };
                if last.name != "Promise"
                    || self.environment.has_local_declaration(&first.name)
                    || self.environment.imports.contains_key(&first.name)
                {
                    return false;
                }
                if arguments.is_empty() || arguments.len() > 2 {
                    return false;
                }
                if !self.macro_return_type_is_valid(&arguments[0], constraints, substitutions, seen)
                {
                    return false;
                }
                arguments.get(1).is_none_or(|error| {
                    self.async_macro_error_type_is_valid(error, constraints, substitutions)
                })
            }
            _ => false,
        }
    }

    pub(crate) fn async_macro_error_type_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.async_macro_error_type_is_valid(inner, constraints, substitutions)
            }
            TypeNodeKind::Named { name, .. } => {
                if constraints.contains_key(&name.name) || substitutions.contains_key(&name.name) {
                    return false;
                }
                let canonical = self
                    .environment
                    .imports
                    .get(&name.name)
                    .map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                matches!(canonical, "Error" | "never")
            }
            TypeNodeKind::Qualified { name, .. } => name
                .segments
                .last()
                .is_some_and(|name| matches!(name.name.as_str(), "Error" | "never")),
            _ => false,
        }
    }

    pub(crate) fn macro_union_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
        returns: bool,
        check_member: impl Fn(&TypeNode, &HashMap<String, TypeNode>, &mut HashSet<String>) -> bool,
    ) -> Option<bool> {
        use crate::macros::MacroTypeBinding;
        if let TypeNodeKind::Union(members) = &type_node.kind {
            return Some(
                members
                    .iter()
                    .all(|ty| check_member(ty, substitutions, seen)),
            );
        }
        let name = match &type_node.kind {
            TypeNodeKind::Named { name, .. } => {
                if constraints.contains_key(&name.name) || substitutions.contains_key(&name.name) {
                    return None;
                }
                std::borrow::Cow::Borrowed(name.name.as_str())
            }
            TypeNodeKind::Qualified { name, .. } => {
                std::borrow::Cow::Owned(crate::resolve::entity_name_key(name))
            }
            _ => return None,
        };
        let bindings = self
            .compile_time
            .as_ref()
            .and_then(crate::compile_time::Context::cast_types)
            .unwrap_or(&self.environment.cast_types);
        match bindings.lookup(&name, "")? {
            MacroTypeBinding::External(..) => crate::evaluation::linked_macro_signature_type(
                bindings,
                type_node,
                returns,
                is_ast_node_name,
            ),
            _ => None,
        }
    }

    pub(crate) fn macro_target_type_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        if let Some(valid) = self.macro_union_is_valid(
            type_node,
            constraints,
            substitutions,
            seen,
            false,
            |member, bound, seen| self.macro_target_type_is_valid(member, constraints, bound, seen),
        ) {
            return valid;
        }
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("macro-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = self.macro_target_type_is_valid(
                        substituted,
                        constraints,
                        substitutions,
                        seen,
                    );
                    seen.remove(&key);
                    return valid;
                }
                if constraints.contains_key(&name.name) {
                    let key = format!("macro-constraint:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = constraints
                        .get(&name.name)
                        .and_then(|constraint| constraint.as_ref())
                        .is_some_and(|constraint| {
                            self.macro_target_type_is_valid(
                                constraint,
                                constraints,
                                substitutions,
                                seen,
                            )
                        });
                    seen.remove(&key);
                    return valid;
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("macro-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let Some(target) = &alias.target else {
                        seen.remove(&key);
                        return true;
                    };
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let valid = self.macro_target_type_is_valid(target, constraints, &merged, seen);
                    seen.remove(&key);
                    return valid;
                }
                let imported = self.environment.imports.get(&name.name);
                if let Some(imported) = imported {
                    if imported.module == "std/ast" {
                        return is_ast_node_name(&imported.canonical);
                    }
                    return false;
                }
                if self.environment.has_local_declaration(&name.name) {
                    return false;
                }
                if is_ast_node_name(&name.name) {
                    return true;
                }
                if self.environment.classes.contains(&name.name)
                    || self.environment.enums.contains_key(&name.name)
                    || self.environment.annotations.contains(&name.name)
                    || self.environment.interfaces.contains_key(&name.name)
                {
                    return false;
                }
                if self.macro_type_name_is_known_invalid(&name.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Qualified { name, .. } => {
                let Some(last) = name.segments.last() else {
                    return true;
                };
                let Some(first) = name.segments.first() else {
                    return true;
                };
                if self.environment.has_local_declaration(&first.name) {
                    return false;
                }
                if self.environment.ast_namespaces.contains(&first.name) {
                    return is_ast_node_name(&last.name);
                }
                if self.environment.imports.contains_key(&first.name) {
                    return false;
                }
                if is_ast_node_name(&last.name) {
                    return true;
                }
                if self.macro_type_name_is_known_invalid(&last.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Parenthesized(inner) => {
                self.macro_target_type_is_valid(inner, constraints, substitutions, seen)
            }
            _ => false,
        }
    }

    pub(crate) fn macro_return_type_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        if let Some(valid) = self.macro_union_is_valid(
            type_node,
            constraints,
            substitutions,
            seen,
            true,
            |member, bound, seen| self.macro_return_type_is_valid(member, constraints, bound, seen),
        ) {
            return valid;
        }
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("macro-return-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = self.macro_return_type_is_valid(
                        substituted,
                        constraints,
                        substitutions,
                        seen,
                    );
                    seen.remove(&key);
                    return valid;
                }
                if constraints.contains_key(&name.name) {
                    let key = format!("macro-return-constraint:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = constraints
                        .get(&name.name)
                        .and_then(|constraint| constraint.as_ref())
                        .is_some_and(|constraint| {
                            self.macro_return_type_is_valid(
                                constraint,
                                constraints,
                                substitutions,
                                seen,
                            )
                        });
                    seen.remove(&key);
                    return valid;
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("macro-return-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let Some(target) = &alias.target else {
                        seen.remove(&key);
                        return true;
                    };
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let valid = self.macro_return_type_is_valid(target, constraints, &merged, seen);
                    seen.remove(&key);
                    return valid;
                }
                let imported = self.environment.imports.get(&name.name);
                let canonical =
                    imported.map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                if canonical == "void" && arguments.is_empty() {
                    return true;
                }
                if let Some(imported) = imported {
                    if imported.module == "std/ast" {
                        return is_ast_node_name(&imported.canonical);
                    }
                    return false;
                }
                if self.environment.has_local_declaration(&name.name) {
                    return false;
                }
                if is_array_type_name(canonical) {
                    return arguments.len() == 1
                        && self.macro_target_type_is_valid(
                            &arguments[0],
                            constraints,
                            substitutions,
                            seen,
                        );
                }
                if is_ast_node_name(&name.name) {
                    return true;
                }
                if self.environment.classes.contains(&name.name)
                    || self.environment.enums.contains_key(&name.name)
                    || self.environment.annotations.contains(&name.name)
                    || self.environment.interfaces.contains_key(&name.name)
                {
                    return false;
                }
                if self.macro_type_name_is_known_invalid(canonical) {
                    return false;
                }
                true
            }
            TypeNodeKind::Qualified { name, .. } => {
                let Some(last) = name.segments.last() else {
                    return true;
                };
                let Some(first) = name.segments.first() else {
                    return true;
                };
                if self.environment.has_local_declaration(&first.name) {
                    return false;
                }
                if self.environment.ast_namespaces.contains(&first.name) {
                    return is_ast_node_name(&last.name);
                }
                if self.environment.imports.contains_key(&first.name) {
                    return false;
                }
                if is_ast_node_name(&last.name) {
                    return true;
                }
                if self.macro_type_name_is_known_invalid(&last.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Array(inner) => {
                self.macro_target_type_is_valid(inner, constraints, substitutions, seen)
            }
            TypeNodeKind::Tuple(elements) => elements.iter().all(|element| {
                self.macro_return_sequence_element_is_valid(
                    element,
                    constraints,
                    substitutions,
                    seen,
                )
            }),
            TypeNodeKind::Readonly(inner) | TypeNodeKind::Parenthesized(inner) => {
                self.macro_return_type_is_valid(inner, constraints, substitutions, seen)
            }
            _ => false,
        }
    }

    pub(crate) fn macro_return_sequence_element_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.macro_return_sequence_element_is_valid(inner, constraints, substitutions, seen)
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self
                .macro_return_sequence_element_is_valid(
                    type_node,
                    constraints,
                    substitutions,
                    seen,
                ),
            _ => self.macro_target_type_is_valid(type_node, constraints, substitutions, seen),
        }
    }

    pub(crate) fn merge_type_parameter_substitutions(
        &self,
        parameters: &[TypeParameter],
        arguments: &[TypeNode],
        outer: &HashMap<String, TypeNode>,
    ) -> HashMap<String, TypeNode> {
        let mut merged = outer.clone();
        for (index, parameter) in parameters.iter().enumerate() {
            if let Some(argument) = arguments.get(index) {
                merged.insert(parameter.name.name.clone(), argument.clone());
            } else if let Some(default) = &parameter.default {
                merged.insert(parameter.name.name.clone(), default.clone());
            }
        }
        merged
    }

    pub(crate) fn macro_type_name_is_known_invalid(&self, name: &str) -> bool {
        matches!(
            name,
            "Int"
                | "Float"
                | "String"
                | "Boolean"
                | "unknown"
                | "void"
                | "never"
                | "null"
                | "undefined"
                | "Object"
                | "Promise"
                | "Function"
                | "Array"
                | "ReadonlyArray"
        ) || stdlib::is_constructor(name)
            || is_builtin_constant_enum(name)
            || is_known_std_non_ast_type(name)
            || self.environment.classes.contains(name)
            || self.environment.enums.contains_key(name)
            || self.environment.annotations.contains(name)
            || self.environment.interfaces.contains_key(name)
    }

    pub(crate) fn validate_retention_meta_arguments(&mut self, annotation: &'a Annotation) {
        if annotation.arguments.len() != 1 {
            self.error(
                annotation.span,
                "`@Retention` requires exactly one retention policy",
            );
            return;
        }
        let expression = match &annotation.arguments[0] {
            AnnotationArgument::Expression(expression) => expression,
            AnnotationArgument::Type(type_node) => {
                self.error(
                    type_node.span,
                    "`@Retention` requires a retention-policy enum value",
                );
                return;
            }
            AnnotationArgument::Spread(spread) => {
                self.error(
                    spread.span,
                    "`@Retention` requires a retention-policy enum value",
                );
                return;
            }
        };
        let valid = self
            .semantics
            .std_enum_member(expression, StdEnum::AnnotationRetention)
            .is_some_and(|member| matches!(member, "Source" | "Binary" | "Runtime"));
        if !valid {
            self.error(
                expression.span,
                "`@Retention` requires AnnotationRetention.Source, AnnotationRetention.Binary, or AnnotationRetention.Runtime",
            );
        }
    }

    pub(crate) fn validate_target_meta_arguments(&mut self, annotation: &'a Annotation) {
        if annotation.arguments.is_empty() {
            self.error(
                annotation.span,
                "`@Target` requires at least one annotation target",
            );
            return;
        }
        for argument in &annotation.arguments {
            let AnnotationArgument::Expression(expression) = argument else {
                self.error(
                    annotation.span,
                    "`@Target` arguments must be annotation-target enum values",
                );
                continue;
            };
            let Some(target) = self
                .semantics
                .std_enum_member(expression, StdEnum::AnnotationTarget)
            else {
                self.error(
                    expression.span,
                    "`@Target` arguments must be annotation-target enum values",
                );
                continue;
            };
            if AnnotationTarget::from_name(target).is_none() {
                self.error(
                    expression.span,
                    format!("unknown annotation target `{target}`"),
                );
            }
        }
    }
}
