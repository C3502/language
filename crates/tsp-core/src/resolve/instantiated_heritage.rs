use super::*;

enum Member {
    Property {
        ty: usize,
        writable: bool,
    },
    Method {
        signature: FunctionSignature,
        result: usize,
    },
}

type HeritageError = (&'static str, String);

impl Resolver {
    /// Collect applications while expanding the annotation so aliases and defaults use
    /// the same bindings as ordinary type checking. Only follow inheritance edges for cycles.
    pub(super) fn check_heritage_application(&mut self, node: &TypeNode) {
        let Some(name) = self.canonical_type_node_name(node) else {
            return;
        };
        let has_generic_parents = self.interfaces.get(&name).is_some_and(|contract| {
            !contract.type_parameters.is_empty() && !contract.base_types.is_empty()
        });
        let has_generic_alias = self
            .lookup_type_alias(&name)
            .is_some_and(|alias| !alias.type_parameters.is_empty())
            && self.interfaces.values().any(|contract| {
                !contract.base_types.is_empty() && !contract.type_parameters.is_empty()
            });
        if !(has_generic_parents || has_generic_alias) {
            return;
        }
        let previous = self.heritage_instances.replace(Vec::new());
        self.static_type_for_annotation(node);
        let instances = self
            .heritage_instances
            .take()
            .expect("collecting heritage instances");
        self.heritage_instances = previous;
        let mut visited = HashMap::new();
        for id in instances {
            if let Err((code, message)) =
                self.check_instance_parents(id, &mut Vec::new(), &mut visited)
            {
                // A nested application is also visited by resolve_type_node at its own span.
                if !self.diagnostics.iter().any(|d| {
                    d.message == message
                        && (d.span.start <= node.span.start && node.span.end <= d.span.end
                            || node.span.start <= d.span.start && d.span.end <= node.span.end)
                }) {
                    self.diagnostics
                        .push(Diagnostic::error_with_code(node.span, code, message));
                }
            }
        }
    }

    fn check_instance_parents(
        &mut self,
        id: usize,
        path: &mut Vec<usize>,
        visited: &mut HashMap<usize, Vec<usize>>,
    ) -> Result<Vec<usize>, HeritageError> {
        let (name, args) = match &self.types[id] {
            StaticType::GenericInterface { name, arguments } => (name.clone(), arguments.clone()),
            StaticType::Interface(name) => (name.clone(), Vec::new()),
            _ => return Ok(Vec::new()),
        };
        if path.contains(&id) {
            return Err((
                "circular-inheritance",
                format!("circular inheritance involving `{name}`"),
            ));
        }
        if let Some(ancestors) = visited.get(&id) {
            return Ok(ancestors.clone());
        }
        let Some(contract) = self.interfaces.get(&name) else {
            return Ok(vec![id]);
        };
        if contract.base_types.is_empty() {
            return Ok(vec![id]);
        }
        if path.len() >= 128 {
            return Err((
                "type-computation-budget",
                format!("inheritance of `{name}` exceeded the instantiation budget"),
            ));
        }
        let bindings = contract
            .type_parameters
            .iter()
            .zip(args)
            .map(|(parameter, id)| (parameter.name.name.clone(), id))
            .collect();
        let mut parents = Vec::new();
        for node in contract.base_types.clone() {
            if self.expanded_intersection_constraints(&node).is_some() {
                continue;
            }
            let Some(parent) =
                self.static_type_for_annotation_inner(&node, &bindings, &mut HashSet::new())
            else {
                continue;
            };
            match &self.types[parent] {
                StaticType::Intersection(parts) => {
                    for part in parts {
                        if !parents.contains(part) {
                            parents.push(*part);
                        }
                    }
                }
                _ => parents.push(parent),
            }
        }
        let mut siblings = HashSet::new();
        let mut branches = Vec::new();
        path.push(id);
        for parent in parents {
            let parent_name = self.display_static_type(parent);
            match &self.types[parent] {
                StaticType::TypeParameter { .. } => continue,
                StaticType::Class(_) | StaticType::GenericClass { .. } => {
                    return Err((
                        "interface-extends-class",
                        format!("interface `{name}` cannot extend class `{parent_name}`"),
                    ));
                }
                StaticType::Interface(base) | StaticType::GenericInterface { name: base, .. }
                    if self.interfaces.get(base).is_none_or(|contract| {
                        contract.call_signatures.is_empty()
                            && contract.construct_signatures.is_empty()
                    }) => {}
                _ => {
                    return Err((
                        "invalid-heritage",
                        format!(
                        "parent `{parent_name}` of interface `{name}` must be an object interface"
                    ),
                    ))
                }
            }
            if !siblings.insert(parent) {
                return Err((
                    "duplicate-inherited-type",
                    format!("duplicate inherited type `{parent_name}` in `{name}`"),
                ));
            }
            branches.push(self.check_instance_parents(parent, path, visited)?);
        }
        path.pop();
        if branches.len() > 1 {
            self.check_parent_member_contracts(&name, &branches)?;
        }
        let mut ancestors = vec![id];
        for ancestor in branches.into_iter().flatten() {
            if !ancestors.contains(&ancestor) {
                ancestors.push(ancestor);
            }
        }
        visited.insert(id, ancestors.clone());
        Ok(ancestors)
    }

    fn check_parent_member_contracts(
        &mut self,
        owner: &str,
        branches: &[Vec<usize>],
    ) -> Result<(), HeritageError> {
        let mut inherited: HashMap<String, Vec<Member>> = HashMap::new();
        let mut seen = HashSet::new();
        for branch in branches {
            let mut additions = Vec::new();
            for &id in branch {
                if !seen.insert(id) {
                    continue;
                }
                let Some((contract, bindings)) = self.interface_contract_instance(&self.types[id])
                else {
                    continue;
                };
                for (name, property) in contract.properties {
                    if let Some(ty) = self.property_contract_static_type(&property, &bindings) {
                        additions.push((
                            name,
                            Member::Property {
                                ty,
                                writable: !property.readonly,
                            },
                        ));
                    }
                }
                let nodes = bindings
                    .iter()
                    .filter_map(|(name, id)| {
                        Some((name.clone(), self.type_node_for_static_type_argument(*id)?))
                    })
                    .collect();
                for (name, methods) in contract.methods {
                    let ClassMemberContract::Method(methods) = substitute_class_member_contract(
                        &ClassMemberContract::Method(methods),
                        &nodes,
                    ) else {
                        unreachable!()
                    };
                    for method in methods {
                        let Some(result) = method
                            .return_type
                            .as_ref()
                            .and_then(|node| self.static_type_for_annotation(node))
                            .or(method.inferred_return_type)
                        else {
                            continue;
                        };
                        let signature =
                            self.function_signature(&method.type_parameters, &method.parameters);
                        additions.push((name.clone(), Member::Method { signature, result }));
                    }
                }
            }
            for (name, member) in &additions {
                if inherited.get(name).is_some_and(|others| {
                    others.iter().any(|other| match (member, other) {
                        (
                            Member::Property {
                                ty: a,
                                writable: wa,
                            },
                            Member::Property {
                                ty: b,
                                writable: wb,
                            },
                        ) => {
                            !self.static_type_contains_parameter(*a, &mut HashSet::new())
                                && !self.static_type_contains_parameter(*b, &mut HashSet::new())
                                && (*wa && !self.static_types_compatible(*b, *a)
                                    || *wb && !self.static_types_compatible(*a, *b))
                        }
                        (
                            Member::Method {
                                signature: a,
                                result: ra,
                            },
                            Member::Method {
                                signature: b,
                                result: rb,
                            },
                        ) => a == b && self.intersection_conflicts(*ra, *rb),
                        _ => true,
                    })
                }) {
                    return Err(("inherited-member-conflict", format!("incompatible inherited contracts for member `{name}` in interface `{owner}`")));
                }
            }
            for (name, member) in additions {
                inherited.entry(name).or_default().push(member);
            }
        }
        Ok(())
    }
}
