//! Resolver members: receivers.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn known_receiver(
        &mut self,
        expression: &Expression,
    ) -> Option<KnownReceiver> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                let binding = self.lookup(&identifier.name)?;
                if binding.kind == BindingKind::Class {
                    let class_name = self.value_class_name(&identifier.name)?;
                    Some(KnownReceiver::named(KnownReceiverMember {
                        class_name,
                        class_arguments: Vec::new(),
                        is_static: true,
                        instance_class: None,
                        type_id: None,
                    }))
                } else {
                    self.receiver_from_static_type(binding.type_id?)
                }
            }
            ExpressionKind::This => self.receiver_from_static_type(self.lexical_receiver()?),
            ExpressionKind::Super => {
                let context = self.class_context()?;
                Some(KnownReceiver::named(KnownReceiverMember {
                    class_name: context.name.clone(),
                    class_arguments: Vec::new(),
                    is_static: context.is_static,
                    instance_class: (!context.is_static).then(|| context.name.clone()),
                    type_id: None,
                }))
            }
            ExpressionKind::New { callee, .. } | ExpressionKind::Call { callee, .. } => {
                let local_class = direct_identifier(callee)
                    .map(|identifier| identifier.name.clone())
                    .filter(|name| self.classes.contains_key(name));
                self.static_type_during_chain(expression)
                    .and_then(|type_id| self.receiver_from_static_type(type_id))
                    .or_else(|| {
                        let class_name = local_class?;
                        Some(KnownReceiver::named(KnownReceiverMember {
                            class_name: class_name.clone(),
                            class_arguments: Vec::new(),
                            is_static: false,
                            instance_class: Some(class_name),
                            type_id: None,
                        }))
                    })
            }
            ExpressionKind::Parenthesized(inner) => self.known_receiver(inner),
            ExpressionKind::As { type_node, .. } => self
                .static_type_for_annotation(type_node)
                .and_then(|type_id| self.receiver_from_static_type(type_id)),
            ExpressionKind::Member { .. }
            | ExpressionKind::Index { .. }
            | ExpressionKind::ArrayLiteral(_)
            | ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::Template(_) => self
                .static_type_during_chain(expression)
                .and_then(|type_id| self.receiver_from_static_type(type_id)),
            _ => None,
        }
    }

    pub(in crate::resolve) fn receiver_from_static_type(
        &self,
        type_id: usize,
    ) -> Option<KnownReceiver> {
        if let Some(class_name) = std_instance_class_name(self.types.get(type_id)?) {
            let class_name = core_std_origin(class_name);
            return Some(KnownReceiver::named(KnownReceiverMember {
                class_name: class_name.clone(),
                class_arguments: Vec::new(),
                is_static: false,
                instance_class: Some(class_name),
                type_id: None,
            }));
        }
        match self.types.get(type_id)? {
            StaticType::This(Some(bound)) => {
                let mut receiver = self.receiver_from_static_type(*bound)?;
                for member in &mut receiver.members {
                    member.type_id = Some(type_id);
                }
                Some(receiver)
            }
            StaticType::Function { signatures } => {
                Some(KnownReceiver::named(KnownReceiverMember {
                    class_name: signatures.first()?.constructor_owner.clone()?,
                    class_arguments: Vec::new(),
                    is_static: true,
                    instance_class: None,
                    type_id: Some(type_id),
                }))
            }
            StaticType::Array(element) => {
                let class_name = self.standard_nominal_origin_for_export("Array")?;
                Some(KnownReceiver::named(KnownReceiverMember {
                    class_name: class_name.clone(),
                    class_arguments: vec![*element],
                    is_static: false,
                    instance_class: Some(class_name),
                    type_id: Some(type_id),
                }))
            }
            StaticType::ReadonlyArray(element) => {
                let class_name = self.standard_nominal_origin_for_export("ReadonlyArray")?;
                Some(KnownReceiver::named(KnownReceiverMember {
                    class_name: class_name.clone(),
                    class_arguments: vec![*element],
                    is_static: false,
                    instance_class: Some(class_name),
                    type_id: Some(type_id),
                }))
            }
            StaticType::Promise { value, error } => {
                let class_name = self.standard_nominal_origin_for_export("Promise")?;
                Some(KnownReceiver::named(KnownReceiverMember {
                    class_name: class_name.clone(),
                    class_arguments: vec![*value, *error],
                    is_static: false,
                    instance_class: Some(class_name),
                    type_id: Some(type_id),
                }))
            }
            StaticType::Class(name) => Some(KnownReceiver::named(KnownReceiverMember {
                class_name: name.clone(),
                class_arguments: Vec::new(),
                is_static: false,
                instance_class: Some(name.clone()),
                type_id: Some(type_id),
            })),
            StaticType::GenericClass { name, arguments } => {
                Some(KnownReceiver::named(KnownReceiverMember {
                    class_name: name.clone(),
                    class_arguments: arguments.clone(),
                    is_static: false,
                    instance_class: Some(name.clone()),
                    type_id: Some(type_id),
                }))
            }
            StaticType::Interface(name) => Some(KnownReceiver::named(KnownReceiverMember {
                class_name: name.clone(),
                class_arguments: Vec::new(),
                is_static: self.interface_is_construct_interface(name, &mut HashSet::new()),
                instance_class: None,
                type_id: Some(type_id),
            })),
            StaticType::GenericInterface { name, arguments } => {
                Some(KnownReceiver::named(KnownReceiverMember {
                    class_name: name.clone(),
                    class_arguments: arguments.clone(),
                    is_static: self.interface_is_construct_interface(name, &mut HashSet::new()),
                    instance_class: None,
                    type_id: Some(type_id),
                }))
            }
            StaticType::Structural(_) => Some(KnownReceiver::named(KnownReceiverMember {
                class_name: "<mapped>".to_owned(),
                class_arguments: Vec::new(),
                is_static: false,
                instance_class: None,
                type_id: Some(type_id),
            })),
            StaticType::Intersection(members) => KnownReceiver::intersection(
                members
                    .iter()
                    .filter_map(|member| self.receiver_from_static_type(*member))
                    .flat_map(|receiver| receiver.members)
                    .collect(),
            ),
            StaticType::Union(members) => {
                let mut present = members
                    .iter()
                    .copied()
                    .filter(|member| !self.static_type_is_nullish(*member));
                let type_id = present.next()?;
                if present.next().is_some() {
                    return None;
                }
                self.receiver_from_static_type(type_id)
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn receiver_member_views(
        &mut self,
        receiver: &KnownReceiver,
        member: &str,
    ) -> Vec<ReceiverMemberView> {
        let mut views = Vec::new();
        for named in &receiver.members {
            let type_id = named.type_id.or_else(|| {
                if named.is_static && self.classes.contains_key(&named.class_name) {
                    Some(self.constructor_static_type(&named.class_name))
                } else {
                    std_prelude_instance_type(&named.class_name).map(|ty| self.intern_type(ty))
                }
            });
            if let Some(type_id) = type_id {
                views.extend(self.member_views_for_static_type(
                    type_id,
                    member,
                    named.is_static,
                    &mut HashSet::new(),
                ));
                continue;
            }
            let Some((owner, is_static, _)) = self
                .find_member_with_position(&named.class_name, member, named.is_static)
                .or_else(|| {
                    self.find_member_with_position(&named.class_name, member, !named.is_static)
                })
            else {
                continue;
            };
            let Some(contract) = self.class_member_contract_in_position(
                &named.class_name,
                member,
                is_static,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            views.push(ReceiverMemberView {
                owner,
                is_static,
                contract,
                substitutions: self
                    .class_type_substitutions(&named.class_name, &named.class_arguments),
            });
        }
        views
    }

    pub(in crate::resolve) fn member_views_for_static_type(
        &mut self,
        type_id: usize,
        member: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> Vec<ReceiverMemberView> {
        let Some(static_type) = self.types.get(type_id).cloned() else {
            return Vec::new();
        };
        let visit_key = format!(
            "{}:{}:{is_static}",
            self.static_type_key(&static_type),
            member
        );
        if !visited.insert(visit_key) {
            return Vec::new();
        }
        let mut views = match static_type {
            StaticType::This(Some(bound)) => {
                self.member_views_for_static_type(bound, member, is_static, visited)
            }
            StaticType::Intersection(members) => members
                .into_iter()
                .flat_map(|member_type| {
                    self.member_views_for_static_type(member_type, member, is_static, visited)
                })
                .collect(),
            StaticType::Interface(name) => {
                self.interface_member_views(&name, &[], member, is_static, visited)
            }
            StaticType::GenericInterface { name, arguments } => {
                self.interface_member_views(&name, &arguments, member, is_static, visited)
            }
            StaticType::Class(name) => {
                self.class_member_views(&name, &[], member, is_static, visited)
            }
            StaticType::GenericClass { name, arguments } => {
                self.class_member_views(&name, &arguments, member, is_static, visited)
            }
            StaticType::Function { signatures } if is_static => {
                let Some(owner) = signatures
                    .first()
                    .and_then(|signature| signature.constructor_owner.clone())
                else {
                    return Vec::new();
                };
                self.class_member_views(&owner, &[], member, true, visited)
            }
            StaticType::Array(element) => self
                .standard_nominal_origin_for_export("Array")
                .map_or_else(Vec::new, |class_name| {
                    self.class_member_views(&class_name, &[element], member, is_static, visited)
                }),
            StaticType::ReadonlyArray(element) => self
                .standard_nominal_origin_for_export("ReadonlyArray")
                .map_or_else(Vec::new, |interface_name| {
                    self.interface_member_views(
                        &interface_name,
                        &[element],
                        member,
                        is_static,
                        visited,
                    )
                }),
            StaticType::Promise { value, error } => self
                .standard_nominal_origin_for_export("Promise")
                .map_or_else(Vec::new, |class_name| {
                    self.class_member_views(
                        &class_name,
                        &[value, error],
                        member,
                        is_static,
                        visited,
                    )
                }),
            other => std_instance_class_name(&other).map_or_else(Vec::new, |class| {
                self.class_member_views(&core_std_origin(class), &[], member, is_static, visited)
            }),
        };
        // An inherited declaration sees the original receiver, including its type arguments.
        for view in &mut views {
            view.substitutions.insert("this".to_owned(), type_id);
        }
        views
    }

    pub(in crate::resolve) fn interface_member_views(
        &mut self,
        name: &str,
        arguments: &[usize],
        member: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> Vec<ReceiverMemberView> {
        if !is_static && self.std_interface_identity(name) == Some("Generator") {
            return self
                .generator_member_view(arguments, member)
                .into_iter()
                .collect();
        }
        let Some(contract) = self.interfaces.get(name).cloned() else {
            return Vec::new();
        };
        let substitutions = contract
            .type_parameters
            .iter()
            .zip(arguments)
            .map(|(parameter, argument)| (parameter.name.name.clone(), *argument))
            .collect::<HashMap<_, _>>();
        let properties = if is_static {
            &contract.static_properties
        } else {
            &contract.properties
        };
        if let Some(property) = properties.get(member) {
            return vec![ReceiverMemberView {
                owner: name.to_owned(),
                is_static,
                contract: ClassMemberContract::Property(Box::new(property.clone())),
                substitutions,
            }];
        }
        let methods = if is_static {
            &contract.static_methods
        } else {
            &contract.methods
        };
        if let Some(methods) = methods.get(member) {
            return vec![ReceiverMemberView {
                owner: name.to_owned(),
                is_static,
                contract: ClassMemberContract::Method(methods.clone()),
                substitutions,
            }];
        }

        let mut views = Vec::new();
        for base in &contract.base_types {
            let Some(base_id) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            views.extend(self.member_views_for_static_type(base_id, member, is_static, visited));
        }
        views
    }

    pub(in crate::resolve) fn class_member_views(
        &mut self,
        name: &str,
        arguments: &[usize],
        member: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> Vec<ReceiverMemberView> {
        let Some(info) = self.classes.get(name).cloned() else {
            return Vec::new();
        };
        let substitutions = self.class_type_substitutions(name, arguments);
        let (properties, methods) = if is_static {
            (&info.static_properties, &info.static_methods)
        } else {
            (&info.instance_properties, &info.instance_methods)
        };
        if let Some(property) = properties.get(member) {
            return vec![ReceiverMemberView {
                owner: name.to_owned(),
                is_static,
                contract: ClassMemberContract::Property(Box::new(property.clone())),
                substitutions,
            }];
        }
        if let Some(methods) = methods.get(member) {
            return vec![ReceiverMemberView {
                owner: name.to_owned(),
                is_static,
                contract: ClassMemberContract::Method(methods.clone()),
                substitutions,
            }];
        }

        let mut views = Vec::new();
        for base in &info.base_types {
            let Some(base_id) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            views.extend(self.member_views_for_static_type(base_id, member, is_static, visited));
        }
        views
    }

    pub(in crate::resolve) fn resolved_property_view_type(
        &mut self,
        view: &ReceiverMemberView,
    ) -> Option<usize> {
        let ClassMemberContract::Property(property) = &view.contract else {
            return None;
        };
        let ty = self.property_contract_static_type(property, &view.substitutions)?;
        Some(
            if self
                .classes
                .get(&view.owner)
                .is_some_and(|info| info.annotation)
            {
                self.annotation_data_type(ty)
            } else {
                ty
            },
        )
    }

    pub(in crate::resolve) fn annotation_data_type(&mut self, ty: usize) -> usize {
        match self.types.get(ty).cloned() {
            Some(StaticType::Array(item) | StaticType::ReadonlyArray(item)) => {
                let item = self.annotation_data_type(item);
                self.intern_type(StaticType::ReadonlyArray(item))
            }
            Some(StaticType::Tuple(items) | StaticType::ReadonlyTuple(items)) => {
                let items = items
                    .into_iter()
                    .map(|item| self.annotation_data_type(item))
                    .collect();
                self.intern_type(StaticType::ReadonlyTuple(items))
            }
            Some(StaticType::Union(items)) => {
                let items: Vec<_> = items
                    .into_iter()
                    .map(|item| self.annotation_data_type(item))
                    .collect();
                self.intern_union(items)
            }
            _ => ty,
        }
    }

    pub(in crate::resolve) fn receiver_property_type(
        &mut self,
        receiver: &KnownReceiver,
        member: &str,
    ) -> Option<usize> {
        if let Some(type_id) = receiver.single().and_then(|member| member.type_id) {
            if let Some(StaticType::Structural(object_index)) = self.types.get(type_id).cloned() {
                let property = self.structural_property(object_index, member)?;
                let mut type_id = property.type_id;
                if property.optional {
                    let undefined = self.intern_type(StaticType::Undefined);
                    type_id = self.intern_union([type_id, undefined]);
                }
                return Some(type_id);
            }
        }
        let views = self
            .receiver_member_views(receiver, member)
            .into_iter()
            .filter(|view| matches!(&view.contract, ClassMemberContract::Property(_)))
            .collect::<Vec<_>>();
        if views.is_empty() {
            return None;
        }
        let mut types = Vec::new();
        for view in &views {
            types.push(self.resolved_property_view_type(view)?);
        }
        let mut property_type = if types.len() == 1 {
            types[0]
        } else {
            self.intern_intersection(types)
        };
        if views.iter().all(|view| {
            matches!(
                &view.contract,
                ClassMemberContract::Property(property) if property.optional
            )
        }) {
            let undefined = self.intern_type(StaticType::Undefined);
            property_type = self.intern_union([property_type, undefined]);
        }
        Some(property_type)
    }

    pub(in crate::resolve) fn property_callee_type(
        &mut self,
        callee: &Expression,
    ) -> Option<(String, usize, Span)> {
        let (object, member, span) = member_access_callee(callee)?;
        let receiver = self.known_receiver(object)?;
        let type_id = self.receiver_property_type(&receiver, member)?;
        Some((
            format!("{}.{member}", receiver.display_name()),
            type_id,
            span,
        ))
    }

    pub(in crate::resolve) fn collect_static_type_property_names(
        &self,
        type_id: usize,
        names: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) {
        match self.types.get(type_id) {
            Some(StaticType::Intersection(members)) => {
                for member in members {
                    self.collect_static_type_property_names(*member, names, visited);
                }
            }
            Some(StaticType::Interface(name)) => {
                self.collect_interface_property_names(name, names, visited);
            }
            Some(StaticType::GenericInterface { name, .. }) => {
                self.collect_interface_property_names(name, names, visited);
            }
            Some(StaticType::Class(name)) => {
                self.collect_class_property_names(name, names, visited);
            }
            Some(StaticType::GenericClass { name, .. }) => {
                self.collect_class_property_names(name, names, visited);
            }
            _ => {}
        }
    }

    pub(in crate::resolve) fn collect_interface_property_names(
        &self,
        name: &str,
        names: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) {
        if !visited.insert(format!("interface:{name}")) {
            return;
        }
        let Some(contract) = self.interfaces.get(name) else {
            return;
        };
        names.extend(contract.properties.keys().cloned());
        for base in &contract.base_types {
            let Some(base_name) = self.canonical_type_node_name(base) else {
                continue;
            };
            self.collect_interface_property_names(&base_name, names, visited);
        }
    }

    pub(in crate::resolve) fn collect_class_property_names(
        &self,
        name: &str,
        names: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) {
        if !visited.insert(format!("class:{name}")) {
            return;
        }
        let Some(info) = self.classes.get(name) else {
            return;
        };
        names.extend(info.instance_properties.keys().cloned());
        for base in &info.bases {
            self.collect_class_property_names(base, names, visited);
        }
    }

    pub(in crate::resolve) fn report_intersection_member_conflicts(
        &mut self,
        type_id: usize,
        span: Span,
    ) {
        if !matches!(self.types.get(type_id), Some(StaticType::Intersection(_))) {
            return;
        }
        let report_key = (span.start, span.end, "intersection-member-conflict");
        if self.reported_expression_errors.contains(&report_key) {
            return;
        }
        let Some(receiver) = self.receiver_from_static_type(type_id) else {
            return;
        };
        let mut names = HashSet::new();
        self.collect_static_type_property_names(type_id, &mut names, &mut HashSet::new());
        for name in names {
            let views = self
                .receiver_member_views(&receiver, &name)
                .into_iter()
                .filter(|view| matches!(&view.contract, ClassMemberContract::Property(_)))
                .collect::<Vec<_>>();
            if views.len() < 2
                || views.iter().all(|view| {
                    matches!(
                        &view.contract,
                        ClassMemberContract::Property(property) if property.readonly
                    )
                })
            {
                continue;
            }
            let mut resolved = Vec::new();
            let mut unresolved = false;
            for view in &views {
                match self.resolved_property_view_type(view) {
                    Some(type_id) => resolved.push((view, type_id)),
                    None => unresolved = true,
                }
            }
            if unresolved {
                continue;
            }
            for left_index in 0..resolved.len() {
                for right_index in (left_index + 1)..resolved.len() {
                    let (left_view, left_type) = resolved[left_index];
                    let (right_view, right_type) = resolved[right_index];
                    let left_readonly = matches!(
                        &left_view.contract,
                        ClassMemberContract::Property(property) if property.readonly
                    );
                    let right_readonly = matches!(
                        &right_view.contract,
                        ClassMemberContract::Property(property) if property.readonly
                    );
                    let compatible = match (left_readonly, right_readonly) {
                        (true, true) => true,
                        (true, false) => self.static_types_compatible(left_type, right_type),
                        (false, true) => self.static_types_compatible(right_type, left_type),
                        (false, false) => {
                            self.static_types_compatible(left_type, right_type)
                                && self.static_types_compatible(right_type, left_type)
                        }
                    };
                    if compatible {
                        continue;
                    }
                    if !self.reported_expression_errors.insert(report_key) {
                        return;
                    }
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "intersection-member-conflict",
                        format!(
                            "mutable property `{name}` must have equivalent types across intersection members (`{}.{name}` is `{}`, `{}.{name}` is `{}`)",
                            left_view.owner,
                            self.display_static_type(left_type),
                            right_view.owner,
                            self.display_static_type(right_type)
                        ),
                    ));
                    return;
                }
            }
        }
    }

    pub(in crate::resolve) fn receiver_method_contract_groups(
        &mut self,
        receiver: &KnownReceiver,
        member: &str,
    ) -> Vec<Vec<CallableContractInstance>> {
        let mut groups = Vec::new();
        for named in &receiver.members {
            let views = if let Some(type_id) = named.type_id {
                self.member_views_for_static_type(
                    type_id,
                    member,
                    named.is_static,
                    &mut HashSet::new(),
                )
            } else {
                self.receiver_member_views(&KnownReceiver::named(named.clone()), member)
            };
            let mut group = Vec::new();
            for view in views {
                let ClassMemberContract::Method(methods) = view.contract else {
                    continue;
                };
                for mut contract in methods {
                    if let (Some(inferred), Some(&receiver)) = (
                        contract.inferred_return_type,
                        view.substitutions.get("this"),
                    ) {
                        let slot = self.intern_type(StaticType::This(None));
                        contract.inferred_return_type = Some(self.resolve_static_type_parameters(
                            inferred,
                            &HashMap::from([(slot, receiver)]),
                            &mut HashSet::new(),
                        ));
                    }
                    group.push(CallableContractInstance {
                        contract,
                        substitutions: view.substitutions.clone(),
                    });
                }
            }
            if !group.is_empty() {
                groups.push(group);
            }
        }
        groups
    }

    pub(in crate::resolve) fn receiver_method_contracts(
        &mut self,
        receiver: &KnownReceiver,
        member: &str,
    ) -> Vec<CallableContractInstance> {
        self.receiver_method_contract_groups(receiver, member)
            .into_iter()
            .flatten()
            .collect()
    }

    pub(in crate::resolve) fn receiver_method_static_type(
        &mut self,
        receiver: &KnownReceiver,
        member: &str,
    ) -> Option<usize> {
        let contracts = self.receiver_method_contracts(receiver, member);
        if contracts.is_empty() {
            return None;
        }
        let signatures = contracts
            .into_iter()
            .map(|instance| {
                self.static_function_signature_for_contract_with_substitutions(
                    &instance.contract,
                    &instance.substitutions,
                )
            })
            .collect();
        Some(self.intern_type(StaticType::Function { signatures }))
    }

    pub(in crate::resolve) fn receiver_method_call_return(
        &mut self,
        receiver: &KnownReceiver,
        member: &str,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        let groups = self.receiver_method_contract_groups(receiver, member);
        let mut returns = Vec::new();
        for group in groups {
            if let Some(return_type) = self.generic_call_return_instances(
                &group,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            ) {
                returns.push(return_type);
            }
        }
        match returns.as_slice() {
            [] => None,
            [only] => Some(*only),
            _ => Some(self.intern_intersection(returns)),
        }
    }
}
