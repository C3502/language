//! JavaScript emitter: interface and type descriptor emission.

use super::*;

impl Emitter {
    pub(super) fn ensure_interface(&mut self, name: &str) -> String {
        if self.needed_interfaces.insert(name.to_owned()) {
            self.need(IFACE);
        }
        name.to_owned()
    }

    pub(super) fn is_interface_name(&self, name: &str) -> bool {
        self.interface_names.contains(name) || self.interfaces.is_interface(name)
    }

    pub(super) fn type_parameter_descriptor(&mut self, name: &str) -> Option<String> {
        if let Some(scope) = self.fn_type_params.last() {
            if let Some(index) = scope.iter().position(|item| item == name) {
                self.need(DESC);
                let base = self.runtime.name(DESC).to_owned();
                return Some(format!("{base}_fn_targ({index})"));
            }
        }
        if let Some(scope) = self.class_type_params.last() {
            if let Some(index) = scope.iter().position(|item| item == name) {
                self.need(DESC);
                let targs = self.need(TARGS_SYM);
                let any = format!("{}_any()", self.runtime.name(DESC));
                return Some(format!(
                    "(this[{targs}] && this[{targs}][{index}] !== void 0 ? this[{targs}][{index}] : {any})"
                ));
            }
        }
        None
    }

    pub(super) fn descriptor_call(&mut self, suffix: &str, args: &str) -> String {
        self.need(DESC);
        let base = self.runtime.name(DESC).to_owned();
        format!("{base}_{suffix}({args})")
    }

    pub(super) fn emit_type_descriptor(&mut self, type_node: &TypeNode) -> String {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                let text = name.name.as_str();
                if let Some(found) = self.type_parameter_descriptor(text) {
                    return found;
                }
                match text {
                    "Int" | "int" => self.descriptor_call("prim", "\"Int\""),
                    "Float" | "float" => self.descriptor_call("prim", "\"Float\""),
                    "String" | "string" => self.descriptor_call("prim", "\"String\""),
                    "Boolean" | "boolean" => self.descriptor_call("prim", "\"Boolean\""),
                    "Symbol" | "symbol" => self.descriptor_call("prim", "\"Symbol\""),
                    "undefined" | "void" => self.descriptor_call("prim", "\"Undefined\""),
                    "null" => self.descriptor_call("prim", "\"Null\""),
                    "never" => self.descriptor_call("prim", "\"Never\""),
                    "unknown" | "any" => self.descriptor_call("any", ""),
                    "Object" => self.descriptor_call("prim", "\"Object\""),
                    "Function" => self.descriptor_call("prim", "\"Function\""),
                    "Array" | "ReadonlyArray" | "array" => {
                        let element = match arguments.first() {
                            Some(inner) => self.emit_type_descriptor(inner),
                            None => self.descriptor_call("any", ""),
                        };
                        self.descriptor_call("array", &element)
                    }
                    _ => {
                        let args: Vec<String> = arguments
                            .iter()
                            .map(|argument| self.emit_type_descriptor(argument))
                            .collect();
                        let joined = args.join(", ");
                        if self.is_interface_name(text) {
                            self.descriptor_call(
                                "iface",
                                &format!("{}, [{}]", js_string(text), joined),
                            )
                        } else {
                            self.descriptor_call(
                                "class",
                                &format!("{text}, {}, [{}]", js_string(text), joined),
                            )
                        }
                    }
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let path = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.clone())
                    .collect::<Vec<_>>()
                    .join(".");
                if matches!(
                    path.as_str(),
                    "Int.Int8"
                        | "Int.Int16"
                        | "Int.Int32"
                        | "Int.UInt8"
                        | "Int.UInt16"
                        | "Int.UInt32"
                        | "Int.UInt64"
                        | "Float.Float32"
                ) && arguments.is_empty()
                {
                    return self.descriptor_call("prim", &js_string(&path));
                }
                let args: Vec<String> = arguments
                    .iter()
                    .map(|argument| self.emit_type_descriptor(argument))
                    .collect();
                self.descriptor_call(
                    "class",
                    &format!("{path}, {}, [{}]", js_string(&path), args.join(", ")),
                )
            }
            TypeNodeKind::Literal(literal) => {
                let value = type_literal_text(literal);
                self.descriptor_call("literal", &value)
            }
            TypeNodeKind::Array(inner) => {
                let element = self.emit_type_descriptor(inner);
                self.descriptor_call("array", &element)
            }
            TypeNodeKind::Tuple(elements) => {
                let parts: Vec<String> = elements
                    .iter()
                    .map(|element| {
                        let inner = match &element.kind {
                            TypeNodeKind::NamedTupleElement { type_node, .. } => type_node,
                            TypeNodeKind::Optional(inner) => inner,
                            _ => element,
                        };
                        self.emit_type_descriptor(inner)
                    })
                    .collect();
                self.descriptor_call("tuple", &format!("[{}]", parts.join(", ")))
            }
            TypeNodeKind::Union(elements) => {
                let parts: Vec<String> = elements
                    .iter()
                    .map(|element| self.emit_type_descriptor(element))
                    .collect();
                self.descriptor_call("union", &format!("[{}]", parts.join(", ")))
            }
            TypeNodeKind::Intersection(elements) => {
                let parts: Vec<String> = elements
                    .iter()
                    .map(|element| self.emit_type_descriptor(element))
                    .collect();
                self.descriptor_call("inter", &format!("[{}]", parts.join(", ")))
            }
            TypeNodeKind::Optional(inner) => {
                let inner = self.emit_type_descriptor(inner);
                let undef = self.descriptor_call("prim", "\"Undefined\"");
                self.descriptor_call("union", &format!("[{inner}, {undef}]"))
            }
            TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::Rest(inner) => self.emit_type_descriptor(inner),
            TypeNodeKind::Object(_) => self.descriptor_call("prim", "\"Object\""),
            TypeNodeKind::Function(_) => self.descriptor_call("prim", "\"Function\""),
            _ => self.descriptor_call("any", ""),
        }
    }
}
