//! JavaScript emitter: pattern compilation and type-check emission.

use super::*;

impl Emitter {
    pub(super) fn compile_pattern(&mut self, pattern: &Pattern, path: &str) -> CompiledPattern {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole => CompiledPattern {
                condition: String::new(),
                bindings: Vec::new(),
            },
            PatternKind::Binding(identifier) => {
                self.check_binding_name(identifier);
                CompiledPattern {
                    condition: String::new(),
                    bindings: vec![(identifier.name.clone(), path.to_owned())],
                }
            }
            PatternKind::Literal(literal) => {
                let same_zero = self.need(SAME_ZERO);
                let literal_text = pattern_literal_text(literal);
                CompiledPattern {
                    condition: format!("{same_zero}({path}, {literal_text})"),
                    bindings: Vec::new(),
                }
            }
            PatternKind::FloatConstant(identifier) => {
                let condition = match identifier.name.as_str() {
                    "NaN" => format!("(({path}) !== ({path}))"),
                    "Infinity" => format!("(({path}) === (1 / 0))"),
                    "-Infinity" => format!("(({path}) === (-1 / 0))"),
                    _ => {
                        let same_zero = self.need(SAME_ZERO);
                        format!("{same_zero}({path}, {})", identifier.name)
                    }
                };
                CompiledPattern {
                    condition,
                    bindings: Vec::new(),
                }
            }
            PatternKind::Type { binding, type_node } => {
                let condition = self.emit_type_check(type_node, path);
                let mut bindings = Vec::new();
                if let Some(binding) = binding {
                    self.check_binding_name(binding);
                    bindings.push((binding.name.clone(), path.to_owned()));
                }
                CompiledPattern {
                    condition,
                    bindings,
                }
            }
            PatternKind::Or(patterns) => {
                let compiled: Vec<CompiledPattern> = patterns
                    .iter()
                    .map(|nested| self.compile_pattern(nested, path))
                    .collect();
                let conditions: Vec<String> = compiled
                    .iter()
                    .map(|item| {
                        if item.condition.is_empty() {
                            "true".to_owned()
                        } else {
                            item.condition.clone()
                        }
                    })
                    .collect();
                let condition = format!(
                    "({})",
                    conditions
                        .iter()
                        .map(|item| format!("({item})"))
                        .collect::<Vec<_>>()
                        .join(" || ")
                );
                let mut names = Vec::new();
                for item in &compiled {
                    for (name, _) in &item.bindings {
                        if !names.contains(name) {
                            names.push(name.clone());
                        }
                    }
                }
                let mut bindings = Vec::new();
                for name in names {
                    let entries: Vec<(String, String)> = compiled
                        .iter()
                        .filter_map(|item| {
                            let cond = if item.condition.is_empty() {
                                "true".to_owned()
                            } else {
                                item.condition.clone()
                            };
                            item.bindings
                                .iter()
                                .find(|(bound, _)| *bound == name)
                                .map(|(_, extracted)| (cond, extracted.clone()))
                        })
                        .collect();
                    if entries.len() == 1 {
                        bindings.push((name, entries[0].1.clone()));
                    } else if let Some(last) = entries.last() {
                        let mut expression = last.1.clone();
                        for (cond, extracted) in entries[..entries.len() - 1].iter().rev() {
                            expression = format!("({cond} ? {extracted} : {expression})");
                        }
                        bindings.push((name, expression));
                    }
                }
                CompiledPattern {
                    condition,
                    bindings,
                }
            }
            PatternKind::Array(array_pattern) => {
                let mut conditions = vec![format!("Array.isArray({path})")];
                let rest_index = array_pattern
                    .elements
                    .iter()
                    .position(|element| matches!(element.kind, PatternKind::Rest(_)));
                match rest_index {
                    Some(index) => conditions.push(format!("({path}).length >= {index}")),
                    None => conditions.push(format!(
                        "({path}).length === {}",
                        array_pattern.elements.len()
                    )),
                }
                let mut bindings = Vec::new();
                for (index, element) in array_pattern.elements.iter().enumerate() {
                    match &element.kind {
                        PatternKind::Hole => {}
                        PatternKind::Rest(inner) => {
                            let slice = format!("({path}).slice({index})");
                            let compiled = self.compile_pattern(inner, &slice);
                            if !compiled.condition.is_empty() {
                                conditions.push(compiled.condition);
                            }
                            bindings.extend(compiled.bindings);
                        }
                        _ => {
                            let child = format!("({path})[{index}]");
                            let compiled = self.compile_pattern(element, &child);
                            if !compiled.condition.is_empty() {
                                conditions.push(compiled.condition);
                            }
                            bindings.extend(compiled.bindings);
                        }
                    }
                }
                CompiledPattern {
                    condition: join_and(&conditions),
                    bindings,
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                let enum_path = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.clone())
                    .collect::<Vec<_>>()
                    .join(".");
                let member_path = format!("{enum_path}.{}", member.name);
                let tagged = match payload {
                    Some(_) => true,
                    None => self
                        .enums
                        .get(&enum_path)
                        .copied()
                        .or_else(|| {
                            name.segments
                                .last()
                                .and_then(|segment| self.enums.get(&segment.name).copied())
                        })
                        .unwrap_or(false),
                };
                if !tagged {
                    let same_zero = self.need(SAME_ZERO);
                    return CompiledPattern {
                        condition: format!("{same_zero}({path}, {member_path})"),
                        bindings: Vec::new(),
                    };
                }
                let mut conditions = vec![
                    format!("(({path}) !== null)"),
                    format!("(typeof ({path}) === \"object\")"),
                    format!("(({path}).__tsp_tag === {member_path})"),
                ];
                let mut bindings = Vec::new();
                if let Some(payload) = payload {
                    for (index, nested) in payload.iter().enumerate() {
                        let child = format!("({path}).__tsp_fields[{index}]");
                        let compiled = self.compile_pattern(nested, &child);
                        if !compiled.condition.is_empty() {
                            conditions.push(compiled.condition);
                        }
                        bindings.extend(compiled.bindings);
                    }
                }
                CompiledPattern {
                    condition: join_and(&conditions),
                    bindings,
                }
            }
            PatternKind::Rest(inner) => self.compile_pattern(inner, path),
        }
    }

    pub(super) fn emit_type_check(&mut self, type_node: &TypeNode, value: &str) -> String {
        let v = format!("({value})");
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                let text = name.name.as_str();
                if let Some(desc) = self.type_parameter_descriptor(text) {
                    let check = self.descriptor_call("instanceof_desc", &format!("{v}, {desc}"));
                    return check;
                }
                if text == "Iterator" {
                    let std = self.need(STD);
                    return format!("({v} instanceof {std}.Iterator)");
                }
                let builtin_primitive = matches!(
                    text,
                    "Int"
                        | "int"
                        | "Float"
                        | "float"
                        | "String"
                        | "string"
                        | "Boolean"
                        | "boolean"
                        | "Symbol"
                        | "symbol"
                        | "undefined"
                        | "void"
                        | "null"
                        | "unknown"
                        | "any"
                        | "never"
                        | "Object"
                        | "Function"
                        | "Array"
                        | "ReadonlyArray"
                        | "array"
                        | "Promise"
                );
                if !builtin_primitive && arguments.is_empty() && self.is_interface_name(text) {
                    let iface = self.ensure_interface(text);
                    return format!("({v} instanceof {iface})");
                }
                if !builtin_primitive && !arguments.is_empty() {
                    let descriptors: Vec<String> = arguments
                        .iter()
                        .map(|argument| self.emit_type_descriptor(argument))
                        .collect();
                    let target = self.render_identifier(text);
                    let check = self.descriptor_call(
                        "instanceof_class",
                        &format!("{v}, {target}, [{}]", descriptors.join(", ")),
                    );
                    return check;
                }
                match text {
                    "Int" | "int" => format!("typeof {v} === \"bigint\""),
                    "Float" | "float" => format!("typeof {v} === \"number\""),
                    "String" | "string" => format!("typeof {v} === \"string\""),
                    "Boolean" | "boolean" => format!("typeof {v} === \"boolean\""),
                    "Symbol" | "symbol" => format!("typeof {v} === \"symbol\""),
                    "undefined" | "void" => format!("{v} === void 0"),
                    "null" => format!("{v} === null"),
                    "unknown" | "any" => "true".to_owned(),
                    "never" => "false".to_owned(),
                    "Object" => format!(
                        "({v} !== null && (typeof {v} === \"object\" || typeof {v} === \"function\"))"
                    ),
                    "Function" => format!("typeof {v} === \"function\""),
                    "Array" | "ReadonlyArray" | "array" => match arguments.first() {
                        Some(inner) => {
                            let element = self.fresh("__tsp_element");
                            let check = self.emit_type_check(inner, &element);
                            format!("(Array.isArray({v}) && {v}.every(({element}) => {check}))")
                        }
                        None => format!("Array.isArray({v})"),
                    },
                    "Promise" => format!(
                        "({v} !== null && typeof {v} === \"object\" && typeof {v}.then === \"function\")"
                    ),
                    _ => {
                        let target = self.render_identifier(text);
                        format!("({v} instanceof {target})")
                    }
                }
            }
            TypeNodeKind::Qualified { name, .. } => {
                let path = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.clone())
                    .collect::<Vec<_>>()
                    .join(".");
                let range = match path.as_str() {
                    "Int.Int8" => Some(("-128n", "127n")),
                    "Int.Int16" => Some(("-32768n", "32767n")),
                    "Int.Int32" => Some(("-(1n << 31n)", "((1n << 31n) - 1n)")),
                    "Int.UInt8" => Some(("0n", "255n")),
                    "Int.UInt16" => Some(("0n", "65535n")),
                    "Int.UInt32" => Some(("0n", "((1n << 32n) - 1n)")),
                    "Int.UInt64" => Some(("0n", "((1n << 64n) - 1n)")),
                    _ => None,
                };
                if let Some((min, max)) = range {
                    return format!("(typeof {v} === \"bigint\" && {v} >= {min} && {v} <= {max})");
                }
                if path == "Float.Float32" {
                    return format!("typeof {v} === \"number\"");
                }
                format!("({v} instanceof {path})")
            }
            TypeNodeKind::Literal(literal) => {
                let same_zero = self.need(SAME_ZERO);
                format!("{same_zero}({v}, {})", type_literal_text(literal))
            }
            TypeNodeKind::Array(inner) => {
                let element = self.fresh("__tsp_element");
                let check = self.emit_type_check(inner, &element);
                format!("(Array.isArray({v}) && {v}.every(({element}) => {check}))")
            }
            TypeNodeKind::Tuple(elements) => {
                let mut conditions = vec![format!("Array.isArray({v})")];
                let mut rest = false;
                for (index, element) in elements.iter().enumerate() {
                    match &element.kind {
                        TypeNodeKind::Rest(inner) => {
                            rest = true;
                            conditions.push(format!("({v}).length >= {index}"));
                            let child = format!("({v})[{index}]");
                            conditions.push(self.emit_type_check(inner, &child));
                        }
                        TypeNodeKind::NamedTupleElement {
                            type_node,
                            optional,
                            ..
                        } => {
                            if !*optional {
                                conditions.push(format!("({v}).length > {index}"));
                            }
                            let child = format!("({v})[{index}]");
                            conditions.push(self.emit_type_check(type_node, &child));
                        }
                        TypeNodeKind::Optional(inner) => {
                            let child = format!("({v})[{index}]");
                            conditions.push(self.emit_type_check(inner, &child));
                        }
                        _ => {
                            let child = format!("({v})[{index}]");
                            conditions.push(self.emit_type_check(element, &child));
                        }
                    }
                }
                if !rest {
                    conditions.push(format!("({v}).length === {}", elements.len()));
                }
                join_and(&conditions)
            }
            TypeNodeKind::Union(elements) => {
                if elements.is_empty() {
                    return "false".to_owned();
                }
                let checks: Vec<String> = elements
                    .iter()
                    .map(|element| format!("({})", self.emit_type_check(element, value)))
                    .collect();
                format!("({})", checks.join(" || "))
            }
            TypeNodeKind::Intersection(elements) => {
                if elements.is_empty() {
                    return "true".to_owned();
                }
                let checks: Vec<String> = elements
                    .iter()
                    .map(|element| format!("({})", self.emit_type_check(element, value)))
                    .collect();
                format!("({})", checks.join(" && "))
            }
            TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::Rest(inner) => self.emit_type_check(inner, value),
            TypeNodeKind::Optional(inner) => {
                let check = self.emit_type_check(inner, value);
                format!("({v} === void 0 || {check})")
            }
            TypeNodeKind::TemplateLiteral(_) => format!("typeof {v} === \"string\""),
            TypeNodeKind::Object(_) => format!(
                "({v} !== null && (typeof {v} === \"object\" || typeof {v} === \"function\"))"
            ),
            TypeNodeKind::Function(_) => format!("typeof {v} === \"function\""),
            _ => "true".to_owned(),
        }
    }
}
