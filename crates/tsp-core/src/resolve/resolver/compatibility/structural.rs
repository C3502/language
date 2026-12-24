//! Resolver compatibility: structural compatibility.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn structural_types_compatible(
        &self,
        expected_id: usize,
        actual_id: usize,
    ) -> bool {
        let (
            Some(StaticType::Structural(expected_index)),
            Some(StaticType::Structural(actual_index)),
        ) = (self.types.get(expected_id), self.types.get(actual_id))
        else {
            return false;
        };
        let (Some(expected), Some(actual)) = (
            self.object_types.get(*expected_index),
            self.object_types.get(*actual_index),
        ) else {
            return false;
        };
        for (name, expected_property) in &expected.properties {
            let Some(actual_property) = actual
                .properties
                .iter()
                .find_map(|(actual_name, property)| (actual_name == name).then_some(property))
            else {
                if expected_property.optional {
                    continue;
                }
                return false;
            };
            if !expected_property.optional && actual_property.optional {
                return false;
            }
            if !expected_property.readonly && actual_property.readonly {
                return false;
            }
            if !self.static_types_compatible(expected_property.type_id, actual_property.type_id) {
                return false;
            }
        }
        for expected_signature in &expected.index_signatures {
            if !actual.index_signatures.iter().any(|actual_signature| {
                self.static_types_compatible(
                    expected_signature.parameter_type,
                    actual_signature.parameter_type,
                ) && self.static_types_compatible(
                    actual_signature.parameter_type,
                    expected_signature.parameter_type,
                ) && self.static_types_compatible(
                    expected_signature.value_type,
                    actual_signature.value_type,
                ) && (expected_signature.readonly || !actual_signature.readonly)
            }) {
                return false;
            }
        }
        true
    }

    pub(in crate::resolve) fn named_type_shape_substitutions(
        &self,
        name: &str,
        arguments: &[usize],
    ) -> HashMap<String, String> {
        let parameters = self
            .interfaces
            .get(name)
            .map(|contract| contract.type_parameters.clone())
            .or_else(|| {
                self.classes
                    .get(name)
                    .map(|info| info.type_parameters.clone())
            })
            .unwrap_or_default();
        parameters
            .iter()
            .zip(arguments)
            .map(|(parameter, argument)| {
                (
                    parameter.name.name.clone(),
                    self.static_type_shape_key(*argument),
                )
            })
            .collect()
    }

    pub(in crate::resolve) fn named_property_contract(
        &self,
        name: &str,
        member: &str,
    ) -> Option<&PropertyContract> {
        self.interfaces
            .get(name)
            .and_then(|contract| contract.properties.get(member))
            .or_else(|| {
                self.classes
                    .get(name)
                    .and_then(|info| info.instance_properties.get(member))
            })
    }

    pub(in crate::resolve) fn has_nonpublic_instance_member(
        &self,
        class_name: &str,
        member: &str,
    ) -> bool {
        self.find_member_with_position(class_name, member, false)
            .is_some_and(|(_, _, access)| !access.is_public())
    }

    pub(in crate::resolve) fn named_index_signature_contracts(
        &self,
        name: &str,
    ) -> Vec<IndexSignatureContract> {
        self.interfaces
            .get(name)
            .map(|contract| contract.index_signatures.clone())
            .or_else(|| {
                self.classes
                    .get(name)
                    .map(|info| info.index_signatures.clone())
            })
            .unwrap_or_default()
    }

    pub(in crate::resolve) fn named_type_satisfies_structural(
        &self,
        actual_name: &str,
        actual_arguments: &[usize],
        expected_id: usize,
    ) -> bool {
        let Some(StaticType::Structural(expected_index)) = self.types.get(expected_id) else {
            return false;
        };
        let Some(expected) = self.object_types.get(*expected_index) else {
            return false;
        };
        let substitutions = self.named_type_shape_substitutions(actual_name, actual_arguments);
        for (name, expected_property) in &expected.properties {
            if self.has_nonpublic_instance_member(actual_name, name) {
                return false;
            }
            let Some(actual_property) = self.named_property_contract(actual_name, name) else {
                if expected_property.optional {
                    continue;
                }
                return false;
            };
            if !expected_property.optional && actual_property.optional {
                return false;
            }
            if !expected_property.readonly && actual_property.readonly {
                return false;
            }
            let Some(type_node) = &actual_property.type_node else {
                return false;
            };
            if self.type_node_shape_key(type_node, &substitutions)
                != self.static_type_shape_key(expected_property.type_id)
            {
                return false;
            }
        }
        let actual_signatures = self.named_index_signature_contracts(actual_name);
        for expected_signature in &expected.index_signatures {
            let expected_parameter = self.static_type_shape_key(expected_signature.parameter_type);
            let expected_value = self.static_type_shape_key(expected_signature.value_type);
            if !actual_signatures.iter().any(|actual_signature| {
                self.type_node_shape_key(&actual_signature.parameter_type, &substitutions)
                    == expected_parameter
                    && self.type_node_shape_key(&actual_signature.type_node, &substitutions)
                        == expected_value
                    && (expected_signature.readonly || !actual_signature.readonly)
            }) {
                return false;
            }
        }
        true
    }

    pub(in crate::resolve) fn structural_satisfies_named(
        &self,
        expected_name: &str,
        expected_arguments: &[usize],
        actual_id: usize,
    ) -> bool {
        let Some(StaticType::Structural(actual_index)) = self.types.get(actual_id) else {
            return false;
        };
        let Some(actual) = self.object_types.get(*actual_index) else {
            return false;
        };
        if actual
            .properties
            .iter()
            .any(|(name, _)| self.has_nonpublic_instance_member(expected_name, name))
        {
            return false;
        }
        let substitutions = self.named_type_shape_substitutions(expected_name, expected_arguments);
        let expected_properties = self
            .interfaces
            .get(expected_name)
            .map(|contract| contract.properties.clone())
            .or_else(|| {
                self.classes
                    .get(expected_name)
                    .map(|info| info.instance_properties.clone())
            })
            .unwrap_or_default();
        for (name, expected_property) in &expected_properties {
            let Some(actual_property) = actual
                .properties
                .iter()
                .find_map(|(actual_name, property)| (actual_name == name).then_some(property))
            else {
                if expected_property.optional {
                    continue;
                }
                return false;
            };
            if !expected_property.optional && actual_property.optional {
                return false;
            }
            if !expected_property.readonly && actual_property.readonly {
                return false;
            }
            let Some(type_node) = &expected_property.type_node else {
                return false;
            };
            if self.type_node_shape_key(type_node, &substitutions)
                != self.static_type_shape_key(actual_property.type_id)
            {
                return false;
            }
        }
        let expected_signatures = self.named_index_signature_contracts(expected_name);
        for expected_signature in &expected_signatures {
            let expected_parameter =
                self.type_node_shape_key(&expected_signature.parameter_type, &substitutions);
            let expected_value =
                self.type_node_shape_key(&expected_signature.type_node, &substitutions);
            if !actual.index_signatures.iter().any(|actual_signature| {
                self.static_type_shape_key(actual_signature.parameter_type) == expected_parameter
                    && self.static_type_shape_key(actual_signature.value_type) == expected_value
                    && (expected_signature.readonly || !actual_signature.readonly)
            }) {
                return false;
            }
        }
        true
    }
}
