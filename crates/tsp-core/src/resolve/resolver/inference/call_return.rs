//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn callable_accepts_argument_count(
        contract: &CallableContract,
        count: usize,
    ) -> bool {
        let minimum = required_callable_parameter_count(contract);
        let maximum = if contract
            .parameters
            .last()
            .is_some_and(|parameter| parameter.is_rest)
        {
            usize::MAX
        } else {
            contract.parameters.len()
        };
        count >= minimum && count <= maximum
    }

    pub(in crate::resolve) fn class_type_substitutions(
        &self,
        class_name: &str,
        arguments: &[usize],
    ) -> HashMap<String, usize> {
        let mut substitutions = HashMap::new();
        let Some(info) = self.classes.get(class_name) else {
            return substitutions;
        };
        for (parameter, argument) in info.type_parameters.iter().zip(arguments) {
            substitutions.insert(parameter.name.name.clone(), *argument);
        }
        substitutions
    }

    pub(in crate::resolve) fn generic_call_return(
        &mut self,
        contracts: &[CallableContract],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        base_substitutions: &HashMap<String, usize>,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        let contracts = contracts
            .iter()
            .cloned()
            .map(|contract| CallableContractInstance {
                contract,
                substitutions: base_substitutions.clone(),
            })
            .collect::<Vec<_>>();
        self.generic_call_return_instances(
            &contracts,
            type_arguments,
            arguments,
            trailing_closure,
            contextual_return_type,
        )
    }

    pub(in crate::resolve) fn generic_call_return_instances(
        &mut self,
        contracts: &[CallableContractInstance],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        let expanded_arguments = self.expanded_argument_types(arguments);
        let argument_count = expanded_arguments
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure);
        let mut candidates = Vec::new();
        for (index, instance) in contracts.iter().enumerate() {
            let contract = &instance.contract;
            if !Self::callable_accepts_argument_count(contract, argument_count) {
                continue;
            }
            let Ok(substitutions) = self.call_substitutions_with_context(
                contract,
                type_arguments,
                arguments,
                &instance.substitutions,
                contextual_return_type,
                true,
            ) else {
                continue;
            };
            let Some(mut return_type) = contract.inferred_return_type.or_else(|| {
                contract.return_type.as_ref().and_then(|return_type| {
                    if type_node_has_unresolved_parameter(
                        return_type,
                        &contract.type_parameters,
                        &substitutions,
                    ) {
                        return None;
                    }
                    self.static_type_for_annotation_inner(
                        return_type,
                        &substitutions,
                        &mut HashSet::new(),
                    )
                })
            }) else {
                continue;
            };
            if contract.is_std_parse_ast && !trailing_closure {
                if let Some(concrete) = self.parse_ast_category_return(arguments) {
                    return_type = concrete;
                }
            }
            if contract.is_async
                && !matches!(
                    self.types.get(return_type),
                    Some(StaticType::Promise { .. })
                )
            {
                let error = self.intern_type(StaticType::Never);
                return_type = self.intern_type(StaticType::Promise {
                    value: return_type,
                    error,
                });
            }
            candidates.push((index, substitutions, return_type));
        }
        if candidates.is_empty() {
            return None;
        }
        let best = candidates
            .iter()
            .filter(|(candidate_index, candidate_substitutions, _)| {
                !candidates
                    .iter()
                    .any(|(other_index, other_substitutions, _)| {
                        other_index != candidate_index
                            && self.contract_more_specific(
                                &contracts[*other_index].contract,
                                other_substitutions,
                                &contracts[*candidate_index].contract,
                                candidate_substitutions,
                            )
                    })
            })
            .collect::<Vec<_>>();
        if best.len() != 1 {
            return None;
        }
        Some(best[0].2)
    }

    pub(in crate::resolve) fn parse_ast_category_return(
        &mut self,
        arguments: &[CallArgument],
    ) -> Option<usize> {
        let [CallArgument::Expression(_), CallArgument::Expression(category)] = arguments else {
            return None;
        };
        let category = self.static_type_for_expression(category)?;
        let StaticType::Literal(StaticLiteral::String(name)) = self.types.get(category)?.clone()
        else {
            return None;
        };
        self.std_ast_node_type(&name)
    }

    pub(in crate::resolve) fn std_ast_node_type(&mut self, name: &str) -> Option<usize> {
        if !stdlib::is_ast_node_type_name(name) {
            return None;
        }
        let module = crate::project::standard_declaration_module("std/ast")?;
        let ty = module.exports.get(name)?.ty.as_ref()?;
        self.linked_type_static_type(ty, &module)
    }

    pub(in crate::resolve) fn static_function_call_return(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        let type_id = self.static_type_for_expression(callee)?;
        let signatures = match self.types.get(type_id).cloned() {
            Some(StaticType::Function { signatures }) => signatures,
            Some(StaticType::Interface(_) | StaticType::GenericInterface { .. }) => {
                self.interface_function_signatures(type_id)?
            }
            _ => return None,
        };
        self.static_signatures_call_return(
            &signatures,
            type_arguments,
            arguments,
            trailing_closure,
            contextual_return_type,
        )
    }

    pub(in crate::resolve) fn callable_static_type_call_return(
        &mut self,
        type_id: usize,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        match self.types.get(type_id).cloned()? {
            StaticType::Function { signatures } => self.static_signatures_call_return(
                &signatures,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            ),
            StaticType::Interface(_) | StaticType::GenericInterface { .. } => self
                .interface_call_return_type(
                    type_id,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                    contextual_return_type,
                ),
            StaticType::Intersection(_) => self.intersection_call_return_type(
                type_id,
                type_arguments,
                arguments,
                trailing_closure.is_some(),
                contextual_return_type,
            ),
            _ => None,
        }
    }

    pub(in crate::resolve) fn static_signatures_call_return(
        &mut self,
        signatures: &[StaticFunctionSignature],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        let actuals = self.static_call_arguments(arguments, trailing_closure)?;
        let (signature, substitutions) = self
            .match_static_call(signatures, type_arguments, &actuals, contextual_return_type)
            .ok()?;
        Some(self.resolve_static_type_parameters(
            signature.return_type,
            &substitutions,
            &mut HashSet::new(),
        ))
    }
}
