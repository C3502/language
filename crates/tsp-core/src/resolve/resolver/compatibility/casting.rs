//! Resolver compatibility: castability and display.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn expand_cast_domain(&mut self, type_id: usize) -> usize {
        if let Some(StaticType::Union(members)) = self.types.get(type_id).cloned() {
            let expanded = members
                .into_iter()
                .map(|member| self.expand_cast_domain(member))
                .collect::<Vec<_>>();
            return self.intern_union(expanded);
        }
        type_id
    }

    pub(in crate::resolve) fn static_types_castable(
        &mut self,
        target_id: usize,
        source_id: usize,
    ) -> bool {
        if self.static_types_compatible(target_id, source_id) {
            return true;
        }
        let (Some(target), Some(source)) = (
            self.types.get(target_id).cloned(),
            self.types.get(source_id).cloned(),
        ) else {
            return true;
        };
        if matches!(target, StaticType::Never) {
            return false;
        }
        if self.static_types_compatible(source_id, target_id) {
            return true;
        }
        match (target, source) {
            (StaticType::Union(targets), _) => targets
                .iter()
                .any(|target| self.static_types_castable(*target, source_id)),
            (_, StaticType::Union(sources)) => sources
                .iter()
                .any(|source| self.static_types_castable(target_id, *source)),
            (StaticType::Intersection(targets), _) => targets
                .iter()
                .all(|target| self.static_types_castable(*target, source_id)),
            (_, StaticType::Intersection(sources)) => sources
                .iter()
                .all(|source| self.static_types_castable(target_id, *source)),
            (_, StaticType::Unknown) => true,
            (
                StaticType::Class(_)
                | StaticType::GenericClass { .. }
                | StaticType::Interface(_)
                | StaticType::GenericInterface { .. },
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
            )
            | (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Class(_) | StaticType::GenericClass { .. },
            ) => !self.intersection_conflicts(target_id, source_id),
            (
                StaticType::Tuple(targets) | StaticType::ReadonlyTuple(targets),
                StaticType::Array(source) | StaticType::ReadonlyArray(source),
            ) if !matches!(self.types.get(source), Some(StaticType::Never)) => targets
                .iter()
                .all(|target| self.static_types_castable(*target, source)),
            _ => false,
        }
    }

    pub(in crate::resolve) fn display_static_type(&self, type_id: usize) -> String {
        self.format_static_type(type_id, false)
    }

    pub(in crate::resolve) fn format_static_type(
        &self,
        type_id: usize,
        for_editor: bool,
    ) -> String {
        let Some(static_type) = self.types.get(type_id) else {
            return "<unknown>".to_owned();
        };
        let display = |id| self.format_static_type(id, for_editor);
        let display_name = |name: &str| {
            if for_editor {
                if let Some(export) = std_export_for_canonical(name) {
                    return export.name.to_owned();
                }
                if let (Some(imports), Some((file, qualified))) =
                    (&self.linked_imports, name.rsplit_once("::"))
                {
                    if let Some(local) = imports
                        .named
                        .iter()
                        .filter_map(|(local, import)| {
                            (import.export.ty.as_ref().and_then(LinkedType::canonical)
                                == Some(name))
                            .then_some(local)
                        })
                        .min()
                    {
                        return local.clone();
                    }
                    let origin = Path::new(file);
                    if origin == imports.current {
                        return display_namespace_path(qualified);
                    }
                    let specifier = imports
                        .current
                        .parent()
                        .and_then(|root| origin.strip_prefix(root).ok())
                        .map_or_else(
                            || file.to_owned(),
                            |relative| format!("./{}", relative.display()),
                        );
                    let specifier = specifier.replace(std::path::MAIN_SEPARATOR, "/");
                    return format!(
                        "import({specifier:?}).{}",
                        display_namespace_path(qualified)
                    );
                }
            }
            display_namespace_path(name)
        };
        match static_type {
            StaticType::Unknown => "unknown".to_owned(),
            StaticType::This(_) => "this".to_owned(),
            StaticType::TypeParameter { name, .. } => name.clone(),
            StaticType::Never => "never".to_owned(),
            StaticType::Void => "void".to_owned(),
            StaticType::Object => "Object".to_owned(),
            StaticType::Namespace(path) => format!("typeof {}", display_namespace_path(path)),
            StaticType::Function { signatures } => signatures
                .iter()
                .map(|signature| {
                    format!(
                        "({}) => {}",
                        signature
                            .parameters
                            .iter()
                            .map(|parameter| format!(
                                "{}{}",
                                if parameter.is_rest { "..." } else { "" },
                                display(parameter.type_id)
                            ))
                            .collect::<Vec<_>>()
                            .join(", "),
                        display(signature.return_type)
                    )
                })
                .collect::<Vec<_>>()
                .join(" | "),
            StaticType::Tuple(elements) => format!(
                "[{}]",
                elements
                    .iter()
                    .map(|element| display(*element))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            StaticType::ReadonlyTuple(elements) => format!(
                "readonly [{}]",
                elements
                    .iter()
                    .map(|element| display(*element))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            StaticType::Array(element) => {
                format!("Array<{}>", display(*element))
            }
            StaticType::ReadonlyArray(element) => {
                format!("ReadonlyArray<{}>", display(*element))
            }
            StaticType::Promise { value, error } => {
                format!("Promise<{}, {}>", display(*value), display(*error))
            }
            StaticType::Class(name) | StaticType::Enum(name) | StaticType::Interface(name) => {
                display_name(name)
            }
            StaticType::EnumMember { enum_name, member } => {
                format!("{}.{}", display_name(enum_name), member)
            }
            StaticType::GenericEnum { name, arguments }
            | StaticType::GenericClass { name, arguments }
            | StaticType::GenericInterface { name, arguments } => format!(
                "{}<{}>",
                display_name(name),
                arguments
                    .iter()
                    .map(|argument| display(*argument))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            StaticType::Structural(object_index) => {
                let Some(object) = self.object_types.get(*object_index) else {
                    return "{ ? }".to_owned();
                };
                let mut members = object
                    .properties
                    .iter()
                    .map(|(name, property)| {
                        format!(
                            "{}{}: {}",
                            if property.readonly { "readonly " } else { "" },
                            name,
                            display(property.type_id)
                        )
                    })
                    .collect::<Vec<_>>();
                members.extend(object.index_signatures.iter().map(|signature| {
                    format!(
                        "{}[{}]: {}",
                        if signature.readonly { "readonly " } else { "" },
                        display(signature.parameter_type),
                        display(signature.value_type)
                    )
                }));
                format!("{{ {} }}", members.join("; "))
            }
            StaticType::Union(members) | StaticType::Intersection(members) => {
                let union = matches!(static_type, StaticType::Union(_));
                members
                    .iter()
                    .map(|member| display(*member))
                    .collect::<Vec<_>>()
                    .join(if union { " | " } else { " & " })
            }
            StaticType::Boolean => "Boolean".to_owned(),
            StaticType::Int => "Int".to_owned(),
            StaticType::String => "String".to_owned(),
            StaticType::Float => "Float".to_owned(),
            StaticType::Symbol => "Symbol".to_owned(),
            StaticType::Null => "null".to_owned(),
            StaticType::Undefined => "undefined".to_owned(),
            StaticType::Literal(StaticLiteral::Int(value)) => value.clone(),
            StaticType::Literal(StaticLiteral::String(value)) => format!("{value:?}"),
            StaticType::Literal(StaticLiteral::Boolean(value)) => value.to_string(),
            StaticType::Literal(StaticLiteral::Float(value)) => value.clone(),
        }
    }
}
