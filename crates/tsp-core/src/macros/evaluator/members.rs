//! Macro evaluator: member/index reads, match evaluation and quote evaluation.

use super::collections::std_collection_class;
use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn read_member(
        &mut self,
        span: Span,
        object: MacroValue,
        name: &str,
    ) -> MacroResult<MacroValue> {
        if name == "length" {
            if let Some(units) = object.string_units() {
                return Ok(MacroValue::Int(units.count() as i64));
            }
        }
        match object {
            MacroValue::Array(values) if name == "length" => {
                Ok(MacroValue::Int(values.len() as i64))
            }
            MacroValue::Map(map) if name == "size" => {
                Ok(MacroValue::Int(map.borrow().len() as i64))
            }
            MacroValue::Set(set) if name == "size" => {
                Ok(MacroValue::Int(set.borrow().len() as i64))
            }
            MacroValue::Class(class) => self.read_class_member_value(span, &class, name),
            MacroValue::Instance(instance) => {
                self.read_instance_member_value(span, &instance, name)
            }
            MacroValue::Enum(data) => self.read_enum_member_value(span, &data, name),
            MacroValue::EnumValue(value) => value
                .fields
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, field_value)| field_value.clone())
                .ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        format!("enum `{}` has no field `{name}`", value.enum_name),
                    )
                }),
            MacroValue::Node(MacroNode::Identifier(identifier)) if name == "name" => {
                Ok(MacroValue::String(identifier.name))
            }
            MacroValue::Node(MacroNode::Statement(statement)) => {
                let value = read_statement_member(span, &statement, name)?;
                register_array_mutation(
                    &self.state.array_mutations,
                    &MacroNode::Statement(statement.clone()),
                    name,
                    &value,
                );
                Ok(value)
            }
            MacroValue::Node(MacroNode::Import(import)) if name == "source" => {
                Ok(MacroValue::String(import.source.value))
            }
            MacroValue::Node(MacroNode::ClassMember(member)) => {
                let value = read_class_member(span, &member, name)?;
                register_array_mutation(
                    &self.state.array_mutations,
                    &MacroNode::ClassMember(member.clone()),
                    name,
                    &value,
                );
                Ok(value)
            }
            MacroValue::Node(MacroNode::Type(type_node)) => {
                read_type_member(span, &type_node, name)
            }
            MacroValue::Node(MacroNode::Expression(expression)) => {
                let call_arguments = match &expression.kind {
                    ExpressionKind::Call { arguments, .. } => arguments
                        .iter()
                        .filter_map(|argument| match argument {
                            CallArgument::Expression(inner) => Some(MacroValue::Node(
                                MacroNode::Expression(Box::new(inner.clone())),
                            )),
                            _ => None,
                        })
                        .collect::<Vec<MacroValue>>(),
                    _ => Vec::new(),
                };
                let value = match name {
                    "arguments" => Ok(MacroValue::Array(EvalArray::from(call_arguments))),
                    other => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("unknown AST node field `{other}`"),
                    )),
                }?;
                register_array_mutation(
                    &self.state.array_mutations,
                    &MacroNode::Expression(expression.clone()),
                    name,
                    &value,
                );
                Ok(value)
            }
            MacroValue::Node(MacroNode::Parameter(parameter)) if name == "type" => Ok(parameter
                .type_node
                .clone()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .unwrap_or(MacroValue::Undefined)),
            MacroValue::Node(MacroNode::SourceFile(parsed)) => match name {
                "statementCount" => Ok(MacroValue::Float(parsed.statements.len() as f64)),
                "statements" => Ok(MacroValue::Array(
                    parsed
                        .statements
                        .iter()
                        .cloned()
                        .map(|statement| {
                            MacroValue::Node(MacroNode::Statement(Box::new(statement)))
                        })
                        .collect(),
                )),
                _ => Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("parsed SourceFile does not expose macro field `{name}`"),
                )),
            },
            MacroValue::SourceFile(module) => {
                let source_file = self.world.modules.get(module).ok_or_else(|| {
                    MacroError::new(span, "macro-execution", "unknown SourceFile")
                })?;
                match name {
                    "path" => Ok(MacroValue::String(source_file.source_path())),
                    "text" => Ok(MacroValue::String(source_file.source.clone())),
                    "statementCount" => Ok(MacroValue::Float(
                        source_file.source_file.statements.len() as f64,
                    )),
                    "macroCount" => Ok(MacroValue::Float(source_file.macros.len() as f64)),
                    "functionCount" => Ok(MacroValue::Float(source_file.functions.len() as f64)),
                    "astSummary" => Ok(MacroValue::String(module_ast_summary(source_file))),
                    "statements" => Ok(MacroValue::Array(
                        source_file
                            .source_file
                            .statements
                            .iter()
                            .cloned()
                            .map(|statement| {
                                MacroValue::Node(MacroNode::Statement(Box::new(statement)))
                            })
                            .collect(),
                    )),
                    _ => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("SourceFile does not expose macro field `{name}`"),
                    )),
                }
            }
            MacroValue::TypeChecker(_) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("TypeChecker does not expose macro field `{name}`"),
            )),
            MacroValue::SemanticObject(object) => {
                let data = object.data.borrow();
                match name {
                    "kind" => Ok(MacroValue::String(object.kind.to_owned())),
                    "isAsync" => Ok(MacroValue::Boolean(data.is_async)),
                    "isTagged" => Ok(MacroValue::Boolean(data.is_tagged)),
                    "isReadonly" => Ok(MacroValue::Boolean(
                        data.is_readonly || data.is_readonly_member,
                    )),
                    "isStatic" => Ok(MacroValue::Boolean(data.is_static)),
                    "isOptional" => Ok(MacroValue::Boolean(data.is_optional)),
                    "isMethod" => Ok(MacroValue::Boolean(data.is_method)),
                    "parameters" => Ok(MacroValue::Array(
                        data.parameters
                            .iter()
                            .cloned()
                            .map(MacroValue::SemanticObject)
                            .collect(),
                    )),
                    "typeArguments" => Ok(MacroValue::Array(
                        data.type_arguments
                            .iter()
                            .cloned()
                            .map(MacroValue::SemanticObject)
                            .collect(),
                    )),
                    "members" => Ok(MacroValue::Array(
                        data.members
                            .iter()
                            .cloned()
                            .map(|m| MacroValue::String(m.name))
                            .collect(),
                    )),
                    "elements" => Ok(MacroValue::Array(
                        data.elements
                            .iter()
                            .cloned()
                            .map(MacroValue::SemanticObject)
                            .collect(),
                    )),
                    _ => Ok(MacroValue::Undefined),
                }
            }
            MacroValue::Diagnostic(diagnostic) => {
                let diagnostic = diagnostic.borrow();
                match name {
                    "severity" => Ok(MacroValue::Int(i64::from(diagnostic.severity))),
                    "message" => Ok(MacroValue::from_utf16_string(diagnostic.message.clone())),
                    "node" => Ok(diagnostic
                        .node
                        .clone()
                        .map(MacroValue::Node)
                        .unwrap_or(MacroValue::Undefined)),
                    "code" => Ok(diagnostic
                        .code
                        .clone()
                        .map(MacroValue::from_utf16_string)
                        .unwrap_or(MacroValue::Undefined)),
                    _ => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("Diagnostic does not expose macro field `{name}`"),
                    )),
                }
            }
            MacroValue::PreludeClass(class) => {
                let nested = match (class, name) {
                    ("Int", "Int8") => Some("Int.Int8"),
                    ("Int", "Int16") => Some("Int.Int16"),
                    ("Int", "Int32") => Some("Int.Int32"),
                    ("Int", "Int64") => Some("Int.Int64"),
                    ("Int", "UInt8") => Some("Int.UInt8"),
                    ("Int", "UInt16") => Some("Int.UInt16"),
                    ("Int", "UInt32") => Some("Int.UInt32"),
                    ("Int", "UInt64") => Some("Int.UInt64"),
                    ("Float", "Float32") => Some("Float.Float32"),
                    _ => None,
                };
                match nested {
                    Some(nested) => Ok(MacroValue::PreludeClass(nested)),
                    None => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("Prelude class `{class}` does not expose macro field `{name}`"),
                    )),
                }
            }
            MacroValue::Error(error) => {
                let error = error.borrow();
                match name {
                    "name" => Ok(MacroValue::String(error.name.clone())),
                    "message" => Ok(MacroValue::String(error.message.clone())),
                    "cause" => Ok(error.cause.clone().unwrap_or(MacroValue::Undefined)),
                    "stack" => Ok(error
                        .stack
                        .clone()
                        .map(MacroValue::String)
                        .unwrap_or(MacroValue::Undefined)),
                    _ => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("Error does not expose macro field `{name}`"),
                    )),
                }
            }
            MacroValue::RegExp(regex) => {
                let regex = regex.borrow();
                match name {
                    "source" => Ok(MacroValue::String(regex.source.clone())),
                    "flags" => Ok(MacroValue::String(regex.flags_string())),
                    "global" => Ok(MacroValue::Boolean(regex.global)),
                    "ignoreCase" => Ok(MacroValue::Boolean(regex.ignore_case)),
                    "multiline" => Ok(MacroValue::Boolean(regex.multiline)),
                    "sticky" => Ok(MacroValue::Boolean(regex.sticky)),
                    "unicode" => Ok(MacroValue::Boolean(regex.unicode)),
                    "unicodeSets" => Ok(MacroValue::Boolean(regex.unicode_sets)),
                    "dotAll" => Ok(MacroValue::Boolean(regex.dot_all)),
                    "hasIndices" => Ok(MacroValue::Boolean(regex.has_indices)),
                    "lastIndex" => Ok(MacroValue::Int(regex.last_index as i64)),
                    _ => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("RegExp does not expose macro field `{name}`"),
                    )),
                }
            }
            MacroValue::RegExpMatch(found) => match name {
                "index" => Ok(MacroValue::Int(
                    found
                        .captures
                        .first()
                        .and_then(|capture| *capture)
                        .map_or(0, |(start, _)| start as i64),
                )),
                "input" => Ok(MacroValue::from_utf16_string(found.input.clone())),
                "length" => Ok(MacroValue::Int(found.captures.len() as i64)),
                "groups" | "indices" => Ok(MacroValue::Undefined),
                _ => Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("RegExp match does not expose macro field `{name}`"),
                )),
            },
            MacroValue::Process => match name {
                "pid" => Ok(MacroValue::Int(i64::from(std::process::id()))),
                _ => Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("Process does not expose macro field `{name}`"),
                )),
            },
            MacroValue::NativeObject(object) => {
                super::async_std::read_native_member(span, &object, name)
            }
            MacroValue::Opaque(text) => {
                if text == "super" {
                    return self.read_super_member(span, name);
                }
                if let Some(enum_name) = text.strip_prefix("enum:") {
                    if let Some(value) = std_numeric_enum_member(enum_name, name) {
                        return Ok(MacroValue::Int(value));
                    }
                    return Ok(MacroValue::Opaque(format!("{enum_name}.{name}")));
                }
                if let Some(class) = text.strip_prefix("stdclass:") {
                    if let Some(class) = std_collection_class(class) {
                        return Ok(MacroValue::Opaque(format!("stdstatic:{class}.{name}")));
                    }
                    if class == "Promise" && name == "SettledResult" {
                        return Ok(MacroValue::Opaque("enum:Promise.SettledResult".to_owned()));
                    }
                    if class == "Base64" && name == "Alphabet" {
                        return Ok(MacroValue::Opaque("enum:Base64.Alphabet".to_owned()));
                    }
                    if matches!(
                        class,
                        "Date"
                            | "Json"
                            | "Base64"
                            | "Promise"
                            | "AbortSignal"
                            | "AbortController"
                            | "Timer"
                    ) {
                        return Ok(MacroValue::Opaque(format!("stdmethod:{class}.{name}")));
                    }
                }
                if let Some(function) = text.strip_prefix("stdmath:") {
                    if let Some(function) = super::math::function_name(function) {
                        return Ok(MacroValue::Opaque(format!("stdmath:{function}")));
                    }
                }
                if let Some(source) = text.strip_prefix("stdns:") {
                    if source == "std/collections" {
                        if let Some(class) = std_collection_class(name) {
                            return Ok(MacroValue::Opaque(format!("stdclass:{class}")));
                        }
                    }
                    if source == "std/time" {
                        if name == "Date" {
                            return Ok(MacroValue::Opaque("stdclass:Date".to_owned()));
                        }
                        if matches!(name, "Month" | "Weekday") {
                            return Ok(MacroValue::Opaque(format!("enum:{name}")));
                        }
                    }
                    if source == "std/encoding" {
                        if matches!(name, "Json" | "Base64") {
                            return Ok(MacroValue::Opaque(format!("stdclass:{name}")));
                        }
                        if matches!(name, "JsonValue" | "TextEncoding") {
                            return Ok(MacroValue::Opaque(format!("enum:{name}")));
                        }
                    }
                    if source == "std/async" {
                        if matches!(
                            name,
                            "Promise" | "AbortController" | "AbortSignal" | "Timer"
                        ) {
                            return Ok(MacroValue::Opaque(format!("stdclass:{name}")));
                        }
                        if name == "SettleMode" {
                            return Ok(MacroValue::Opaque("enum:SettleMode".to_owned()));
                        }
                    }
                    if source == "std/math" {
                        if let Some(function) = super::math::function_name(name) {
                            return Ok(MacroValue::Opaque(format!("stdmath:{function}")));
                        }
                    }
                    if source == "std/ast" {
                        if name == "useMacroContext" {
                            return Ok(MacroValue::Opaque("builtin:UseMacroContext".to_owned()));
                        }
                        if let Some(factory) = ast_factory_name(name) {
                            return Ok(MacroValue::Opaque(format!("astfactory:{factory}")));
                        }
                        if AST_ENUM_NAMES.contains(&name) {
                            return Ok(MacroValue::Opaque(format!("enum:{name}")));
                        }
                        if let Some(factory) = ast_factory_name(name) {
                            return Ok(MacroValue::Opaque(format!("astfactory:{factory}")));
                        }
                    }
                    return Ok(MacroValue::Undefined);
                }
                if let Some(factory) = text.strip_prefix("astfactory:") {
                    if name == "create" {
                        return Ok(MacroValue::Opaque(format!("astfactorymethod:{factory}")));
                    }
                }
                if text.starts_with("astfactorymethod:") {
                    return Ok(MacroValue::Opaque(text));
                }
                Ok(MacroValue::Opaque(text))
            }
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "{} does not expose macro field `{name}`",
                    other.type_description()
                ),
            )),
        }
    }

    pub(in crate::macros) fn read_index(
        &self,
        span: Span,
        object: MacroValue,
        index: MacroValue,
    ) -> MacroResult<MacroValue> {
        if let Some(units) = object.string_units() {
            let index = match index {
                MacroValue::Int(index) => Some(index),
                _ => None,
            };
            return index_utf16_string(units, index)
                .map(MacroValue::from_utf16_string)
                .map_err(|message| MacroError::new(span, "macro-execution", message));
        }
        match (object, index) {
            (MacroValue::Array(values), key) => {
                let index = macro_array_index(&key, span)?;
                values.snapshot().get(index).cloned().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        format!("array index {index} is out of bounds"),
                    )
                })
            }
            (MacroValue::RegExpMatch(found), key) => {
                let index = match key {
                    MacroValue::Int(index) if index >= 0 => Some(index as usize),
                    MacroValue::Float(index) if index.is_finite() && index >= 0.0 => {
                        Some(index.trunc() as usize)
                    }
                    _ => None,
                };
                Ok(index
                    .and_then(|index| found.captures.get(index).copied().flatten())
                    .map(|(start, end)| {
                        MacroValue::from_utf16_string(
                            found.input.units()[start..end].iter().copied().collect(),
                        )
                    })
                    .unwrap_or(MacroValue::Undefined))
            }
            (other, _) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("{} cannot be indexed in a macro", other.type_description()),
            )),
        }
    }

    pub(in crate::macros) fn evaluate_match_yield(
        &mut self,
        expression: &YieldExpression,
    ) -> MacroResult<MacroValue> {
        if expression.delegate {
            return Err(MacroError::new(
                expression.span,
                "macro-execution",
                "macro match cannot delegate yield",
            ));
        }
        match &expression.argument {
            Some(value) => self.evaluate_expression(value),
            None => Ok(MacroValue::Undefined),
        }
    }

    pub(in crate::macros) fn evaluate_match(
        &mut self,
        span: Span,
        match_expression: &MatchExpression,
    ) -> MacroResult<Option<MacroValue>> {
        let subject = self.evaluate_expression(&match_expression.subject)?;
        for arm in &match_expression.arms {
            self.scopes.push(HashMap::new());
            let result = (|| {
                if !self.pattern_matches(&arm.pattern, &subject)? {
                    return Ok(None);
                }
                if let Some(guard) = &arm.guard {
                    if !truthy(&self.evaluate_expression(guard)?) {
                        return Ok(None);
                    }
                }
                let value = match &arm.body {
                    MatchArmBody::Expression(expression) => Some(
                        match &crate::compile_time::strip_parenthesized(expression).kind {
                            ExpressionKind::Yield(value) => self.evaluate_match_yield(value)?,
                            _ => self.evaluate_expression(expression)?,
                        },
                    ),
                    MatchArmBody::Block(block) => {
                        match self.execute_block_with_tail(block, true)? {
                            Flow::MatchYield(value) => Some(value),
                            Flow::None => None,
                            flow => {
                                let mut error = MacroError::new(
                                    arm.span,
                                    "macro-execution",
                                    "match control flow escaped its statement",
                                );
                                error.flow = Some(Box::new(flow));
                                return Err(error);
                            }
                        }
                    }
                };
                Ok(Some(value))
            })();
            self.pop_scope();
            if let Some(value) = result? {
                return Ok(value);
            }
        }
        Err(MacroError::new(
            span,
            "macro-execution",
            "match expression had no matching arm during macro execution",
        ))
    }

    pub(in crate::macros) fn pattern_matches(
        &mut self,
        pattern: &Pattern,
        value: &MacroValue,
    ) -> MacroResult<bool> {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole => Ok(true),
            PatternKind::Binding(identifier) => {
                self.bind(identifier.name.clone(), value.clone());
                Ok(true)
            }
            PatternKind::Literal(literal) => Ok(pattern_literal_matches(literal, value)),
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    if self.pattern_matches(pattern, value)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            PatternKind::Type { binding, .. } => {
                if let Some(binding) = binding {
                    self.bind(binding.name.clone(), value.clone());
                }
                Ok(true)
            }
            PatternKind::FloatConstant(identifier) => special_constant_matches(identifier, value),
            PatternKind::Array(array) => {
                let MacroValue::Array(values) = value else {
                    return Ok(false);
                };
                let snapshot = values.snapshot();
                let mut index = 0;
                for element in &array.elements {
                    if let PatternKind::Rest(rest) = &element.kind {
                        let remaining = MacroValue::Array(
                            snapshot
                                .get(index..)
                                .unwrap_or(&[])
                                .iter()
                                .cloned()
                                .collect(),
                        );
                        return self.pattern_matches(rest, &remaining);
                    }
                    let Some(element_value) = snapshot.get(index) else {
                        return Ok(false);
                    };
                    if !self.pattern_matches(element, element_value)? {
                        return Ok(false);
                    }
                    index += 1;
                }
                Ok(index == snapshot.len())
            }
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                let full_enum_name = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                let enum_name = name
                    .segments
                    .last()
                    .map(|segment| segment.name.as_str())
                    .unwrap_or_default();
                match value {
                    MacroValue::EnumValue(enum_value) => {
                        if (enum_value.enum_name != full_enum_name
                            && enum_value.enum_name != enum_name)
                            || enum_value.member != member.name
                        {
                            return Ok(false);
                        }
                        if let Some(patterns) = payload {
                            for (pattern, (_, field_value)) in
                                patterns.iter().zip(enum_value.fields.iter())
                            {
                                if !self.pattern_matches(pattern, field_value)? {
                                    return Ok(false);
                                }
                            }
                        }
                        Ok(true)
                    }
                    MacroValue::Opaque(text) => {
                        let normalized = text.strip_prefix("enum:").unwrap_or(text);
                        Ok(normalized == format!("{full_enum_name}.{}", member.name)
                            || normalized == format!("{enum_name}.{}", member.name))
                    }
                    MacroValue::Int(actual) => {
                        let enum_data = self
                            .lookup(enum_name)
                            .and_then(|value| match value {
                                Some(MacroValue::Enum(data)) => Some(data),
                                _ => None,
                            })
                            .or_else(|| self.world.enum_by_name_in_module(self.module, enum_name));
                        if let Some(enum_data) = enum_data {
                            return Ok(enum_member_int_value(&enum_data.declaration, &member.name)
                                == Some(*actual));
                        }
                        Ok(
                            std_numeric_enum_member(&full_enum_name, &member.name) == Some(*actual)
                                || std_numeric_enum_member(enum_name, &member.name)
                                    == Some(*actual),
                        )
                    }
                    _ => Ok(false),
                }
            }
            PatternKind::Rest(pattern) => self.pattern_matches(pattern, value),
        }
    }

    pub(in crate::macros) fn evaluate_quote(
        &mut self,
        quote: &QuoteExpression,
    ) -> MacroResult<MacroValue> {
        let Some(node) = &quote.body.node else {
            return Err(MacroError::new(
                quote.span,
                "macro-quote",
                "quote expression does not contain parsed AST syntax",
            ));
        };
        let mut interpolations = Vec::new();
        for item in &quote.body.items {
            let QuoteItem::Interpolation(interpolation) = item else {
                continue;
            };
            let value = self.evaluate_expression(&interpolation.expression)?;
            interpolations.push(MacroQuoteInterpolation {
                span: interpolation.span,
                is_spread: interpolation.is_spread,
                value: Some(value),
            });
        }
        let definition = &self.world.modules[self.module];
        let module = if self.module == self.invocation_module {
            QuoteModule::Local
        } else if let Some(path) = &definition.path {
            QuoteModule::Linked(path.clone())
        } else {
            QuoteModule::Unlinked(definition.specifier.clone())
        };
        let origin = Arc::new(QuoteOrigin {
            module,
            invocation: self.invocation_span,
        });
        let prelude = Arc::new(QuoteOrigin {
            module: QuoteModule::Prelude,
            invocation: self.invocation_span,
        });
        let compile_time = Arc::new(QuoteOrigin {
            module: QuoteModule::CompileTimeOnly,
            invocation: self.invocation_span,
        });
        let placeholders = interpolations
            .iter()
            .map(|interpolation| interpolation.span)
            .collect();
        let mut node = (**node).clone();
        let hygiene_id = self.state.next_hygiene_id();
        let mut mark = |identifier: &mut Identifier, value_reference: bool| {
            let name = &identifier.name;
            let origin = if value_reference
                && self
                    .scopes
                    .iter()
                    .rev()
                    .any(|scope| scope.contains_key(name))
            {
                &compile_time
            } else if origin.module != QuoteModule::Local
                && !definition.value_bindings.contains(name)
                && !definition.imports.contains_key(name)
                && !definition.types.named.contains_key(name)
                && !definition.types.aliases.contains_key(name)
            {
                &prelude
            } else {
                &origin
            };
            identifier.quote_origin = Some(origin.clone());
            self.state.quote_modules.insert(origin.module.clone());
        };
        let mut hygienizer = Hygienizer::new(Some(hygiene_id), placeholders, &mut mark);
        hygienizer.quote_node(&mut node, quote.category);
        if quote.category == QuoteCategory::ClassMember {
            if let QuoteNode::Expression(expression) = &mut node {
                if let ExpressionKind::Class(class) = &mut expression.kind {
                    if class.name.is_none() && class.members.len() == 1 {
                        let member = class.members.remove(0);
                        return substitute_class_member(member, &mut interpolations)
                            .map(|member| MacroValue::Node(MacroNode::ClassMember(member)));
                    }
                }
            }
        }
        if quote.category == QuoteCategory::InterfaceMember {
            if let QuoteNode::Statement(statement) = &mut node {
                if let StatementKind::Interface(interface) = &mut statement.kind {
                    if interface.members.len() == 1 {
                        let member = interface.members.remove(0);
                        let member = substitute_interface_member(member, &mut interpolations)?;
                        ensure_interpolations_consumed(&interpolations)?;
                        return Ok(MacroValue::Node(MacroNode::InterfaceMember(member)));
                    }
                }
            }
        }
        if quote.category == QuoteCategory::Parameter {
            if let QuoteNode::Statement(statement) = &mut node {
                if let StatementKind::Function(function) = &mut statement.kind {
                    if function.parameters.len() == 1 {
                        let parameter = function.parameters.remove(0);
                        let parameter = substitute_parameter(parameter, &mut interpolations)?;
                        ensure_interpolations_consumed(&interpolations)?;
                        return Ok(MacroValue::Node(MacroNode::Parameter(parameter)));
                    }
                }
            }
        }
        substitute_quote_node(node, &mut interpolations).map(MacroValue::Node)
    }
}
