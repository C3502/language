//! Resolver compatibility: function signature assignability.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn static_function_signature_assignable(
        &self,
        expected: &StaticFunctionSignature,
        actual: &StaticFunctionSignature,
    ) -> bool {
        if expected.is_construct != actual.is_construct {
            return false;
        }
        if expected.is_construct && expected.constructor_owner.is_none() {
            if let Some(owner) = actual.constructor_owner.as_deref() {
                if self.classes.get(owner).is_some_and(|info| {
                    info.is_abstract
                        || info.constructor_access.unwrap_or(MemberAccess::Public)
                            != MemberAccess::Public
                }) {
                    return false;
                }
            }
        }
        if actual.type_parameters.len() < expected.type_parameters.len() {
            return false;
        }
        let mut actual_to_expected = HashMap::new();
        let mut expected_to_actual = HashMap::new();
        for (expected_parameter, actual_parameter) in
            expected.type_parameters.iter().zip(&actual.type_parameters)
        {
            actual_to_expected.insert(actual_parameter.type_id, expected_parameter.type_id);
            expected_to_actual.insert(expected_parameter.type_id, actual_parameter.type_id);
        }
        for (expected_parameter, actual_parameter) in
            expected.type_parameters.iter().zip(&actual.type_parameters)
        {
            match (expected_parameter.constraint, actual_parameter.constraint) {
                (None, Some(_)) => return false,
                (Some(expected_constraint), Some(actual_constraint))
                    if !self.static_types_with_parameter_renaming_compatible(
                        actual_constraint,
                        expected_constraint,
                        &expected_to_actual,
                        &mut HashSet::new(),
                    ) =>
                {
                    return false;
                }
                _ => {}
            }
        }

        let expected_minimum = static_function_minimum_arity(expected);
        let actual_minimum = static_function_minimum_arity(actual);
        if actual_minimum > expected_minimum {
            return false;
        }

        let expected_maximum = static_function_maximum_arity(expected);
        let actual_maximum = static_function_maximum_arity(actual);
        match (expected_maximum, actual_maximum) {
            (Some(_), Some(_)) => {}
            (Some(_), None) => {}
            (None, Some(_)) => return false,
            _ => {}
        }

        for (index, expected_parameter) in expected.parameters.iter().enumerate() {
            let actual_parameter = actual.parameters.get(index).or_else(|| {
                actual
                    .parameters
                    .last()
                    .filter(|parameter| parameter.is_rest)
            });
            let Some(actual_parameter) = actual_parameter else {
                // A callback may ignore trailing parameters that the expected
                // signature provides, so fewer actual parameters is valid.
                continue;
            };
            if !self.static_types_with_parameter_renaming_compatible(
                actual_parameter.type_id,
                expected_parameter.type_id,
                &expected_to_actual,
                &mut HashSet::new(),
            ) {
                return false;
            }
        }

        matches!(
            self.types.get(expected.return_type),
            Some(StaticType::Void | StaticType::Undefined)
        ) || self.static_types_with_parameter_renaming_compatible(
            expected.return_type,
            actual.return_type,
            &actual_to_expected,
            &mut HashSet::new(),
        )
    }
}
