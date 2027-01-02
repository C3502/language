//! `FunctionDeclaration`: optional name, generic parameters, signature and body.

use super::super::core::{FunctionIdentifier, NodeState};
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::declaration::{render_type_parameters, DeclarationFlags};
use super::identifier::IdentifierChild;
use super::parameter::{parameter_list, parameter_list_value, ParameterChild};
use super::statement::{
    optional_block, optional_identifier, type_parameter_list, type_parameter_list_value,
    BlockChild, TypeParameterChild,
};
use super::type_node::{
    children_value, optional_type, render_with_effects, required_bool, type_list, TypeChild,
};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct FunctionDeclarationData {
    identifier: Option<IdentifierChild>,
    type_parameters: Vec<TypeParameterChild>,
    parameters: Vec<ParameterChild>,
    return_type: Option<TypeChild>,
    with_effects: Vec<TypeChild>,
    body: Option<BlockChild>,
    annotations: Vec<AnnotationChild>,
    is_async: bool,
    is_generator: bool,
    flags: DeclarationFlags,
    source_slot: Option<FunctionIdentifier>,
    source_layout: Option<String>,
}

impl FunctionDeclarationData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::FunctionDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        visible_from: usize,
    ) -> Self {
        Self {
            identifier: syntax
                .name
                .as_ref()
                .map(|name| source_bridge::identifier(name, source, module)),
            type_parameters: source_bridge::type_parameters(&syntax.type_params, source, module),
            parameters: source_bridge::parameters(&syntax.params, source, module),
            return_type: syntax
                .return_type
                .as_ref()
                .map(|ty| source_bridge::type_node(ty, source, module)),
            with_effects: source_bridge::type_nodes(&syntax.with_effects, source, module),
            body: syntax
                .body
                .as_ref()
                .map(|body| source_bridge::block(body, source, module)),
            annotations: source_bridge::annotations(
                &syntax.annotations,
                visible_from,
                source,
                module,
            ),
            is_async: syntax.is_async,
            is_generator: syntax.is_generator,
            flags: DeclarationFlags {
                is_exported: !matches!(syntax.export, syntax::ExportModifier::None),
                is_default_export: matches!(syntax.export, syntax::ExportModifier::ExportDefault),
            },
            source_slot: None,
            source_layout: None,
        }
    }

    pub(in crate::macro_ast) fn from_identifier_slot(slot: FunctionIdentifier) -> Self {
        let identifier = slot.value.clone().map(IdentifierChild::from_handle);
        Self {
            identifier,
            type_parameters: Vec::new(),
            parameters: Vec::new(),
            return_type: None,
            with_effects: Vec::new(),
            body: None,
            annotations: Vec::new(),
            is_async: false,
            is_generator: false,
            flags: DeclarationFlags::default(),
            source_slot: Some(slot),
            source_layout: None,
        }
    }

    pub(in crate::macro_ast) fn render(&self, source: &str) -> String {
        if let Some(slot) = &self.source_slot {
            if self
                .source_layout
                .as_deref()
                .is_none_or(|layout| layout == self.layout_fingerprint())
            {
                let mut text = source.to_owned();
                if let Some(identifier) = &self.identifier {
                    let identifier = identifier.render();
                    let inserted = if slot.originally_named {
                        identifier
                    } else {
                        format!(" {identifier}")
                    };
                    text.replace_range(slot.range.clone(), &inserted);
                } else if slot.originally_named {
                    text.replace_range(slot.range.clone(), "");
                }
                return text;
            }
        }

        self.render_structured()
    }

    pub(in crate::macro_ast) fn render_canonical(&self) -> String {
        self.render_structured()
    }

    fn render_structured(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.flags.render_prefix());
        if self.is_async {
            rendered.push_str("async ");
        }
        rendered.push_str("function");
        if self.is_generator {
            rendered.push('*');
        }
        if let Some(identifier) = &self.identifier {
            rendered.push(' ');
            rendered.push_str(&identifier.render());
        }
        rendered.push_str(&render_type_parameters(&self.type_parameters));
        rendered.push('(');
        rendered.push_str(
            &self
                .parameters
                .iter()
                .map(ParameterChild::render)
                .collect::<Vec<_>>()
                .join(", "),
        );
        rendered.push(')');
        if let Some(return_type) = &self.return_type {
            rendered.push_str(": ");
            rendered.push_str(&return_type.render());
        }
        rendered.push_str(&render_with_effects(&self.with_effects));
        if let Some(body) = &self.body {
            rendered.push(' ');
            rendered.push_str(&body.render());
        } else {
            rendered.push(';');
        }
        rendered
    }

    fn layout_fingerprint(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.flags.render_prefix());
        if self.is_async {
            rendered.push_str("async ");
        }
        rendered.push_str("function");
        if self.is_generator {
            rendered.push('*');
        }
        rendered.push_str(&render_type_parameters(&self.type_parameters));
        rendered.push('(');
        rendered.push_str(
            &self
                .parameters
                .iter()
                .map(ParameterChild::render)
                .collect::<Vec<_>>()
                .join(", "),
        );
        rendered.push(')');
        if let Some(return_type) = &self.return_type {
            rendered.push_str(": ");
            rendered.push_str(&return_type.render());
        }
        rendered.push_str(&render_with_effects(&self.with_effects));
        if let Some(body) = &self.body {
            rendered.push(' ');
            rendered.push_str(&body.render());
        } else {
            rendered.push(';');
        }
        rendered
    }

    pub(in crate::macro_ast) fn set_identifier_slot(&mut self, slot: FunctionIdentifier) {
        self.identifier = slot.value.clone().map(IdentifierChild::from_handle);
        self.source_slot = Some(slot);
        self.source_layout = Some(self.layout_fingerprint());
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        if let Some(identifier) = &mut self.identifier {
            identifier.detach();
        }
        if let Some(slot) = &mut self.source_slot {
            slot.value = self.identifier.as_ref().map(IdentifierChild::handle);
        }
        for parameter in &mut self.type_parameters {
            parameter.detach();
        }
        for parameter in &mut self.parameters {
            parameter.detach();
        }
        if let Some(return_type) = &mut self.return_type {
            return_type.detach();
        }
        for effect in &mut self.with_effects {
            effect.detach();
        }
        if let Some(body) = &mut self.body {
            body.detach();
        }
        for annotation in &mut self.annotations {
            annotation.detach();
        }
    }

    fn use_canonical_source(&mut self) {
        self.source_slot = None;
        self.source_layout = None;
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "FunctionDeclaration.create";
    check_arity(OPERATION, args, 0, 5)?;
    let identifier = optional_identifier(OPERATION, args.first())?;
    let parameters = parameter_list(OPERATION, args.get(1))?;
    let body = optional_block(OPERATION, args.get(2))?;
    let type_parameters = type_parameter_list(OPERATION, args.get(3))?;
    let with_effects = type_list(OPERATION, args.get(4))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::FunctionDeclaration,
        NodeState::FunctionDeclaration(FunctionDeclarationData {
            identifier,
            type_parameters,
            parameters,
            return_type: None,
            with_effects,
            body,
            annotations: Vec::new(),
            is_async: false,
            is_generator: false,
            flags: DeclarationFlags::default(),
            source_slot: None,
            source_layout: None,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::FunctionDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not a function declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "isAsync" => Ok(RuntimeValue::Bool(data.is_async)),
        "isGenerator" => Ok(RuntimeValue::Bool(data.is_generator)),
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        "withEffects" => Ok(children_value(
            data.with_effects.iter().map(TypeChild::handle),
        )),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::FunctionDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a function declaration"));
    };
    let flag = required_bool(&operation, member, &value)?;
    if data.flags.write(member, flag) {
        data.use_canonical_source();
        return Ok(());
    }
    match member {
        "isAsync" => data.is_async = flag,
        "isGenerator" => data.is_generator = flag,
        _ => return Err(AstError::unsupported(operation)),
    }
    data.use_canonical_source();
    Ok(())
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getIdentifier" | "getReturnType" | "getBody" => (0, 0),
        "setIdentifier" => (0, 1),
        "setReturnType" | "setBody" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::FunctionDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a function declaration"));
    };
    match member {
        "getIdentifier" => Ok(data
            .identifier
            .as_ref()
            .map_or(RuntimeValue::Undefined, IdentifierChild::value)),
        "setIdentifier" => {
            data.identifier = optional_identifier(&operation, args.first())?;
            if let Some(slot) = &mut data.source_slot {
                slot.value = data.identifier.as_ref().map(IdentifierChild::handle);
            }
            Ok(receiver.clone())
        }
        "getReturnType" => Ok(data
            .return_type
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setReturnType" => {
            data.return_type = optional_type(&operation, args.first())?;
            data.use_canonical_source();
            Ok(receiver.clone())
        }
        "getBody" => Ok(data
            .body
            .as_ref()
            .map_or(RuntimeValue::Undefined, BlockChild::value)),
        "setBody" => {
            data.body = optional_block(&operation, args.first())?;
            data.use_canonical_source();
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
