//! Resolver import predeclaration.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn predeclare_statement_binding(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => self.predeclare_import(import),
            StatementKind::Function(function) => self.declare_function(function),
            StatementKind::Macro(declaration) => {
                self.declare(&declaration.name, BindingKind::Macro, true);
            }
            StatementKind::Namespace(namespace) => {
                if let Some(segment) = namespace.name.segments.first() {
                    if let Some(binding) = self.namespace_declarations.get(&namespace.span) {
                        self.scopes
                            .last_mut()
                            .expect("scope exists")
                            .namespace_roots
                            .insert(segment.name.clone(), binding.root.clone());
                    }
                    self.declare_type_name(segment, TypeBindingKind::Namespace, None);
                    let mergeable = self.current_scope_contains(&segment.name)
                        && self
                            .scopes
                            .last()
                            .and_then(|scope| scope.values.get(&segment.name))
                            .is_some_and(|binding| {
                                value_declarations_merge(binding.kind, BindingKind::Namespace)
                            });
                    if !mergeable || self.lookup(&segment.name).is_none() {
                        self.declare(segment, BindingKind::Namespace, true);
                    }
                }
            }
            StatementKind::Class(class) if !class.name.name.is_empty() => {
                let canonical = self.declaration_canonical_name(&class.name.name);
                self.register_class(
                    &canonical,
                    self.descriptor_callable(&canonical, class.span),
                    class.is_abstract,
                    class.extends.as_ref(),
                    &class.type_parameters,
                    &class.implements,
                    &class.members,
                );
                self.declare(&class.name, BindingKind::Class, false);
                self.mark_binding_constructible(&class.name.name);
                self.declare_type_name(
                    &class.name,
                    TypeBindingKind::Class,
                    Some(type_parameter_arity(&class.type_parameters)),
                );
                self.set_type_binding_canonical(&class.name.name, Some(canonical.clone()));
                self.record_generic_type_parameters(&class.name.name, &class.type_parameters);
            }
            StatementKind::Interface(interface) => {
                let canonical = self.declaration_canonical_name(&interface.name.name);
                let mut registered = interface.clone();
                registered.name.name = canonical.clone();
                self.register_interface(&registered);
                self.declare_type_name(
                    &interface.name,
                    TypeBindingKind::Interface,
                    Some(type_parameter_arity(&interface.type_parameters)),
                );
                self.set_type_binding_canonical(&interface.name.name, Some(canonical.clone()));
                self.record_generic_type_parameters(
                    &interface.name.name,
                    &interface.type_parameters,
                );
            }
            StatementKind::Enum(enum_declaration) => {
                let canonical = self.declaration_canonical_name(&enum_declaration.name.name);
                let mut registered = enum_declaration.clone();
                registered.name.name = canonical.clone();
                let category = self.enum_category(enum_declaration, None);
                self.register_enum(&registered, category);
                if category.has_value() {
                    self.declare(&enum_declaration.name, BindingKind::Enum, false);
                }
                self.declare_type_name(
                    &enum_declaration.name,
                    TypeBindingKind::Enum,
                    Some(type_parameter_arity(&enum_declaration.type_parameters)),
                );
                self.set_type_binding_canonical(
                    &enum_declaration.name.name,
                    Some(canonical.clone()),
                );
                self.record_generic_type_parameters(
                    &enum_declaration.name.name,
                    &enum_declaration.type_parameters,
                );
            }
            StatementKind::TypeAlias(type_alias) => {
                let canonical = self.declaration_canonical_name(&type_alias.name.name);
                let declared = self.declare_type_name(
                    &type_alias.name,
                    TypeBindingKind::TypeAlias,
                    Some(type_parameter_arity(&type_alias.type_parameters)),
                );
                self.set_type_binding_canonical(&type_alias.name.name, Some(canonical.clone()));
                if declared {
                    self.record_type_alias(type_alias);
                    self.record_generic_type_parameters(
                        &type_alias.name.name,
                        &type_alias.type_parameters,
                    );
                }
            }
            StatementKind::Variable(variable) => self.predeclare_variable(variable),
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.declare(&declaration.name, BindingKind::Const, false);
                }
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.predeclare_statement_binding(inner);
                }
                _ => {}
            },
            StatementKind::Annotation(annotation) => {
                let canonical = self.declaration_canonical_name(&annotation.name.name);
                self.register_annotation_properties(&canonical, annotation, None);
                self.declare_type_name(
                    &annotation.name,
                    TypeBindingKind::Annotation,
                    Some(TypeArity {
                        required: 0,
                        total: 0,
                    }),
                );
                self.set_type_binding_canonical(&annotation.name.name, Some(canonical));
            }
            _ => {}
        }
    }
}
