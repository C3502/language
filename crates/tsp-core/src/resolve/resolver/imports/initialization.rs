//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn initialization_error_type_nodes(
        &mut self,
        type_id: usize,
        module: Option<&LinkedModule>,
    ) -> Vec<TypeNode> {
        let mut nodes = Vec::new();
        self.collect_initialization_error_type_nodes(type_id, module, &mut nodes);
        nodes
    }

    pub(in crate::resolve) fn collect_initialization_error_type_nodes(
        &mut self,
        type_id: usize,
        module: Option<&LinkedModule>,
        nodes: &mut Vec<TypeNode>,
    ) {
        match self.types.get(type_id).cloned() {
            Some(StaticType::Union(members)) => {
                for member in members {
                    self.collect_initialization_error_type_nodes(member, module, nodes);
                }
            }
            Some(StaticType::Unknown | StaticType::Never) | None => {}
            Some(static_type) => {
                if let Some(node) = self.initialization_error_type_node(static_type, module) {
                    if !nodes.contains(&node) {
                        nodes.push(node);
                    }
                }
            }
        }
    }

    pub(in crate::resolve) fn initialization_error_type_node(
        &mut self,
        static_type: StaticType,
        module: Option<&LinkedModule>,
    ) -> Option<TypeNode> {
        let name = |name: String, arguments: Vec<TypeNode>| TypeNode {
            span: Span::empty(0),
            kind: TypeNodeKind::Named {
                name: Identifier::new(Span::empty(0), name),
                arguments,
            },
        };
        Some(match static_type {
            StaticType::Unknown | StaticType::Never => return None,
            StaticType::TypeParameter { .. } | StaticType::This(_) => return None,
            StaticType::Structural(_) => return None,
            StaticType::Void => name("void".to_owned(), Vec::new()),
            StaticType::Object => name(core_std_origin("Object"), Vec::new()),
            StaticType::Boolean => name(core_std_origin("Boolean"), Vec::new()),
            StaticType::Int => name(core_std_origin("Int"), Vec::new()),
            StaticType::String => name(core_std_origin("String"), Vec::new()),
            StaticType::Float => name(core_std_origin("Float"), Vec::new()),
            StaticType::Symbol => name(core_std_origin("Symbol"), Vec::new()),
            StaticType::Null => name("null".to_owned(), Vec::new()),
            StaticType::Undefined => name("undefined".to_owned(), Vec::new()),
            StaticType::Class(type_name) | StaticType::Interface(type_name) => name(
                self.canonical_initialization_error_type_name(&type_name, module),
                Vec::new(),
            ),
            StaticType::Enum(type_name) => name(
                self.canonical_initialization_error_type_name(&type_name, module),
                Vec::new(),
            ),
            StaticType::EnumMember { enum_name, .. } => name(
                self.canonical_initialization_error_type_name(&enum_name, module),
                Vec::new(),
            ),
            StaticType::GenericClass {
                name: type_name,
                arguments,
            }
            | StaticType::GenericInterface {
                name: type_name,
                arguments,
            }
            | StaticType::GenericEnum {
                name: type_name,
                arguments,
            } => {
                let arguments = arguments
                    .into_iter()
                    .map(|argument| self.initialization_error_type_node_for_id(argument, module))
                    .collect::<Option<Vec<_>>>()?;
                name(
                    self.canonical_initialization_error_type_name(&type_name, module),
                    arguments,
                )
            }
            StaticType::Array(element) => name(
                "Array".to_owned(),
                vec![self.initialization_error_type_node_for_id(element, module)?],
            ),
            StaticType::ReadonlyArray(element) => name(
                "ReadonlyArray".to_owned(),
                vec![self.initialization_error_type_node_for_id(element, module)?],
            ),
            StaticType::Tuple(elements) => TypeNode {
                span: Span::empty(0),
                kind: TypeNodeKind::Tuple(
                    elements
                        .into_iter()
                        .map(|element| self.initialization_error_type_node_for_id(element, module))
                        .collect::<Option<Vec<_>>>()?,
                ),
            },
            StaticType::ReadonlyTuple(elements) => TypeNode {
                span: Span::empty(0),
                kind: TypeNodeKind::Readonly(Box::new(TypeNode {
                    span: Span::empty(0),
                    kind: TypeNodeKind::Tuple(
                        elements
                            .into_iter()
                            .map(|element| {
                                self.initialization_error_type_node_for_id(element, module)
                            })
                            .collect::<Option<Vec<_>>>()?,
                    ),
                })),
            },
            StaticType::Literal(literal) => TypeNode {
                span: Span::empty(0),
                kind: TypeNodeKind::Literal(match literal {
                    StaticLiteral::String(value) => TypeLiteral::String(StringLiteral {
                        span: Span::empty(0),
                        value,
                    }),
                    StaticLiteral::Int(value) => TypeLiteral::Int(value),
                    StaticLiteral::Float(value) => TypeLiteral::Float(value),
                    StaticLiteral::Boolean(value) => TypeLiteral::Boolean(value),
                }),
            },
            StaticType::Namespace(_)
            | StaticType::Function { .. }
            | StaticType::Promise { .. }
            | StaticType::Intersection(_)
            | StaticType::Union(_) => return None,
        })
    }

    pub(in crate::resolve) fn initialization_error_type_node_for_id(
        &mut self,
        type_id: usize,
        module: Option<&LinkedModule>,
    ) -> Option<TypeNode> {
        let members = match self.types.get(type_id).cloned() {
            Some(StaticType::Union(members)) => members,
            Some(StaticType::Unknown | StaticType::Never) | None => return None,
            Some(static_type) => return self.initialization_error_type_node(static_type, module),
        };
        let mut nodes = members
            .into_iter()
            .filter_map(|member| self.initialization_error_type_node_for_id(member, module))
            .collect::<Vec<_>>();
        let first = nodes.pop()?;
        Some(nodes.into_iter().fold(first, |left, right| TypeNode {
            span: Span::empty(0),
            kind: TypeNodeKind::Named {
                name: Identifier::new(Span::empty(0), "Union"),
                arguments: vec![left, right],
            },
        }))
    }

    pub(in crate::resolve) fn canonical_initialization_error_type_name(
        &self,
        name: &str,
        module: Option<&LinkedModule>,
    ) -> String {
        if name.contains("::")
            || stdlib::LANGUAGE_TYPES.contains(&name)
            || stdlib::export_by_name(name).is_some()
        {
            return name.to_owned();
        }
        let Some(module) = module else {
            return name.to_owned();
        };
        linked_export_type_canonical(module, name)
            .unwrap_or_else(|| format!("{}::{name}", module.path.display()))
    }
}
