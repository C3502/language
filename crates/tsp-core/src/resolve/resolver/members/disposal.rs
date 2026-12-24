//! Resolver members: disposal.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_using_resource(
        &mut self,
        declaration: &UsingDeclarator,
        is_await: bool,
    ) {
        let initializer_type = self.static_type_for_expression(&declaration.initializer);
        let initializer_is_unknown = initializer_type
            .is_some_and(|type_id| matches!(self.types.get(type_id), Some(StaticType::Unknown)));
        let (support, type_name) = match initializer_type {
            Some(type_id) => (
                self.dispose_support_for_static_type(type_id, &mut HashSet::new()),
                Some(self.display_static_type(type_id)),
            ),
            None => (DisposeSupport::Unknown, None),
        };
        let (support, type_name) = if support == DisposeSupport::Unknown && !initializer_is_unknown
        {
            match &declaration.type_node {
                Some(type_node) => {
                    let support = self.dispose_support_for_type_node(type_node);
                    (
                        support,
                        type_name.or_else(|| Some(type_node_label(type_node))),
                    )
                }
                None => (support, type_name),
            }
        } else {
            (support, type_name)
        };
        let invalid = initializer_is_unknown
            || match support {
                DisposeSupport::Sync => false,
                DisposeSupport::Async | DisposeSupport::Mixed => !is_await,
                DisposeSupport::Invalid => true,
                DisposeSupport::Unknown => false,
            };
        if !invalid {
            return;
        }
        let declaration_kind = if is_await { "await using" } else { "using" };
        let type_name = type_name.unwrap_or_else(|| "unknown".to_owned());
        let detail = match support {
            DisposeSupport::Async => "only supports an asynchronous `dispose()` result",
            DisposeSupport::Mixed => {
                "has a release result that is not statically known to be synchronous"
            }
            _ => "does not provide a compatible public `dispose()` method",
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            declaration.span,
            "using-resource-type",
            format!("{declaration_kind} resource type `{type_name}` {detail}"),
        ));
    }

    pub(in crate::resolve) fn dispose_support_for_type_node(
        &mut self,
        type_node: &TypeNode,
    ) -> DisposeSupport {
        if let Some(type_id) = self.static_type_for_annotation(type_node) {
            return self.dispose_support_for_static_type(type_id, &mut HashSet::new());
        }
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                let canonical = self
                    .lookup_type_binding(&name.name)
                    .and_then(|binding| binding.canonical);
                if canonical.as_deref() == Some("Disposable") {
                    return self.dispose_support_for_standard_disposable_node(arguments);
                }
                if canonical.as_deref() == Some("Generator") {
                    return DisposeSupport::Sync;
                }
                if self.interfaces.contains_key(&name.name) {
                    return self.interface_dispose_support(&name.name, &[], &mut HashSet::new());
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if let Some(canonical) = self.canonical_std_type_name(name) {
                    match canonical {
                        "Disposable" => {
                            return self.dispose_support_for_standard_disposable_node(arguments);
                        }
                        "Generator" => return DisposeSupport::Sync,
                        _ => {}
                    }
                }
            }
            TypeNodeKind::Parenthesized(inner) => {
                return self.dispose_support_for_type_node(inner);
            }
            _ => {}
        }
        DisposeSupport::Unknown
    }

    pub(in crate::resolve) fn dispose_support_for_standard_disposable_node(
        &mut self,
        arguments: &[TypeNode],
    ) -> DisposeSupport {
        if arguments.is_empty() {
            return DisposeSupport::Mixed;
        }
        if arguments.len() != 1 {
            return DisposeSupport::Invalid;
        }
        let Some(result_type) = self.static_type_for_annotation(&arguments[0]) else {
            return DisposeSupport::Unknown;
        };
        self.dispose_support_for_result_type(result_type, &mut HashSet::new())
    }

    pub(in crate::resolve) fn dispose_support_for_static_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<String>,
    ) -> DisposeSupport {
        let Some(static_type) = self.types.get(type_id).cloned() else {
            return DisposeSupport::Unknown;
        };
        match static_type {
            StaticType::This(Some(bound)) => self.dispose_support_for_static_type(bound, visited),
            StaticType::This(None) | StaticType::Unknown | StaticType::Never => {
                DisposeSupport::Unknown
            }
            StaticType::TypeParameter { .. } => {
                let Some(constraint) = self.type_parameter_constraints.get(&type_id).copied()
                else {
                    return DisposeSupport::Invalid;
                };
                let key = format!("dispose-parameter:{type_id}");
                if !visited.insert(key.clone()) {
                    return DisposeSupport::Invalid;
                }
                let support = self.dispose_support_for_static_type(constraint, visited);
                visited.remove(&key);
                support
            }
            StaticType::Null | StaticType::Undefined => DisposeSupport::Sync,
            StaticType::Class(name) => self.class_dispose_support(&name, &[], visited),
            StaticType::GenericClass { name, arguments } => {
                self.class_dispose_support(&name, &arguments, visited)
            }
            StaticType::Interface(name) => self.interface_dispose_support(&name, &[], visited),
            StaticType::GenericInterface { name, arguments } => {
                self.interface_dispose_support(&name, &arguments, visited)
            }
            StaticType::Union(members) => {
                let mut support = DisposeSupport::Sync;
                for member in members {
                    support = Self::combine_dispose_support(
                        support,
                        self.dispose_support_for_static_type(member, visited),
                    );
                }
                support
            }
            StaticType::Intersection(members) => {
                let mut support = None;
                let mut unknown = false;
                for member in members {
                    let member_support = self.dispose_support_for_static_type(member, visited);
                    match member_support {
                        DisposeSupport::Sync | DisposeSupport::Async | DisposeSupport::Mixed => {
                            support = Some(match support {
                                Some(previous) => {
                                    Self::combine_dispose_support(previous, member_support)
                                }
                                None => member_support,
                            });
                        }
                        DisposeSupport::Unknown => unknown = true,
                        DisposeSupport::Invalid => {}
                    }
                }
                support.unwrap_or(if unknown {
                    DisposeSupport::Unknown
                } else {
                    DisposeSupport::Invalid
                })
            }
            StaticType::Void
            | StaticType::Object
            | StaticType::Namespace(_)
            | StaticType::Function { .. }
            | StaticType::Tuple(_)
            | StaticType::ReadonlyTuple(_)
            | StaticType::Array(_)
            | StaticType::ReadonlyArray(_)
            | StaticType::Promise { .. }
            | StaticType::Boolean
            | StaticType::Int
            | StaticType::String
            | StaticType::Float
            | StaticType::Symbol
            | StaticType::Enum(_)
            | StaticType::GenericEnum { .. }
            | StaticType::EnumMember { .. }
            | StaticType::Structural(_)
            | StaticType::Literal(_) => DisposeSupport::Invalid,
        }
    }

    pub(in crate::resolve) fn class_dispose_support(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> DisposeSupport {
        let visit_key = format!(
            "class:{class_name}<{}>",
            arguments
                .iter()
                .filter_map(|argument| self.types.get(*argument))
                .map(|argument| self.static_type_key(argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return DisposeSupport::Unknown;
        }
        let Some(info) = self.classes.get(class_name).cloned() else {
            return DisposeSupport::Unknown;
        };
        if !self.class_definitions.contains(class_name) && !self.interfaces.contains_key(class_name)
        {
            return DisposeSupport::Unknown;
        }
        let substitutions = self.class_type_substitutions(class_name, arguments);
        if let Some(methods) = info.instance_methods.get("dispose") {
            let access = info
                .instance_access
                .get("dispose")
                .copied()
                .unwrap_or(MemberAccess::Public);
            if !access.is_public() {
                return DisposeSupport::Invalid;
            }
            let mut support = DisposeSupport::Invalid;
            for method in methods {
                if !Self::callable_accepts_argument_count(method, 0) {
                    continue;
                }
                match self.dispose_support_for_contract(method, &substitutions) {
                    DisposeSupport::Sync => return DisposeSupport::Sync,
                    DisposeSupport::Async => support = DisposeSupport::Async,
                    DisposeSupport::Mixed => support = DisposeSupport::Mixed,
                    DisposeSupport::Unknown if support == DisposeSupport::Invalid => {
                        support = DisposeSupport::Unknown;
                    }
                    _ => {}
                }
            }
            return support;
        }

        let mut unknown = false;
        for (index, base) in info.bases.iter().enumerate() {
            let support = match info.base_types.get(index).and_then(|base| {
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            }) {
                Some(base_type) => self.dispose_support_for_static_type(base_type, visited),
                None => self.class_dispose_support(base, &[], visited),
            };
            match support {
                DisposeSupport::Sync | DisposeSupport::Async | DisposeSupport::Mixed => {
                    return support;
                }
                DisposeSupport::Unknown => unknown = true,
                DisposeSupport::Invalid => {}
            }
        }
        if unknown {
            DisposeSupport::Unknown
        } else {
            DisposeSupport::Invalid
        }
    }

    pub(in crate::resolve) fn interface_dispose_support(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> DisposeSupport {
        let visit_key = format!(
            "interface:{interface_name}<{}>",
            arguments
                .iter()
                .filter_map(|argument| self.types.get(*argument))
                .map(|argument| self.static_type_key(argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return DisposeSupport::Unknown;
        }
        match self.std_interface_identity(interface_name) {
            Some("Disposable") => {
                if arguments.is_empty() {
                    return DisposeSupport::Mixed;
                }
                if arguments.len() != 1 {
                    return DisposeSupport::Invalid;
                }
                return self.dispose_support_for_result_type(arguments[0], &mut HashSet::new());
            }
            Some("Generator") => return DisposeSupport::Sync,
            Some(_) => return DisposeSupport::Invalid,
            _ => {}
        }
        let Some(contract) = self.interfaces.get(interface_name).cloned() else {
            return DisposeSupport::Unknown;
        };
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        if let Some(methods) = contract.methods.get("dispose") {
            let mut support = DisposeSupport::Invalid;
            for method in methods {
                if !method.access.is_public()
                    || method.optional
                    || !Self::callable_accepts_argument_count(method, 0)
                {
                    continue;
                }
                match self.dispose_support_for_contract(method, &substitutions) {
                    DisposeSupport::Sync => return DisposeSupport::Sync,
                    DisposeSupport::Async => support = DisposeSupport::Async,
                    DisposeSupport::Mixed => support = DisposeSupport::Mixed,
                    DisposeSupport::Unknown if support == DisposeSupport::Invalid => {
                        support = DisposeSupport::Unknown;
                    }
                    _ => {}
                }
            }
            return support;
        }
        let mut unknown = false;
        for base in &contract.base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                unknown = true;
                continue;
            };
            let support = self.dispose_support_for_static_type(base_type, visited);
            match support {
                DisposeSupport::Sync | DisposeSupport::Async | DisposeSupport::Mixed => {
                    return support;
                }
                DisposeSupport::Unknown => unknown = true,
                DisposeSupport::Invalid => {}
            }
        }
        if unknown {
            DisposeSupport::Unknown
        } else {
            DisposeSupport::Invalid
        }
    }

    pub(in crate::resolve) fn type_parameter_substitutions(
        &mut self,
        parameters: &[TypeParameter],
        arguments: &[usize],
    ) -> HashMap<String, usize> {
        let mut substitutions = HashMap::new();
        for (index, parameter) in parameters.iter().enumerate() {
            if let Some(argument) = arguments.get(index) {
                substitutions.insert(parameter.name.name.clone(), *argument);
                continue;
            }
            let Some(default) = &parameter.default else {
                continue;
            };
            if let Some(default_type) = self.static_type_for_annotation(default) {
                substitutions.insert(parameter.name.name.clone(), default_type);
            }
        }
        substitutions
    }

    pub(in crate::resolve) fn std_interface_identity(&self, name: &str) -> Option<&'static str> {
        let standard_export = std_export_for_canonical(name).or_else(|| {
            self.standard_type_identities
                .contains(name)
                .then(|| stdlib::export_by_name(name))
                .flatten()
        });
        if let Some(export) = standard_export {
            return stdlib::is_interface_name(export.name).then_some(export.name);
        }
        if self.interfaces.contains_key(name) {
            return None;
        }
        if let Some(canonical) = self.canonical_type_name(name) {
            if let Some(export) = stdlib::export_by_name(canonical) {
                if stdlib::is_interface_name(export.name) {
                    return Some(export.name);
                }
            }
        }
        match name {
            "Disposable" => Some("Disposable"),
            "Cloneable" => Some("Cloneable"),
            "Hashable" => Some("Hashable"),
            "Iterator" => Some("Iterator"),
            "Iterable" => Some("Iterable"),
            "Generator" => Some("Generator"),
            _ => None,
        }
    }

    pub(in crate::resolve) fn dispose_support_for_contract(
        &mut self,
        contract: &CallableContract,
        substitutions: &HashMap<String, usize>,
    ) -> DisposeSupport {
        let Some(type_id) = self.dispose_return_type(contract, substitutions) else {
            return DisposeSupport::Unknown;
        };
        self.dispose_support_for_result_type(type_id, &mut HashSet::new())
    }

    pub(in crate::resolve) fn dispose_support_for_result_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> DisposeSupport {
        if !visited.insert(type_id) {
            return DisposeSupport::Unknown;
        }
        match self.types.get(type_id).cloned() {
            Some(StaticType::Void | StaticType::Undefined) => DisposeSupport::Sync,
            Some(StaticType::Promise { value, .. }) => {
                if self.is_void_type(value)
                    || matches!(self.types.get(value), Some(StaticType::Never))
                {
                    DisposeSupport::Async
                } else {
                    DisposeSupport::Invalid
                }
            }
            Some(StaticType::Union(members)) => {
                let mut support = DisposeSupport::Sync;
                for member in members {
                    support = Self::combine_dispose_support(
                        support,
                        self.dispose_support_for_result_type(member, visited),
                    );
                }
                support
            }
            Some(StaticType::Never) => DisposeSupport::Sync,
            Some(StaticType::TypeParameter { .. }) => self
                .type_parameter_constraints
                .get(&type_id)
                .copied()
                .map_or(DisposeSupport::Invalid, |constraint| {
                    self.dispose_support_for_result_type(constraint, visited)
                }),
            Some(_) => DisposeSupport::Invalid,
            None => DisposeSupport::Unknown,
        }
    }

    pub(in crate::resolve) fn using_release_error_type(
        &mut self,
        declaration: &UsingDeclarator,
    ) -> Option<usize> {
        let initializer = self.static_type_for_expression(&declaration.initializer);
        if initializer.is_some_and(|type_id| self.static_type_is_nullish(type_id)) {
            return None;
        }
        let annotation_type = declaration
            .type_node
            .as_ref()
            .and_then(|type_node| self.static_type_for_annotation(type_node));
        let mut errors = Vec::new();
        for type_id in annotation_type.into_iter().chain(initializer) {
            errors.extend(self.dispose_errors_for_static_type(type_id, &mut HashSet::new()));
        }
        self.union_non_never_types(errors)
    }

    pub(in crate::resolve) fn dispose_errors_for_static_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<String>,
    ) -> Vec<usize> {
        let Some(static_type) = self.types.get(type_id).cloned() else {
            return Vec::new();
        };
        match static_type {
            StaticType::This(Some(bound)) => self.dispose_errors_for_static_type(bound, visited),
            StaticType::This(None)
            | StaticType::Null
            | StaticType::Undefined
            | StaticType::Unknown
            | StaticType::Never => Vec::new(),
            StaticType::TypeParameter { .. } => {
                let Some(constraint) = self.type_parameter_constraints.get(&type_id).copied()
                else {
                    return Vec::new();
                };
                if !visited.insert(format!("dispose-errors:parameter:{type_id}")) {
                    return Vec::new();
                }
                self.dispose_errors_for_static_type(constraint, visited)
            }
            StaticType::Class(name) => self.class_dispose_errors(&name, &[], visited),
            StaticType::GenericClass { name, arguments } => {
                self.class_dispose_errors(&name, &arguments, visited)
            }
            StaticType::Interface(name) => self.interface_dispose_errors(&name, &[], visited),
            StaticType::GenericInterface { name, arguments } => {
                self.interface_dispose_errors(&name, &arguments, visited)
            }
            StaticType::Union(members) | StaticType::Intersection(members) => {
                let mut errors = Vec::new();
                for member in members {
                    errors.extend(self.dispose_errors_for_static_type(member, visited));
                }
                errors
            }
            StaticType::Void
            | StaticType::Object
            | StaticType::Namespace(_)
            | StaticType::Function { .. }
            | StaticType::Tuple(_)
            | StaticType::ReadonlyTuple(_)
            | StaticType::Array(_)
            | StaticType::ReadonlyArray(_)
            | StaticType::Promise { .. }
            | StaticType::Boolean
            | StaticType::Int
            | StaticType::String
            | StaticType::Float
            | StaticType::Symbol
            | StaticType::Enum(_)
            | StaticType::GenericEnum { .. }
            | StaticType::EnumMember { .. }
            | StaticType::Structural(_)
            | StaticType::Literal(_) => Vec::new(),
        }
    }

    pub(in crate::resolve) fn class_dispose_errors(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Vec<usize> {
        let visit_key = format!(
            "dispose-errors:class:{class_name}<{}>",
            arguments
                .iter()
                .filter_map(|argument| self.types.get(*argument))
                .map(|argument| self.static_type_key(argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return Vec::new();
        }
        let Some(info) = self.classes.get(class_name).cloned() else {
            return Vec::new();
        };
        if !self.class_definitions.contains(class_name) && !self.interfaces.contains_key(class_name)
        {
            return Vec::new();
        }
        let substitutions = self.class_type_substitutions(class_name, arguments);
        if let Some(methods) = info.instance_methods.get("dispose") {
            let access = info
                .instance_access
                .get("dispose")
                .copied()
                .unwrap_or(MemberAccess::Public);
            if !access.is_public() {
                return Vec::new();
            }
            let mut errors = Vec::new();
            for method in methods {
                if Self::callable_accepts_argument_count(method, 0) {
                    errors.extend(self.dispose_errors_for_contract(method, &substitutions));
                }
            }
            return errors;
        }
        let mut errors = Vec::new();
        for (index, base) in info.bases.iter().enumerate() {
            match info.base_types.get(index).and_then(|base| {
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            }) {
                Some(base_type) => {
                    errors.extend(self.dispose_errors_for_static_type(base_type, visited))
                }
                None => errors.extend(self.class_dispose_errors(base, &[], visited)),
            }
        }
        errors
    }

    pub(in crate::resolve) fn interface_dispose_errors(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Vec<usize> {
        let visit_key = format!(
            "dispose-errors:interface:{interface_name}<{}>",
            arguments
                .iter()
                .filter_map(|argument| self.types.get(*argument))
                .map(|argument| self.static_type_key(argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return Vec::new();
        }
        match self.std_interface_identity(interface_name) {
            Some("Disposable") => {
                let Some(result_type) = arguments.first().copied() else {
                    return vec![self.error_base_type()];
                };
                return self.dispose_errors_for_result_type(result_type, &mut HashSet::new());
            }
            Some("Generator") => return Vec::new(),
            Some(_) => return Vec::new(),
            _ => {}
        }
        let Some(contract) = self.interfaces.get(interface_name).cloned() else {
            return Vec::new();
        };
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        if let Some(methods) = contract.methods.get("dispose") {
            let mut errors = Vec::new();
            for method in methods {
                if method.access.is_public()
                    && !method.optional
                    && Self::callable_accepts_argument_count(method, 0)
                {
                    errors.extend(self.dispose_errors_for_contract(method, &substitutions));
                }
            }
            return errors;
        }
        let mut errors = Vec::new();
        for base in &contract.base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            errors.extend(self.dispose_errors_for_static_type(base_type, visited));
        }
        errors
    }

    pub(in crate::resolve) fn dispose_errors_for_contract(
        &mut self,
        contract: &CallableContract,
        substitutions: &HashMap<String, usize>,
    ) -> Vec<usize> {
        let Some(type_id) = self.dispose_return_type(contract, substitutions) else {
            return Vec::new();
        };
        self.dispose_errors_for_result_type(type_id, &mut HashSet::new())
    }

    pub(in crate::resolve) fn dispose_return_type(
        &mut self,
        contract: &CallableContract,
        substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        contract
            .return_type
            .as_ref()
            .and_then(|node| {
                self.static_type_for_annotation_inner(node, substitutions, &mut HashSet::new())
            })
            .or(contract.inferred_return_type)
    }

    pub(in crate::resolve) fn dispose_errors_for_result_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> Vec<usize> {
        if !visited.insert(type_id) {
            return Vec::new();
        }
        match self.types.get(type_id).cloned() {
            Some(StaticType::Promise { error, .. }) => {
                if matches!(self.types.get(error), Some(StaticType::Never)) {
                    Vec::new()
                } else {
                    vec![error]
                }
            }
            Some(StaticType::Union(members)) => {
                let mut errors = Vec::new();
                for member in members {
                    errors.extend(self.dispose_errors_for_result_type(member, visited));
                }
                errors
            }
            Some(StaticType::TypeParameter { .. }) => self
                .type_parameter_constraints
                .get(&type_id)
                .copied()
                .map_or_else(Vec::new, |constraint| {
                    self.dispose_errors_for_result_type(constraint, visited)
                }),
            _ => Vec::new(),
        }
    }

    pub(in crate::resolve) fn union_non_never_types(&mut self, types: Vec<usize>) -> Option<usize> {
        let mut seen = HashSet::new();
        let types = types
            .into_iter()
            .filter(|type_id| {
                seen.insert(*type_id)
                    && !matches!(self.types.get(*type_id), Some(StaticType::Never))
            })
            .collect::<Vec<_>>();
        (!types.is_empty()).then(|| self.intern_union(types))
    }

    pub(in crate::resolve) fn is_void_type(&self, type_id: usize) -> bool {
        match self.types.get(type_id) {
            Some(StaticType::Void | StaticType::Undefined) => true,
            Some(StaticType::Union(members)) => {
                members.iter().all(|member| self.is_void_type(*member))
            }
            _ => false,
        }
    }

    pub(in crate::resolve) fn combine_dispose_support(
        left: DisposeSupport,
        right: DisposeSupport,
    ) -> DisposeSupport {
        match (left, right) {
            (DisposeSupport::Invalid, _) | (_, DisposeSupport::Invalid) => DisposeSupport::Invalid,
            (DisposeSupport::Unknown, _) | (_, DisposeSupport::Unknown) => DisposeSupport::Unknown,
            (DisposeSupport::Mixed, _) | (_, DisposeSupport::Mixed) => DisposeSupport::Mixed,
            (DisposeSupport::Sync, DisposeSupport::Sync) => DisposeSupport::Sync,
            (DisposeSupport::Async, DisposeSupport::Async) => DisposeSupport::Async,
            (DisposeSupport::Sync, DisposeSupport::Async)
            | (DisposeSupport::Async, DisposeSupport::Sync) => DisposeSupport::Mixed,
        }
    }
}
