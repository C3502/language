//! Resolver call-checking: conditional functions and callable contracts.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn conditional_function_name(&self, name: &str) -> String {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.namespace_block.as_ref())
            .map_or_else(
                || name.to_owned(),
                |block| format!("{}.{name}", display_namespace_path(&block.path)),
            )
    }

    pub(in crate::resolve) fn conditional_function_unavailable(&self, name: &str) -> bool {
        self.unavailable_functions
            .contains(&self.conditional_function_name(name))
    }

    pub(in crate::resolve) fn report_conditional_function_unavailable(
        &mut self,
        span: Span,
        name: &str,
    ) {
        let name = self.conditional_function_name(name);
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "conditional-implementation-unavailable",
            format!(
                "no conditional implementation of `{name}` is available for target `{}`",
                self.target
            ),
        ));
    }

    pub(in crate::resolve) fn lookup_function_contracts(
        &mut self,
        name: &str,
    ) -> Option<Vec<CallableContract>> {
        let scope = self.value_binding_scope(name)?;
        let (name, _) = self.quote_lookup_scope(name);
        if let Some((_, _, member)) = self.scope_namespace_member(scope, name) {
            if let Some(NamespaceValueDeclaration::Function(contracts)) = &member.declaration {
                let contracts = contracts.clone();
                return Some(self.bind_namespace_callable_contracts(contracts));
            }
        }
        scope.function_contracts.get(name).cloned()
    }

    pub(in crate::resolve) fn callable_contracts_for_callee(
        &mut self,
        callee: &Expression,
        is_new: bool,
    ) -> Option<Vec<CallableContractInstance>> {
        if let Some(identifier) = direct_identifier(callee) {
            if let Some(class_name) = self.value_class_name(&identifier.name) {
                if let Some(info) = self.classes.get(&class_name) {
                    if !info.constructors.is_empty() {
                        return Some(
                            info.constructors
                                .iter()
                                .cloned()
                                .map(|contract| CallableContractInstance {
                                    contract,
                                    substitutions: HashMap::new(),
                                })
                                .collect(),
                        );
                    }
                }
            }
            if !is_new {
                return self
                    .lookup_function_contracts(&identifier.name)
                    .map(|contracts| {
                        contracts
                            .into_iter()
                            .map(|contract| CallableContractInstance {
                                contract,
                                substitutions: HashMap::new(),
                            })
                            .collect()
                    });
            }
            return None;
        }

        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return None;
        };
        let receiver = self.known_receiver(object)?;
        let contracts = self.receiver_method_contracts(&receiver, &property.name);
        (!contracts.is_empty()).then_some(contracts)
    }
}
