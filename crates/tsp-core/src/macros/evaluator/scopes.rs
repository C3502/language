//! Macro evaluator: scope lookup, binding assignment and place resolution.

use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn new(
        world: &'a World,
        module: usize,
        invocation_module: usize,
        invocation_span: Span,
        state: &'b mut ExpansionState,
    ) -> Self {
        Self {
            world,
            module,
            invocation_module,
            type_parameters: HashSet::new(),
            scopes: vec![HashMap::new()],
            state,
            call_depth: 0,
            invocation_span,
            this_value: None,
            super_value: None,
        }
    }

    pub(in crate::macros) fn push_block_scope(&mut self, block: &BlockStatement) {
        self.scopes.push(
            declared_value_bindings(&block.statements)
                .into_iter()
                .map(|name| (name, MacroBinding::new(std::cell::RefCell::new(None))))
                .collect(),
        );
    }

    pub(in crate::macros) fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    pub(in crate::macros) fn bind(&mut self, name: String, value: MacroValue) {
        if let Some(scope) = self.scopes.last_mut() {
            if let Some(slot) = scope.get(&name) {
                *slot.borrow_mut() = Some(value);
                return;
            }
            scope.insert(
                name,
                MacroBinding::new(std::cell::RefCell::new(Some(value))),
            );
        }
    }

    pub(in crate::macros) fn lookup(&self, name: &str) -> Option<Option<MacroValue>> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .map(|slot| slot.borrow().clone())
    }

    pub(in crate::macros) fn assign(&mut self, name: &str, value: MacroValue) -> MacroResult<()> {
        for scope in self.scopes.iter().rev() {
            if let Some(slot) = scope.get(name) {
                *slot.borrow_mut() = Some(value);
                return Ok(());
            }
        }
        Err(MacroError::new(
            Span::empty(0),
            "macro-execution",
            format!("cannot assign to unknown macro binding `{name}`"),
        ))
    }

    pub(in crate::macros) fn resolve_place<'e>(
        &mut self,
        target: &'e Expression,
    ) -> MacroResult<MacroPlace<'e>> {
        match &target.kind {
            ExpressionKind::Parenthesized(inner) => self.resolve_place(inner),
            ExpressionKind::Identifier(id) => Ok(MacroPlace::Binding(id)),
            ExpressionKind::This => Ok(MacroPlace::This),
            ExpressionKind::Member {
                object,
                property,
                optional: false,
            } => {
                let parent = self.resolve_place(object)?;
                Ok(MacroPlace::Property {
                    parent: Box::new(parent),
                    property: property.name.clone(),
                })
            }
            ExpressionKind::Index {
                object,
                index,
                optional: false,
            } => {
                let object = self.evaluate_expression(object)?;
                let index = macro_array_index(&self.evaluate_expression(index)?, target.span)?;
                match object {
                    MacroValue::Array(array) => Ok(MacroPlace::Element(array, index)),
                    other => Err(MacroError::new(
                        target.span,
                        "macro-execution",
                        format!("{} cannot be assigned by index", other.type_description()),
                    )),
                }
            }
            _ => Err(MacroError::new(
                target.span,
                "macro-unsupported",
                "macros can only assign to local identifiers and array indices",
            )),
        }
    }

    pub(in crate::macros) fn read_place_value(
        &mut self,
        place: &MacroPlace<'_>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        match place {
            MacroPlace::Binding(id) => match self.lookup(&id.name) {
                Some(Some(value)) => Ok(value),
                Some(None) => Err(MacroError::new(
                    id.span,
                    "macro-execution",
                    format!("macro binding `{}` is uninitialized", id.name),
                )),
                None => Err(MacroError::new(
                    id.span,
                    "macro-execution",
                    format!("unknown macro value `{}`", id.name),
                )),
            },
            MacroPlace::Element(array, index) => {
                array.snapshot().get(*index).cloned().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        format!("macro array index {index} is out of bounds"),
                    )
                })
            }
            MacroPlace::Property { parent, property } => {
                let object = self.read_place_value(parent, span)?;
                self.read_member(span, object, property)
            }
            MacroPlace::This => self.this_value.clone().ok_or_else(|| {
                MacroError::new(
                    span,
                    "macro-execution",
                    "`this` is not available outside a class method or constructor",
                )
            }),
        }
    }

    pub(in crate::macros) fn write_place(
        &mut self,
        place: MacroPlace<'_>,
        value: MacroValue,
        span: Span,
    ) -> MacroResult<()> {
        match place {
            MacroPlace::Binding(id) => self.assign(&id.name, value),
            MacroPlace::Element(array, index) => self
                .state
                .array_writes
                .set(&array, index, value)
                .map_err(|message| MacroError::new(span, "macro-execution", message)),
            MacroPlace::Property { parent, property } => {
                let object = self.read_place_value(&parent, span)?;
                let updated = write_member_property(span, object, &property, value)?;
                self.write_place(*parent, updated, span)
            }
            MacroPlace::This => Ok(()),
        }
    }

    pub(in crate::macros) fn bind_macro_parameters(
        &mut self,
        definition_module: usize,
        declaration: &MacroDeclaration,
        annotation: &Annotation,
        target: MacroValue,
    ) -> MacroResult<()> {
        let mut values = vec![target];
        for (index, argument) in annotation.arguments.iter().enumerate() {
            let parameter = declaration.parameters.get(index + 1);
            let node_syntax = parameter
                .and_then(|parameter| parameter.type_node.as_ref())
                .is_some_and(|type_node| {
                    self.parameter_accepts_node_syntax(definition_module, type_node)
                });
            let array_param = parameter
                .and_then(|parameter| parameter.type_node.as_ref())
                .is_some_and(|type_node| {
                    parameter_accepts_node_array_syntax(self.world, definition_module, type_node)
                });
            values.extend(self.annotation_argument_values(argument, node_syntax, array_param)?);
        }
        self.module = definition_module;
        self.bind_parameters(
            &declaration.parameters,
            &declaration.type_parameters,
            values,
            annotation.span,
            true,
        )
    }

    pub(in crate::macros) fn parameter_accepts_node_syntax(
        &self,
        module: usize,
        type_node: &TypeNode,
    ) -> bool {
        parameter_accepts_node_syntax(self.world, module, type_node)
    }
}
