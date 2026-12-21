//! Statement and expression emission for the JavaScript backend.

use std::collections::{BTreeSet, HashMap};
use tsp::ast::*;
use tsp::{Diagnostic, Span};

use crate::modules::{class_member_name_text, DefaultMember, DefaultMemberKind, InterfaceDefaults};
use crate::runtime::*;
use crate::{js_string, reserved_word, unbindable_name, PROCESS_MODULE};

pub(crate) struct BundleContext {
    pub module_var: String,
    pub imports: HashMap<String, String>,
    /// The exports of every relative module this module depends on, keyed by
    /// the module specifier as it is written in the source.
    pub import_exports: HashMap<String, crate::modules::ModuleExports>,
    pub exports: Vec<BundleExport>,
}

pub(crate) enum BundleExport {
    Entry(String, String),
    Star(String),
}

struct NamespaceScope {
    target: String,
    members: BTreeSet<String>,
}

pub(crate) struct Emitter {
    pub(crate) out: String,
    pub(crate) indent: usize,
    pub(crate) diagnostics: Vec<Diagnostic>,
    runtime: Runtime,
    used_names: BTreeSet<String>,
    fresh_names: BTreeSet<String>,
    interfaces: InterfaceDefaults,
    interface_names: BTreeSet<String>,
    class_names: BTreeSet<String>,
    method_names: BTreeSet<String>,
    enums: HashMap<String, bool>,
    existing_values: BTreeSet<String>,
    compile_time_names: BTreeSet<String>,
    declared_namespaces: BTreeSet<String>,
    namespace_members: HashMap<String, BTreeSet<String>>,
    namespace_scopes: Vec<NamespaceScope>,
    live_bindings: HashMap<String, String>,
    local_scopes: Vec<BTreeSet<String>>,
    length_receivers: Vec<BTreeSet<String>>,
    size_receivers: Vec<BTreeSet<String>>,
    match_yield: bool,
    temp_counter: usize,
    operators_enabled: bool,
    bundle: Option<BundleContext>,
    needed_interfaces: BTreeSet<String>,
    fn_type_params: Vec<Vec<String>>,
    class_type_params: Vec<Vec<String>>,
    return_types: Vec<Option<TypeNode>>,
    overload_spans: HashMap<String, Vec<Span>>,
    overload_declarations: HashMap<(String, Span), FunctionDeclaration>,
    exported_overload_names: BTreeSet<String>,
    emitted_overload_wrappers: BTreeSet<String>,
}

struct CompiledPattern {
    condition: String,
    bindings: Vec<(String, String)>,
}

fn join_and(conditions: &[String]) -> String {
    let parts: Vec<String> = conditions
        .iter()
        .filter(|condition| !condition.is_empty())
        .map(|condition| format!("({condition})"))
        .collect();
    if parts.is_empty() {
        String::new()
    } else if parts.len() == 1 {
        parts[0].clone()
    } else {
        parts.join(" && ")
    }
}

impl Emitter {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        runtime: Runtime,
        used_names: BTreeSet<String>,
        interfaces: InterfaceDefaults,
        interface_names: BTreeSet<String>,
        class_names: BTreeSet<String>,
        method_names: BTreeSet<String>,
        enums: HashMap<String, bool>,
        existing_values: BTreeSet<String>,
        compile_time_names: BTreeSet<String>,
        operators_enabled: bool,
        bundle: Option<BundleContext>,
    ) -> Self {
        let mut all_used = used_names.clone();
        for name in runtime.allocated_names() {
            all_used.insert(name.clone());
        }
        Self {
            out: String::new(),
            indent: 0,
            diagnostics: Vec::new(),
            runtime,
            used_names: all_used,
            fresh_names: BTreeSet::new(),
            interfaces,
            interface_names,
            class_names,
            method_names,
            enums,
            existing_values,
            compile_time_names,
            declared_namespaces: BTreeSet::new(),
            namespace_members: HashMap::new(),
            namespace_scopes: Vec::new(),
            live_bindings: HashMap::new(),
            local_scopes: Vec::new(),
            length_receivers: vec![BTreeSet::new()],
            size_receivers: vec![BTreeSet::new()],
            match_yield: false,
            temp_counter: 0,
            operators_enabled,
            bundle,
            needed_interfaces: BTreeSet::new(),
            fn_type_params: Vec::new(),
            class_type_params: Vec::new(),
            return_types: Vec::new(),
            overload_spans: HashMap::new(),
            overload_declarations: HashMap::new(),
            exported_overload_names: BTreeSet::new(),
            emitted_overload_wrappers: BTreeSet::new(),
        }
    }

    pub(crate) fn register_overloads(&mut self, source_file: &SourceFile) {
        let mut spans = HashMap::<String, Vec<Span>>::new();
        let mut declarations = HashMap::new();
        let mut exported_names = BTreeSet::new();
        for statement in &source_file.statements {
            let (declaration, exported) = match &statement.kind {
                StatementKind::Function(function) => (Some(function), false),
                StatementKind::Export(export) => {
                    let declaration = match &export.kind {
                        ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                            match &inner.kind {
                                StatementKind::Function(function) => Some(function),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    (declaration, true)
                }
                _ => (None, false),
            };
            if let Some(function) = declaration {
                spans
                    .entry(function.name.name.clone())
                    .or_default()
                    .push(function.span);
                declarations.insert(
                    (function.name.name.clone(), function.span),
                    function.clone(),
                );
                if exported {
                    exported_names.insert(function.name.name.clone());
                }
            }
        }
        self.overload_spans = spans
            .into_iter()
            .filter(|(_, declarations)| declarations.len() > 1)
            .collect();
        self.overload_declarations = declarations;
        self.exported_overload_names = exported_names;
    }

    fn overload_slot(&self, declaration: &FunctionDeclaration) -> Option<usize> {
        self.overload_spans
            .get(&declaration.name.name)
            .and_then(|spans| spans.iter().position(|span| *span == declaration.span))
    }

    fn overload_implementation_name(&self, declaration: &FunctionDeclaration) -> String {
        match self.overload_slot(declaration) {
            Some(slot) => format!("{}__tsp_overload_{slot}", declaration.name.name),
            None => declaration.name.name.clone(),
        }
    }

    fn overload_type_condition(&self, type_node: &TypeNode, value: &str) -> Option<String> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => match name.name.as_str() {
                "Int" | "BigInt" => Some(format!("typeof {value} === \"bigint\"")),
                "Float" | "Number" => Some(format!("typeof {value} === \"number\"")),
                "String" => Some(format!("typeof {value} === \"string\"")),
                "Boolean" => Some(format!("typeof {value} === \"boolean\"")),
                "Array" | "ReadonlyArray" => Some(format!("Array.isArray({value})")),
                "Object" => Some(format!("{value} !== null && typeof {value} === \"object\"")),
                "unknown" | "any" => None,
                name if self.class_names.contains(name) => {
                    Some(format!("{value} instanceof {name}"))
                }
                _ => None,
            },
            TypeNodeKind::Qualified { name, .. } => {
                let name = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if self.class_names.contains(&name) {
                    Some(format!("{value} instanceof {name}"))
                } else {
                    None
                }
            }
            TypeNodeKind::Union(types) => {
                let conditions = types
                    .iter()
                    .filter_map(|ty| self.overload_type_condition(ty, value))
                    .collect::<Vec<_>>();
                (!conditions.is_empty()).then(|| conditions.join(" || "))
            }
            TypeNodeKind::Optional(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Rest(inner) => self.overload_type_condition(inner, value),
            _ => None,
        }
    }

    fn emit_overload_wrapper(&mut self, declaration: &FunctionDeclaration, exported: bool) {
        let name = declaration.name.name.clone();
        if !self.emitted_overload_wrappers.insert(name.clone()) {
            return;
        }
        let Some(spans) = self.overload_spans.get(&name).cloned() else {
            return;
        };
        let prefix = if exported || self.exported_overload_names.contains(&name) {
            "export "
        } else {
            ""
        };
        self.line(&format!("{prefix}function {name}(...args) {{"));
        self.indent += 1;
        for (slot, span) in spans.iter().enumerate() {
            let Some(function) = self
                .overload_declarations
                .get(&(name.clone(), *span))
                .cloned()
            else {
                continue;
            };
            let required = function
                .parameters
                .iter()
                .filter(|parameter| {
                    !parameter.optional && !parameter.is_rest && parameter.default_value.is_none()
                })
                .count();
            let fixed = function
                .parameters
                .iter()
                .filter(|parameter| !parameter.is_rest)
                .count();
            let mut conditions = vec![format!("args.length >= {required}")];
            if !function
                .parameters
                .iter()
                .any(|parameter| parameter.is_rest)
            {
                conditions.push(format!("args.length <= {fixed}"));
            }
            for (index, parameter) in function.parameters.iter().enumerate() {
                if parameter.is_rest {
                    break;
                }
                if let Some(type_node) = &parameter.type_node {
                    if let Some(condition) =
                        self.overload_type_condition(type_node, &format!("args[{index}]"))
                    {
                        conditions.push(format!("(args.length <= {index} || {condition})"));
                    }
                }
            }
            let condition = conditions.join(" && ");
            let implementation = format!("{name}__tsp_overload_{slot}");
            self.line(&format!(
                "if ({condition}) return {implementation}(...args);"
            ));
        }
        self.line(&format!(
            "throw new TypeError(\"no matching overload for {name}\");"
        ));
        self.indent -= 1;
        self.line("}");
    }

    pub(crate) fn finish(mut self) -> (String, Vec<Diagnostic>, Runtime) {
        let exports = self
            .bundle
            .take()
            .map(|bundle| (bundle.module_var, bundle.exports));
        if let Some((module_var, exports)) = exports {
            let mut prefix = String::new();
            for name in &self.needed_interfaces {
                let iface = self.runtime.name(IFACE);
                prefix.push_str(&format!("const {name} = {iface}({});\n", js_string(name)));
            }
            let global = self.need(GLOBAL);
            let mut body = String::new();
            body.push_str("const ");
            body.push_str(&module_var);
            body.push_str(" = await (async () => {\n");
            body.push_str(&prefix);
            body.push_str(&self.out);
            let exports_var = format!("{module_var}_exports");
            body.push_str(&format!("const {exports_var} = {{}};\n"));
            for export in &exports {
                if let BundleExport::Entry(name, expr) = export {
                    body.push_str(&format!(
                        "{global}.Object.defineProperty({exports_var}, {}, {{ enumerable: true, get: () => ({expr}) }});\n",
                        js_string(name)
                    ));
                }
            }
            for export in &exports {
                if let BundleExport::Star(dep) = export {
                    let key = "__tsp_key";
                    body.push_str(&format!(
                        "for (const {key} of {global}.Object.keys({dep})) {{\n\
                         if ({key} !== \"default\" && !{global}.Object.prototype.hasOwnProperty.call({exports_var}, {key})) {{\n\
                         {global}.Object.defineProperty({exports_var}, {key}, {{ enumerable: true, get: () => {dep}[{key}] }});\n\
                         }}\n\
                         }}\n"
                    ));
                }
            }
            body.push_str(&format!("return {exports_var};\n}})();\n\n"));
            return (body, self.diagnostics, self.runtime);
        }
        let mut body = String::new();
        for name in &self.needed_interfaces {
            let iface = self.runtime.name(IFACE);
            body.push_str(&format!("const {name} = {iface}({});\n", js_string(name)));
        }
        body.push_str(&self.out);
        (body, self.diagnostics, self.runtime)
    }

    fn ensure_interface(&mut self, name: &str) -> String {
        if self.needed_interfaces.insert(name.to_owned()) {
            self.need(IFACE);
        }
        name.to_owned()
    }

    fn is_interface_name(&self, name: &str) -> bool {
        self.interface_names.contains(name) || self.interfaces.is_interface(name)
    }

    fn type_parameter_descriptor(&mut self, name: &str) -> Option<String> {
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

    fn descriptor_call(&mut self, suffix: &str, args: &str) -> String {
        self.need(DESC);
        let base = self.runtime.name(DESC).to_owned();
        format!("{base}_{suffix}({args})")
    }

    fn emit_type_descriptor(&mut self, type_node: &TypeNode) -> String {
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

    fn fresh(&mut self, prefix: &str) -> String {
        loop {
            self.temp_counter += 1;
            let candidate = format!("{prefix}_{}", self.temp_counter);
            if self.used_names.contains(&candidate) || self.fresh_names.contains(&candidate) {
                continue;
            }
            self.fresh_names.insert(candidate.clone());
            return candidate;
        }
    }

    fn need(&mut self, key: &'static str) -> String {
        self.runtime.need(key)
    }

    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        if text.starts_with(['(', '[', '+', '-', '!', '/', '\u{60}']) {
            self.out.push(';');
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn unsupported(&mut self, span: Span, feature: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-unsupported",
            format!("JS 后端暂不支持{}", feature.into()),
        ));
    }

    fn reserved_binding(&mut self, span: Span, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-reserved-js-binding",
            format!(
                "JS 后端无法生成绑定名 \u{60}{name}\u{60}：它是 JavaScript 严格模式或模块的保留字"
            ),
        ));
    }

    fn reserved_reference(&mut self, span: Span, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-reserved-js-binding",
            format!(
                "JS 后端无法生成标识符 \u{60}{name}\u{60}：它是 JavaScript 严格模式或模块的保留字"
            ),
        ));
    }

    fn check_binding_name(&mut self, identifier: &Identifier) {
        if unbindable_name(&identifier.name) {
            self.reserved_binding(identifier.span, &identifier.name);
        }
    }

    fn is_locally_bound(&self, name: &str) -> bool {
        self.local_scopes
            .iter()
            .rev()
            .any(|scope| scope.contains(name))
    }

    fn push_local_scope(&mut self, names: BTreeSet<String>) {
        self.local_scopes.push(names);
        self.length_receivers.push(BTreeSet::new());
        self.size_receivers.push(BTreeSet::new());
    }

    fn pop_local_scope(&mut self) {
        self.local_scopes.pop();
        self.length_receivers.pop();
        self.size_receivers.pop();
    }

    fn register_length_receiver(&mut self, pattern: &BindingPattern, receiver: bool) {
        if !receiver {
            return;
        }
        if let BindingPattern::Identifier(identifier) = pattern {
            if let Some(scope) = self.length_receivers.last_mut() {
                scope.insert(identifier.name.clone());
            }
        }
    }

    fn register_size_receiver(&mut self, pattern: &BindingPattern, receiver: bool) {
        if !receiver {
            return;
        }
        if let BindingPattern::Identifier(identifier) = pattern {
            if let Some(scope) = self.size_receivers.last_mut() {
                scope.insert(identifier.name.clone());
            }
        }
    }

    fn intrinsic_length_type(&self, name: &str) -> bool {
        !self.class_names.contains(name)
            && matches!(
                name,
                "String"
                    | "string"
                    | "Array"
                    | "ReadonlyArray"
                    | "array"
                    | "TypedArray"
                    | "Int8Array"
                    | "Uint8Array"
                    | "Uint8ClampedArray"
                    | "Int16Array"
                    | "Uint16Array"
                    | "Int32Array"
                    | "Uint32Array"
                    | "Float16Array"
                    | "Float32Array"
                    | "Float64Array"
            )
    }

    fn type_has_intrinsic_length(&self, type_node: &TypeNode) -> bool {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => self.intrinsic_length_type(&name.name),
            TypeNodeKind::Qualified { name, .. } => name
                .segments
                .last()
                .is_some_and(|segment| self.intrinsic_length_type(&segment.name)),
            TypeNodeKind::Array(_) | TypeNodeKind::Tuple(_) => true,
            TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::Optional(inner) => self.type_has_intrinsic_length(inner),
            TypeNodeKind::Union(types) => types
                .iter()
                .all(|item| self.type_has_intrinsic_length(item)),
            _ => false,
        }
    }

    fn expression_has_intrinsic_length(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::As {
                expression: inner, ..
            } => self.expression_has_intrinsic_length(inner),
            ExpressionKind::StringLiteral(_) | ExpressionKind::Template(_) => true,
            ExpressionKind::ArrayLiteral(_) => true,
            ExpressionKind::New { callee, .. } => match &callee.kind {
                ExpressionKind::Identifier(identifier) => {
                    self.intrinsic_length_type(&identifier.name)
                }
                _ => false,
            },
            ExpressionKind::Identifier(identifier) => self
                .length_receivers
                .iter()
                .rev()
                .any(|scope| scope.contains(&identifier.name)),
            _ => false,
        }
    }

    fn intrinsic_size_type(&self, name: &str) -> bool {
        !self.class_names.contains(name)
            && matches!(
                name,
                "Map" | "ReadonlyMap" | "Set" | "ReadonlySet" | "ReadonlySetLike"
            )
    }

    fn type_has_intrinsic_size(&self, type_node: &TypeNode) -> bool {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => self.intrinsic_size_type(&name.name),
            TypeNodeKind::Qualified { name, .. } => name
                .segments
                .last()
                .is_some_and(|segment| self.intrinsic_size_type(&segment.name)),
            TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::Optional(inner) => self.type_has_intrinsic_size(inner),
            TypeNodeKind::Union(types) => {
                types.iter().all(|item| self.type_has_intrinsic_size(item))
            }
            _ => false,
        }
    }

    fn expression_has_intrinsic_size(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::As {
                expression: inner, ..
            } => self.expression_has_intrinsic_size(inner),
            ExpressionKind::New { callee, .. } => match &callee.kind {
                ExpressionKind::Identifier(identifier) => {
                    self.intrinsic_size_type(&identifier.name)
                }
                _ => false,
            },
            ExpressionKind::Call { callee, .. } => match &callee.kind {
                ExpressionKind::Member {
                    object, property, ..
                } if property.name == "groupBy" => match &object.kind {
                    ExpressionKind::Identifier(identifier) => {
                        self.intrinsic_size_type(&identifier.name)
                    }
                    _ => false,
                },
                _ => false,
            },
            ExpressionKind::Identifier(identifier) => self
                .size_receivers
                .iter()
                .rev()
                .any(|scope| scope.contains(&identifier.name)),
            _ => false,
        }
    }

    fn collect_pattern_size_receivers(&self, pattern: &Pattern, receivers: &mut Vec<String>) {
        match &pattern.kind {
            PatternKind::Binding(identifier) => receivers.push(identifier.name.clone()),
            PatternKind::Type {
                binding: Some(identifier),
                type_node,
            } if self.type_has_intrinsic_size(type_node) => {
                receivers.push(identifier.name.clone());
            }
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    self.collect_pattern_size_receivers(pattern, receivers);
                }
            }
            PatternKind::Rest(inner) => self.collect_pattern_size_receivers(inner, receivers),
            _ => {}
        }
    }

    fn collect_array_value_length_receivers(&self, pattern: &Pattern, receivers: &mut Vec<String>) {
        match &pattern.kind {
            PatternKind::Binding(identifier) => receivers.push(identifier.name.clone()),
            PatternKind::Type {
                binding: Some(identifier),
                type_node,
            } if self.type_has_intrinsic_length(type_node) => {
                receivers.push(identifier.name.clone());
            }
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    self.collect_array_value_length_receivers(pattern, receivers);
                }
            }
            PatternKind::Array(array_pattern) => {
                self.collect_pattern_length_receivers(
                    &Pattern {
                        span: pattern.span,
                        kind: PatternKind::Array(array_pattern.clone()),
                    },
                    receivers,
                );
            }
            PatternKind::Rest(inner) => {
                self.collect_array_value_length_receivers(inner, receivers);
            }
            _ => {}
        }
    }

    fn collect_pattern_length_receivers(&self, pattern: &Pattern, receivers: &mut Vec<String>) {
        match &pattern.kind {
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    self.collect_pattern_length_receivers(pattern, receivers);
                }
            }
            PatternKind::Array(array_pattern) => {
                for element in &array_pattern.elements {
                    if let PatternKind::Rest(inner) = &element.kind {
                        self.collect_array_value_length_receivers(inner, receivers);
                    } else {
                        self.collect_pattern_length_receivers(element, receivers);
                    }
                }
            }
            PatternKind::Enum {
                payload: Some(payload),
                ..
            } => {
                for pattern in payload {
                    self.collect_pattern_length_receivers(pattern, receivers);
                }
            }
            PatternKind::Rest(inner) => self.collect_pattern_length_receivers(inner, receivers),
            _ => {}
        }
    }

    fn render_identifier(&self, name: &str) -> String {
        if !self.is_locally_bound(name) {
            for scope in self.namespace_scopes.iter().rev() {
                if scope.members.contains(name) {
                    return format!("{}.{name}", scope.target);
                }
            }
            if let Some(expression) = self.live_bindings.get(name) {
                return expression.clone();
            }
        }
        name.to_owned()
    }

    fn capture<F>(&mut self, indent: usize, body: F) -> String
    where
        F: FnOnce(&mut Self),
    {
        let saved_out = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        self.indent = indent;
        body(self);
        let captured = std::mem::replace(&mut self.out, saved_out);
        self.indent = saved_indent;
        captured
    }

    pub(crate) fn emit_statements(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.emit_statement(statement);
        }
    }

    pub(crate) fn emit_statement(&mut self, statement: &Statement) {
        if crate::is_compile_time_statement(statement) {
            return;
        }
        match &statement.kind {
            StatementKind::Import(declaration) => self.emit_import(declaration),
            StatementKind::Export(declaration) => self.emit_export(declaration),
            StatementKind::Function(declaration) => self.emit_function(declaration, false),
            StatementKind::Class(declaration) => self.emit_class_declaration(declaration, false),
            StatementKind::Enum(declaration) => self.emit_enum(declaration, false),
            StatementKind::Namespace(declaration) => {
                self.emit_namespace(declaration, None, false, None)
            }
            StatementKind::Variable(declaration) => self.emit_variable(declaration, false),
            StatementKind::Return(statement) => self.emit_return(statement),
            StatementKind::If(statement) => self.emit_if(statement),
            StatementKind::While(statement) => self.emit_while(statement),
            StatementKind::DoWhile(statement) => self.emit_do_while(statement),
            StatementKind::For(statement) => self.emit_for(statement),
            StatementKind::ForIn(statement) => self.emit_for_in(statement),
            StatementKind::ForOf(statement) => self.emit_for_of(statement),
            StatementKind::Break(_) => self.line("break;"),
            StatementKind::Continue(_) => self.line("continue;"),
            StatementKind::Try(statement) => self.emit_try(statement),
            StatementKind::Using(_) => {
                let single = [statement.clone()];
                self.emit_statement_list(&single, false);
            }
            StatementKind::Block(block) => self.emit_block(block),
            StatementKind::Expression(statement) => {
                self.emit_expression_statement(&statement.expression, false);
            }
            StatementKind::Empty => {}
            other => self.unsupported(
                statement.span,
                format!("该语句（\u{60}{}\u{60}）", statement_kind_name(other)),
            ),
        }
    }

    fn emit_statement_list(&mut self, statements: &[Statement], implicit_return: bool) {
        for (index, statement) in statements.iter().enumerate() {
            let is_last = index + 1 == statements.len();
            if let StatementKind::Using(using) = &statement.kind {
                self.emit_using(
                    &using.declarations,
                    using.is_await,
                    &statements[index + 1..],
                    implicit_return && is_last,
                );
                return;
            }
            let tail = implicit_return && is_last;
            match &statement.kind {
                StatementKind::Expression(expression) => {
                    self.emit_expression_statement(
                        &expression.expression,
                        tail && !expression.has_semicolon,
                    );
                }
                _ => self.emit_statement(statement),
            }
        }
    }

    fn emit_expression_statement(&mut self, expression: &Expression, implicit_return: bool) {
        if self.match_yield {
            if let ExpressionKind::Yield(yield_expression) = &expression.kind {
                if !yield_expression.delegate {
                    let value = match &yield_expression.argument {
                        Some(argument) => self.emit_expression(argument),
                        None => "void 0".to_owned(),
                    };
                    self.line(&format!("return {value};"));
                    return;
                }
            }
        }
        if implicit_return {
            let value = self.emit_expression(expression);
            self.line(&format!("return {value};"));
        } else {
            let value = self.emit_expression(expression);
            self.line(&format!("{value};"));
        }
    }

    fn emit_using(
        &mut self,
        declarations: &[UsingDeclarator],
        is_await: bool,
        rest: &[Statement],
        implicit_return: bool,
    ) {
        let Some((first, remaining)) = declarations.split_first() else {
            self.emit_statement_list(rest, implicit_return);
            return;
        };
        let resource = self.fresh("__tsp_resource");
        self.line(&format!("let {resource};"));
        self.line("try {");
        self.indent += 1;
        self.check_binding_name(&first.name);
        let initializer = self.emit_expression(&first.initializer);
        self.line(&format!("{resource} = {initializer};"));
        self.line(&format!("const {} = {resource};", first.name.name));
        self.emit_using(remaining, is_await, rest, implicit_return);
        self.indent -= 1;
        self.line("} finally {");
        self.indent += 1;
        if is_await {
            let dispose = self.need(DISPOSE_AWAIT);
            self.line(&format!("await {dispose}({resource});"));
        } else {
            let dispose = self.need(DISPOSE);
            self.line(&format!("{dispose}({resource});"));
        }
        self.indent -= 1;
        self.line("}");
    }

    fn emit_import(&mut self, declaration: &ImportDeclaration) {
        if declaration.is_type_only {
            return;
        }
        let source = declaration.source.value.as_str();
        if crate::is_compile_time_module(source) {
            // `std/ast` and `std/types` only exist while the compiler runs.
            // Importing them must not emit any runtime import statement.
            return;
        }
        if source.starts_with('.') && self.bundle.is_some() {
            self.emit_local_module_binding(source, declaration);
            return;
        }
        let standard_library = source == crate::PROCESS_MODULE
            || source == "std"
            || source == "std/index"
            || source == "std/operator"
            || source == "std/collections"
            || source == "std/async"
            || source == "std/binary"
            || source == "std/utils";
        if !standard_library && declaration.default_import.is_some() {
            self.unsupported(declaration.span, "默认导入");
            return;
        }
        if !standard_library && declaration.namespace_import.is_some() {
            self.unsupported(declaration.span, "命名空间导入");
            return;
        }
        if declaration.named_imports.is_empty()
            && declaration.default_import.is_none()
            && declaration.namespace_import.is_none()
        {
            self.unsupported(declaration.span, "空的具名导入列表");
            return;
        }
        if source == crate::PROCESS_MODULE {
            if let Some(namespace) = &declaration.namespace_import {
                self.check_binding_name(namespace);
                self.line(&format!("const {} = {{ Console }};", namespace.name));
            }
            for specifier in &declaration.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(imported) = specifier.imported.as_identifier() else {
                    self.unsupported(specifier.span, "以字符串命名的导入项");
                    continue;
                };
                if imported.name != "Console" {
                    self.unsupported(
                        specifier.span,
                        format!(
                            "从 \u{60}{PROCESS_MODULE}\u{60} 导入 \u{60}{}\u{60}（目前只支持 \u{60}Console\u{60}）",
                            imported.name
                        ),
                    );
                    continue;
                }
                if let Some(local) = &specifier.local {
                    if local.name != "Console" {
                        self.check_binding_name(local);
                        self.line(&format!("const {} = Console;", local.name));
                    }
                }
            }
            return;
        }
        self.emit_std_import(declaration, source);
    }

    fn emit_local_module_binding(&mut self, source: &str, declaration: &ImportDeclaration) {
        let exports = self
            .bundle
            .as_ref()
            .and_then(|bundle| bundle.import_exports.get(source))
            .cloned();
        if exports
            .as_ref()
            .is_some_and(|exports| exports.body_is_compile_time_only)
        {
            // The imported module only declares macros, types and other
            // compile-time entities, so the whole import statement is erased
            // and the module is never initialized at runtime.
            return;
        }
        let Some(module_var) = self
            .bundle
            .as_ref()
            .and_then(|bundle| bundle.imports.get(source).cloned())
        else {
            self.unsupported(declaration.span, format!("无法解析相对模块 {source}"));
            return;
        };
        if let Some(default) = &declaration.default_import {
            if !self.target_export_is_compile_time(source, "default") {
                self.check_binding_name(default);
                let expression = format!("{module_var}[\"default\"]");
                self.line(&format!("const {} = {expression};", default.name));
                self.live_bindings.insert(default.name.clone(), expression);
            }
        }
        if let Some(namespace) = &declaration.namespace_import {
            self.check_binding_name(namespace);
            self.line(&format!("const {} = {module_var};", namespace.name));
            self.live_bindings
                .insert(namespace.name.clone(), module_var.clone());
        }
        for specifier in &declaration.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let Some(imported) = specifier.imported.as_identifier() else {
                self.unsupported(specifier.span, "以字符串命名的导入项");
                continue;
            };
            if self.target_export_is_compile_time(source, &imported.name) {
                // Macros, types, interfaces and annotations have no runtime
                // representation, so the binding is dropped.
                continue;
            }
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.check_binding_name(local);
            if self.is_interface_name(&imported.name) {
                self.ensure_interface(&local.name);
                continue;
            }
            let expression = format!("{module_var}[{}]", js_string(&imported.name));
            self.line(&format!("const {} = {expression};", local.name));
            self.live_bindings.insert(local.name.clone(), expression);
        }
    }

    /// Whether the named export of a relative module only exists at compile
    /// time.
    fn target_export_is_compile_time(&self, source: &str, name: &str) -> bool {
        self.bundle
            .as_ref()
            .and_then(|bundle| bundle.import_exports.get(source))
            .is_some_and(|exports| exports.is_compile_time(name))
    }

    /// Whether a relative module only declares compile-time entities.
    fn target_module_is_compile_time_only(&self, source: &str) -> bool {
        self.bundle
            .as_ref()
            .and_then(|bundle| bundle.import_exports.get(source))
            .is_some_and(|exports| exports.body_is_compile_time_only)
    }

    fn emit_std_import(&mut self, declaration: &ImportDeclaration, source: &str) {
        let module = match source {
            "std" | "std/index" => "std",
            "std/operator" | "std/collections" | "std/async" | "std/binary" | "std/utils" => source,
            _ => {
                self.unsupported(
                    declaration.span,
                    format!("从 {source} 导入模块（目前只支持 {PROCESS_MODULE}）"),
                );
                return;
            }
        };
        if declaration.default_import.is_some() {
            self.unsupported(declaration.span, "标准库默认导入");
            return;
        }
        if let Some(namespace) = &declaration.namespace_import {
            self.check_binding_name(namespace);
            match module {
                crate::PROCESS_MODULE => {
                    self.line(&format!("const {} = {{ Console }};", namespace.name));
                }
                "std/operator" => {
                    let ordering = self.need(ORDERING);
                    self.line(&format!(
                        "const {} = {{ Ordering: {ordering} }};",
                        namespace.name
                    ));
                }
                _ => {
                    let std = self.need(STD);
                    self.line(&format!("const {} = {std};", namespace.name));
                }
            }
        }
        if module == "std/operator"
            && !declaration.named_imports.is_empty()
            && declaration.named_imports.iter().all(|specifier| {
                specifier.is_type_only
                    || specifier
                        .imported
                        .as_identifier()
                        .is_some_and(|imported| self.is_interface_name(&imported.name))
            })
        {
            // Every export of `std/operator` is a protocol interface, so the
            // import carries no runtime value and is erased.
            return;
        }
        for specifier in &declaration.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let Some(imported) = specifier.imported.as_identifier() else {
                self.unsupported(specifier.span, "以字符串命名的导入项");
                continue;
            };
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.check_binding_name(local);
            let name = imported.name.as_str();
            if module == "std/operator" {
                if name == "Ordering" {
                    let ordering = self.need(ORDERING);
                    self.line(&format!("const {} = {ordering};", local.name));
                } else if self.is_interface_name(name) {
                    self.ensure_interface(&local.name);
                } else {
                    self.unsupported(specifier.span, format!("从 {source} 导入 {name}"));
                }
                continue;
            }
            if name == "IteratorResult" {
                let std = self.need(STD);
                self.line(&format!("const {} = {std}.IteratorResult;", local.name));
                continue;
            }
            if name == "Iterator" {
                let std = self.need(STD);
                self.line(&format!("const {} = {std}.Iterator;", local.name));
                continue;
            }
            let skip_interface = matches!(
                name,
                "Disposable"
                    | "Iterable"
                    | "IndexedArraySource"
                    | "ReadonlyArray"
                    | "ReadonlyMap"
                    | "ReadonlySet"
                    | "ReadonlySetLike"
                    | "IteratorObject"
                    | "Generator"
                    | "PromiseCallback"
                    | "PromiseResolve"
                    | "PromiseReject"
                    | "PromiseExecutor"
                    | "PromiseWithResolvers"
                    | "TimerCallback"
                    | "Constructor"
                    | "ArrayLike"
                    | "TypedArrayIterator"
            );
            if skip_interface {
                if name == "ReadonlyArray" && local.name != "ReadonlyArray" {
                    let std = self.need(STD);
                    self.line(&format!("const {} = {std}.Array;", local.name));
                } else {
                    self.ensure_interface(&local.name);
                }
                continue;
            }
            let std = self.need(STD);
            self.line(&format!("const {} = {std}.{name};", local.name));
        }
    }

    fn register_export(&mut self, name: &str, expr: String) {
        if let Some(bundle) = &mut self.bundle {
            bundle
                .exports
                .push(BundleExport::Entry(name.to_owned(), expr));
        }
    }

    fn relative_module_var(&self, source: &str) -> String {
        self.bundle
            .as_ref()
            .and_then(|bundle| bundle.imports.get(source).cloned())
            .unwrap_or_else(|| "void 0".to_owned())
    }

    fn emit_bundle_export(&mut self, declaration: &ExportDeclaration) {
        match &declaration.kind {
            ExportKind::Declaration(inner) => {
                if crate::is_compile_time_statement(inner) {
                    return;
                }
                match &inner.kind {
                    StatementKind::Function(function) => {
                        self.emit_function(function, false);
                        self.register_export(&function.name.name, function.name.name.clone());
                    }
                    StatementKind::Class(class) => {
                        self.emit_class_declaration(class, false);
                        self.register_export(&class.name.name, class.name.name.clone());
                    }
                    StatementKind::Enum(enumeration) => {
                        self.emit_enum(enumeration, false);
                        self.register_export(&enumeration.name.name, enumeration.name.name.clone());
                    }
                    StatementKind::Namespace(namespace) => {
                        let name = namespace
                            .name
                            .segments
                            .first()
                            .map(|segment| segment.name.clone())
                            .unwrap_or_default();
                        self.emit_namespace(namespace, None, false, None);
                        self.register_export(&name, name.clone());
                    }
                    StatementKind::Variable(variable) => {
                        self.emit_variable(variable, false);
                        for declarator in &variable.declarations {
                            let mut names = Vec::new();
                            collect_binding_names(&declarator.pattern, &mut names);
                            for name in names {
                                self.register_export(&name, name.clone());
                            }
                        }
                    }
                    other => self.unsupported(
                        declaration.span,
                        format!("导出该声明（\u{60}{}\u{60}）", statement_kind_name(other)),
                    ),
                }
            }
            ExportKind::DefaultDeclaration(inner) => {
                if let StatementKind::Function(function) = &inner.kind {
                    self.emit_function(function, false);
                    self.register_export("default", function.name.name.clone());
                } else if let StatementKind::Class(class) = &inner.kind {
                    self.emit_class_declaration(class, false);
                    self.register_export("default", class.name.name.clone());
                } else if !crate::is_compile_time_statement(inner) {
                    self.emit_statement(inner);
                }
            }
            ExportKind::DefaultExpression(expression) => {
                let name = self.fresh("__tsp_default");
                let value = self.emit_expression(expression);
                self.line(&format!("const {name} = {value};"));
                self.register_export("default", name);
            }
            ExportKind::Named {
                is_type_only: true, ..
            }
            | ExportKind::All {
                is_type_only: true, ..
            } => {}
            ExportKind::Named {
                specifiers, source, ..
            } => {
                for specifier in specifiers {
                    if specifier.is_type_only {
                        continue;
                    }
                    let Some(local) = specifier.local.as_identifier() else {
                        self.unsupported(declaration.span, "以字符串命名的导出项");
                        continue;
                    };
                    if self.is_interface_name(&local.name) {
                        continue;
                    }
                    let exported = match &specifier.exported {
                        Some(ModuleExportName::Identifier(identifier)) => identifier.name.clone(),
                        Some(ModuleExportName::String(string)) => string.value.clone(),
                        None => local.name.clone(),
                    };
                    let expr = match source {
                        Some(source) => {
                            if self.target_export_is_compile_time(&source.value, &local.name) {
                                // The re-exported binding only exists at compile
                                // time, so it has no runtime export.
                                continue;
                            }
                            let module_var = self.relative_module_var(&source.value);
                            format!("{module_var}[{}]", js_string(&local.name))
                        }
                        None => {
                            if self.compile_time_names.contains(&local.name) {
                                // A local macro, type, interface or annotation
                                // has no runtime export.
                                continue;
                            }
                            self.render_identifier(&local.name)
                        }
                    };
                    self.register_export(&exported, expr);
                }
            }
            ExportKind::All {
                namespace, source, ..
            } => {
                if !self.target_module_is_compile_time_only(&source.value) {
                    let module_var = self.relative_module_var(&source.value);
                    match namespace {
                        Some(ModuleExportName::Identifier(identifier)) => {
                            self.register_export(&identifier.name, module_var);
                        }
                        Some(ModuleExportName::String(string)) => {
                            self.register_export(&string.value, module_var);
                        }
                        None => {
                            if let Some(bundle) = &mut self.bundle {
                                bundle.exports.push(BundleExport::Star(module_var));
                            }
                        }
                    }
                }
            }
        }
    }

    fn emit_export_bundle_or_esm(&mut self, declaration: &ExportDeclaration) {
        match &declaration.kind {
            ExportKind::Named {
                specifiers, source, ..
            } => {
                let Some(source) = source else {
                    return;
                };
                let mut parts = Vec::new();
                for specifier in specifiers {
                    if specifier.is_type_only {
                        continue;
                    }
                    let Some(local) = specifier.local.as_identifier() else {
                        continue;
                    };
                    let exported = match &specifier.exported {
                        Some(ModuleExportName::Identifier(identifier)) => identifier.name.clone(),
                        Some(ModuleExportName::String(string)) => string.value.clone(),
                        None => local.name.clone(),
                    };
                    parts.push(format!("{} as {exported}", local.name));
                }
                if !parts.is_empty() {
                    self.line(&format!(
                        "export {{ {} }} from {};",
                        parts.join(", "),
                        js_string(&source.value)
                    ));
                }
            }
            ExportKind::All {
                namespace, source, ..
            } => match namespace {
                Some(ModuleExportName::Identifier(identifier)) => {
                    self.line(&format!(
                        "export * as {} from {};",
                        identifier.name,
                        js_string(&source.value)
                    ));
                }
                _ => {
                    self.line(&format!("export * from {};", js_string(&source.value)));
                }
            },
            ExportKind::DefaultDeclaration(inner) => {
                if let StatementKind::Function(function) = &inner.kind {
                    self.emit_function(function, false);
                    self.line(&format!("export default {};", function.name.name));
                } else if let StatementKind::Class(class) = &inner.kind {
                    self.emit_class_declaration(class, false);
                    self.line(&format!("export default {};", class.name.name));
                } else {
                    self.unsupported(declaration.span, "默认导出");
                }
            }
            ExportKind::DefaultExpression(expression) => {
                let value = self.emit_expression(expression);
                self.line(&format!("export default {value};"));
            }
            _ => {}
        }
    }

    fn emit_export(&mut self, declaration: &ExportDeclaration) {
        if self.bundle.is_some() {
            self.emit_bundle_export(declaration);
            return;
        }
        match &declaration.kind {
            ExportKind::Declaration(inner) => {
                if crate::is_compile_time_statement(inner) {
                    return;
                }
                match &inner.kind {
                    StatementKind::Function(function) => self.emit_function(function, true),
                    StatementKind::Variable(variable) => self.emit_variable(variable, true),
                    StatementKind::Class(class) => self.emit_class_declaration(class, true),
                    StatementKind::Enum(enumeration) => self.emit_enum(enumeration, true),
                    StatementKind::Namespace(namespace) => {
                        self.emit_namespace(namespace, None, true, None)
                    }
                    other => self.unsupported(
                        declaration.span,
                        format!("导出该声明（\u{60}{}\u{60}）", statement_kind_name(other)),
                    ),
                }
            }
            ExportKind::Named {
                is_type_only: true, ..
            }
            | ExportKind::All {
                is_type_only: true, ..
            } => {}
            ExportKind::Named {
                specifiers, source, ..
            } if source.is_none() => {
                let mut parts = Vec::new();
                for specifier in specifiers {
                    if specifier.is_type_only {
                        continue;
                    }
                    let Some(local) = specifier.local.as_identifier() else {
                        self.unsupported(declaration.span, "以字符串命名的导出项");
                        continue;
                    };
                    if self.compile_time_names.contains(&local.name) {
                        // A local macro, type, interface or annotation has no
                        // runtime export.
                        continue;
                    }
                    if reserved_word(&local.name) {
                        self.reserved_reference(local.span, &local.name);
                    }
                    let exported = match &specifier.exported {
                        Some(ModuleExportName::Identifier(identifier)) => {
                            Some(identifier.name.clone())
                        }
                        Some(ModuleExportName::String(string)) => Some(string.value.clone()),
                        None => None,
                    };
                    match exported {
                        Some(exported) if exported != local.name => {
                            parts.push(format!("{} as {exported}", local.name));
                        }
                        _ => parts.push(local.name.clone()),
                    }
                }
                if !parts.is_empty() {
                    self.line(&format!("export {{ {} }};", parts.join(", ")));
                }
            }
            ExportKind::Named { .. }
            | ExportKind::All { .. }
            | ExportKind::DefaultDeclaration(_)
            | ExportKind::DefaultExpression(_) => {
                self.emit_export_bundle_or_esm(declaration);
            }
        }
    }

    fn emit_function(&mut self, declaration: &FunctionDeclaration, exported: bool) {
        self.check_binding_name(&declaration.name);
        if self.overload_slot(declaration) == Some(0) {
            self.emit_overload_wrapper(declaration, exported);
        }
        let function_name = self.overload_implementation_name(declaration);
        let type_params: Vec<String> = declaration
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect();
        let has_type_params = !type_params.is_empty();
        if has_type_params {
            self.fn_type_params.push(type_params);
        }
        self.return_types.push(declaration.return_type.clone());
        let parameters = self.emit_parameters(&declaration.parameters, false);
        let mut function_scope = BTreeSet::new();
        collect_parameter_names(&declaration.parameters, &mut function_scope);
        collect_declared_names(&declaration.body.statements, &mut function_scope);
        let prefix = if exported && self.overload_slot(declaration).is_none() {
            "export "
        } else {
            ""
        };
        if declaration.is_generator {
            let inner_async = if declaration.is_async { "async " } else { "" };
            let wrapper = if declaration.is_async {
                self.need(ASYNC_GEN)
            } else {
                self.need(GEN)
            };
            self.line(&format!(
                "{prefix}function {function_name}({parameters}) {{",
            ));
            self.indent += 1;
            self.push_local_scope(function_scope);
            for parameter in &declaration.parameters {
                self.register_length_receiver(
                    &parameter.pattern,
                    parameter.is_rest
                        || parameter
                            .type_node
                            .as_ref()
                            .is_some_and(|type_node| self.type_has_intrinsic_length(type_node)),
                );
                self.register_size_receiver(
                    &parameter.pattern,
                    parameter
                        .type_node
                        .as_ref()
                        .is_some_and(|type_node| self.type_has_intrinsic_size(type_node)),
                );
            }
            let captured = self.capture(self.indent + 1, |this| {
                let saved = this.match_yield;
                this.match_yield = false;
                this.emit_statement_list(&declaration.body.statements, false);
                this.match_yield = saved;
            });
            let inner_name = self.fresh("__tsp_generator");
            self.line(&format!(
                "const {inner_name} = ({inner_async}function* () {{\n{captured}{}}})();",
                "  ".repeat(self.indent)
            ));
            self.line(&format!("return {wrapper}({inner_name});"));
            self.pop_local_scope();
            self.indent -= 1;
            self.line("}");
            if has_type_params {
                self.fn_type_params.pop();
            }
            self.return_types.pop();
            return;
        }
        let async_prefix = if declaration.is_async { "async " } else { "" };
        self.line(&format!(
            "{prefix}{async_prefix}function {function_name}({parameters}) {{",
        ));
        self.indent += 1;
        self.push_local_scope(function_scope);
        for parameter in &declaration.parameters {
            self.register_length_receiver(
                &parameter.pattern,
                parameter.is_rest
                    || parameter
                        .type_node
                        .as_ref()
                        .is_some_and(|type_node| self.type_has_intrinsic_length(type_node)),
            );
            self.register_size_receiver(
                &parameter.pattern,
                parameter
                    .type_node
                    .as_ref()
                    .is_some_and(|type_node| self.type_has_intrinsic_size(type_node)),
            );
        }
        let saved = self.match_yield;
        self.match_yield = false;
        self.emit_statement_list(&declaration.body.statements, false);
        self.match_yield = saved;
        self.pop_local_scope();
        self.indent -= 1;
        self.line("}");
        if has_type_params {
            self.fn_type_params.pop();
        }
        self.return_types.pop();
    }

    fn emit_parameters(&mut self, parameters: &[Parameter], allow_modifiers: bool) -> String {
        let mut rendered = Vec::new();
        for parameter in parameters {
            if !allow_modifiers && !parameter.modifiers.is_empty() {
                self.unsupported(parameter.span, "参数可见性修饰符");
            }
            let pattern = self.emit_binding_pattern(&parameter.pattern);
            if parameter.is_rest {
                rendered.push(format!("...{pattern}"));
                continue;
            }
            let mut item = pattern;
            if let Some(default_value) = &parameter.default_value {
                let value = match parameter.type_node.as_ref() {
                    Some(type_node) => self.emit_expression_for_type(default_value, type_node),
                    None => self.emit_expression(default_value),
                };
                item.push_str(&format!(" = {value}"));
            }
            rendered.push(item);
        }
        rendered.join(", ")
    }

    fn emit_binding_pattern(&mut self, pattern: &BindingPattern) -> String {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.check_binding_name(identifier);
                identifier.name.clone()
            }
            BindingPattern::Array(array) => {
                let mut parts = Vec::new();
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            let mut rendered = self.emit_binding_pattern(pattern);
                            if let Some(default_value) = default_value {
                                let value = self.emit_expression(default_value);
                                rendered.push_str(&format!(" = {value}"));
                            }
                            parts.push(rendered);
                        }
                        ArrayBindingElement::Hole(_) => parts.push(String::new()),
                        ArrayBindingElement::Rest(rest) => {
                            parts.push(format!("...{}", self.emit_binding_pattern(&rest.pattern)));
                        }
                    }
                }
                let mut joined = String::new();
                for (index, part) in parts.iter().enumerate() {
                    if index > 0 {
                        joined.push_str(", ");
                    }
                    joined.push_str(part);
                }
                if let Some(last) = array.elements.last() {
                    if matches!(last, ArrayBindingElement::Hole(_)) {
                        joined.push(',');
                    }
                }
                format!("[{joined}]")
            }
        }
    }

    fn emit_variable(&mut self, declaration: &VariableStatement, exported: bool) {
        let keyword = match declaration.kind {
            VariableKind::Let => "let",
            VariableKind::Const => "const",
        };
        let prefix = if exported { "export " } else { "" };
        for declarator in &declaration.declarations {
            let pattern = self.emit_binding_pattern(&declarator.pattern);
            self.register_length_receiver(
                &declarator.pattern,
                declarator
                    .type_node
                    .as_ref()
                    .is_some_and(|type_node| self.type_has_intrinsic_length(type_node))
                    || declarator
                        .initializer
                        .as_ref()
                        .is_some_and(|expression| self.expression_has_intrinsic_length(expression)),
            );
            self.register_size_receiver(
                &declarator.pattern,
                declarator
                    .type_node
                    .as_ref()
                    .is_some_and(|type_node| self.type_has_intrinsic_size(type_node))
                    || declarator
                        .initializer
                        .as_ref()
                        .is_some_and(|expression| self.expression_has_intrinsic_size(expression)),
            );
            match &declarator.initializer {
                Some(initializer) => {
                    let value = match declarator.type_node.as_ref() {
                        Some(type_node) => self.emit_expression_for_type(initializer, type_node),
                        None => self.emit_expression(initializer),
                    };
                    self.line(&format!("{prefix}{keyword} {pattern} = {value};"));
                }
                None => {
                    if declaration.kind == VariableKind::Const {
                        self.unsupported(declarator.span, "没有初始化器的 const 声明");
                    } else if matches!(declarator.pattern, BindingPattern::Identifier(_)) {
                        self.line(&format!("{prefix}{keyword} {pattern};"));
                    } else {
                        self.unsupported(declarator.span, "没有初始化器的解构声明");
                    }
                }
            }
        }
    }

    fn render_variable_inline(&mut self, declaration: &VariableStatement) -> String {
        let keyword = match declaration.kind {
            VariableKind::Let => "let",
            VariableKind::Const => "const",
        };
        let mut parts = Vec::new();
        for declarator in &declaration.declarations {
            let pattern = self.emit_binding_pattern(&declarator.pattern);
            match &declarator.initializer {
                Some(initializer) => {
                    let value = match declarator.type_node.as_ref() {
                        Some(type_node) => self.emit_expression_for_type(initializer, type_node),
                        None => self.emit_expression(initializer),
                    };
                    parts.push(format!("{pattern} = {value}"));
                }
                None => parts.push(pattern),
            }
        }
        format!("{keyword} {}", parts.join(", "))
    }

    fn emit_return(&mut self, statement: &ReturnStatement) {
        match &statement.argument {
            Some(argument) => {
                let return_type = self
                    .return_types
                    .last()
                    .and_then(|type_node| type_node.as_ref())
                    .cloned();
                let value = match return_type.as_ref() {
                    Some(type_node) => self.emit_expression_for_type(argument, type_node),
                    None => self.emit_expression(argument),
                };
                self.line(&format!("return {value};"));
            }
            None => self.line("return;"),
        }
    }

    fn emit_expression_for_type(
        &mut self,
        expression: &Expression,
        type_node: &TypeNode,
    ) -> String {
        let target = match &type_node.kind {
            TypeNodeKind::Named { name, .. } => name.name.clone(),
            TypeNodeKind::Qualified { name, .. } => name
                .segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
            _ => String::new(),
        };
        let ExpressionKind::IntLiteral(text) = &expression.kind else {
            return self.emit_expression(expression);
        };
        let literal = text.replace('_', "");
        let global = self.need(GLOBAL);
        if matches!(target.as_str(), "Float" | "float") {
            return format!("{global}.Number({literal})");
        }
        if target == "Float.Float32" {
            let std = self.need(STD);
            return format!("{std}.Math.fround({global}.Number({literal}))");
        }
        self.emit_expression(expression)
    }

    fn emit_if(&mut self, statement: &IfStatement) {
        let condition = self.emit_expression(&statement.condition);
        self.line(&format!("if ({condition}) {{"));
        self.indent += 1;
        self.emit_embedded_statement(&statement.then_branch);
        self.indent -= 1;
        match &statement.else_branch {
            Some(else_branch) => {
                self.line("} else {");
                self.indent += 1;
                self.emit_embedded_statement(else_branch);
                self.indent -= 1;
                self.line("}");
            }
            None => self.line("}"),
        }
    }

    fn emit_embedded_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Block(block) => self.emit_statement_list(&block.statements, false),
            _ => self.emit_statement(statement),
        }
    }

    fn emit_while(&mut self, statement: &WhileStatement) {
        let condition = self.emit_expression(&statement.condition);
        self.line(&format!("while ({condition}) {{"));
        self.indent += 1;
        self.emit_embedded_statement(&statement.body);
        self.indent -= 1;
        self.line("}");
    }

    fn emit_do_while(&mut self, statement: &DoWhileStatement) {
        self.line("do {");
        self.indent += 1;
        self.emit_embedded_statement(&statement.body);
        self.indent -= 1;
        let condition = self.emit_expression(&statement.condition);
        self.line(&format!("}} while ({condition});"));
    }

    fn emit_for(&mut self, statement: &ForStatement) {
        let initializer = match &statement.initializer {
            Some(ForInitializer::Variable(variable)) => self.render_variable_inline(variable),
            Some(ForInitializer::Expression(expression)) => self.emit_expression(expression),
            None => String::new(),
        };
        let condition = statement
            .condition
            .as_ref()
            .map(|item| self.emit_expression(item))
            .unwrap_or_default();
        let update = statement
            .update
            .as_ref()
            .map(|item| self.emit_expression(item))
            .unwrap_or_default();
        self.line(&format!("for ({initializer}; {condition}; {update}) {{"));
        self.indent += 1;
        self.emit_embedded_statement(&statement.body);
        self.indent -= 1;
        self.line("}");
    }

    fn emit_for_in(&mut self, statement: &ForInStatement) {
        let binding = match &statement.binding {
            ForEachBinding::Variable(variable) => self.render_variable_inline(variable),
            ForEachBinding::Expression(expression) => self.emit_expression(expression),
        };
        let expression = self.emit_expression(&statement.expression);
        self.line(&format!("for ({binding} in {expression}) {{"));
        self.indent += 1;
        self.emit_embedded_statement(&statement.body);
        self.indent -= 1;
        self.line("}");
    }

    fn emit_for_of(&mut self, statement: &ForOfStatement) {
        let binding = match &statement.binding {
            ForEachBinding::Variable(variable) => self.render_variable_inline(variable),
            ForEachBinding::Expression(expression) => self.emit_expression(expression),
        };
        let expression = self.emit_expression(&statement.expression);
        self.need(STD);
        let (prefix, iterable) = if statement.is_await {
            let iter = self.need(ASYNC_ITER);
            ("for await", format!("{iter}({expression})"))
        } else {
            let iter = self.need(ITER);
            ("for", format!("{iter}({expression})"))
        };
        self.line(&format!("{prefix} ({binding} of {iterable}) {{"));
        self.indent += 1;
        self.emit_embedded_statement(&statement.body);
        self.indent -= 1;
        self.line("}");
    }

    fn emit_block(&mut self, block: &BlockStatement) {
        self.line("{");
        self.indent += 1;
        self.emit_statement_list(&block.statements, false);
        self.indent -= 1;
        self.line("}");
    }

    fn emit_try(&mut self, statement: &TryStatement) {
        self.line("try {");
        self.indent += 1;
        self.emit_statement_list(&statement.body.statements, false);
        self.indent -= 1;
        let has_catches = !statement.catch_clauses.is_empty();
        if has_catches {
            let error = self.fresh("__tsp_error");
            self.line(&format!("}} catch ({error}) {{"));
            self.indent += 1;
            let is_trap = self.need(IS_TRAP);
            self.line(&format!("if ({is_trap}({error})) throw {error};"));
            let caught = self.fresh("__tsp_caught");
            self.line(&format!("let {caught} = false;"));
            for clause in &statement.catch_clauses {
                self.emit_catch_clause(clause, &error, &caught);
            }
            self.line(&format!("if (!{caught}) throw {error};"));
            self.indent -= 1;
            if let Some(finally_body) = &statement.finally_body {
                self.line("} finally {");
                self.indent += 1;
                self.emit_statement_list(&finally_body.statements, false);
                self.indent -= 1;
                self.line("}");
            } else {
                self.line("}");
            }
        } else if let Some(finally_body) = &statement.finally_body {
            self.line("} finally {");
            self.indent += 1;
            self.emit_statement_list(&finally_body.statements, false);
            self.indent -= 1;
            self.line("}");
        } else {
            self.line("}");
        }
    }

    fn emit_catch_clause(&mut self, clause: &CatchClause, error: &str, caught: &str) {
        let Some(parameter) = &clause.parameter else {
            self.line("if (true) {");
            self.indent += 1;
            self.line(&format!("{caught} = true;"));
            self.emit_statement_list(&clause.body.statements, false);
            self.indent -= 1;
            self.line("}");
            return;
        };
        let compiled = if let Some(pattern) = &parameter.pattern {
            self.compile_pattern(pattern, error)
        } else {
            let mut conditions = Vec::new();
            if let Some(type_node) = &parameter.type_node {
                let check = self.emit_type_check(type_node, error);
                conditions.push(check);
            }
            self.check_binding_name(&parameter.name);
            CompiledPattern {
                condition: join_and(&conditions),
                bindings: vec![(parameter.name.name.clone(), error.to_owned())],
            }
        };
        let condition = if compiled.condition.is_empty() {
            "true".to_owned()
        } else {
            compiled.condition
        };
        self.line(&format!("if (!{caught} && ({condition})) {{"));
        self.indent += 1;
        for (name, value) in &compiled.bindings {
            self.line(&format!("const {name} = {value};"));
        }
        match &parameter.guard {
            Some(guard) => {
                let guard_expression = self.emit_expression(guard);
                self.line(&format!("if ({guard_expression}) {{"));
                self.indent += 1;
                self.line(&format!("{caught} = true;"));
                self.emit_statement_list(&clause.body.statements, false);
                self.indent -= 1;
                self.line("}");
            }
            None => {
                self.line(&format!("{caught} = true;"));
                self.emit_statement_list(&clause.body.statements, false);
            }
        }
        self.indent -= 1;
        self.line("}");
    }

    fn emit_class_declaration(&mut self, declaration: &ClassDeclaration, exported: bool) {
        self.check_binding_name(&declaration.name);
        let value = self.emit_class_value(
            Some(&declaration.name.name),
            &declaration.type_parameters,
            declaration.extends.as_ref(),
            &declaration.implements,
            &declaration.members,
        );
        let prefix = if exported { "export " } else { "" };
        self.line(&format!(
            "{prefix}const {} = {value};",
            declaration.name.name
        ));
    }

    fn emit_class_value(
        &mut self,
        name: Option<&str>,
        type_parameters: &[TypeParameter],
        extends: Option<&ClassHeritage>,
        implements: &[TypeNode],
        members: &[ClassMember],
    ) -> String {
        let outer = self.indent;
        let class_holder = self.fresh("__tsp_class");
        let name_clause = match name {
            Some(name) => format!(" {name}"),
            None => String::new(),
        };
        let extends_clause = match extends {
            Some(heritage) => {
                let base = match heritage {
                    ClassHeritage::Type(type_node) => self.render_heritage_type(type_node),
                    ClassHeritage::Expression(expression) => self.emit_expression(expression),
                };
                format!(" extends {base}")
            }
            None => String::new(),
        };
        let is_derived = extends.is_some();

        let mut generator_methods: Vec<(String, bool, bool)> = Vec::new();
        let mut overridden: BTreeSet<String> = BTreeSet::new();
        for member in members {
            match &member.kind {
                ClassMemberKind::Method(method) => {
                    if let Some(text) = class_member_name_text(&method.name) {
                        overridden.insert(text.clone());
                        if method.is_generator {
                            generator_methods.push((
                                text,
                                method.modifiers.is_static,
                                method.is_async,
                            ));
                        }
                    }
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(text) = class_member_name_text(&accessor.name) {
                        overridden.insert(text);
                    }
                }
                ClassMemberKind::Field(field) => {
                    if let Some(text) = class_member_name_text(&field.name) {
                        overridden.insert(text);
                    }
                }
                _ => {}
            }
        }
        let defaults = self.interfaces.defaults_for(implements, &overridden);
        let iface_names = self.interfaces.expand_interface_names(implements);
        let class_params: Vec<String> = type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect();
        let has_class_params = !class_params.is_empty();
        if has_class_params {
            self.class_type_params.push(class_params);
        }

        let inner = self.capture(outer + 1, |this| {
            this.line(&format!(
                "const {class_holder} = class{name_clause}{extends_clause} {{"
            ));
            this.indent += 1;
            this.emit_class_members(members, is_derived);
            this.indent -= 1;
            this.line("};");
            this.emit_interface_defaults(&class_holder, &defaults);
            if !iface_names.is_empty() {
                let global = this.need(GLOBAL);
                let ifaces = this.need(IFACES);
                let listed: Vec<String> = iface_names.iter().map(|name| js_string(name)).collect();
                this.line(&format!(
                    "(function () {{ const own = new {global}.Set([{list}]); let base = {global}.Object.getPrototypeOf({class_holder}.prototype); while (base && base[{ifaces}]) {{ for (const item of base[{ifaces}]) own.add(item); base = {global}.Object.getPrototypeOf(base); }} {global}.Object.defineProperty({class_holder}.prototype, {ifaces}, {{ value: own, configurable: true }}); }})();",
                    list = listed.join(", ")
                ));
            }
            for (method_name, is_static, is_async) in &generator_methods {
                let target = if *is_static {
                    format!("{class_holder}[{}]", js_string(method_name))
                } else {
                    format!("{class_holder}.prototype[{}]", js_string(method_name))
                };
                let wrapper = if *is_async {
                    this.need(ASYNC_GEN)
                } else {
                    this.need(GEN)
                };
                let original = this.fresh("__tsp_original");
                this.line(&format!(
                    "(function ({original}) {{ {target} = function (...__tsp_args) {{ return {wrapper}({original}.apply(this, __tsp_args)); }}; }})({target});"
                ));
            }
            let global = this.need(GLOBAL);
            let get_targs = this.need(GET_TARGS);
            let targs_sym = this.need(TARGS_SYM);
            let proxy_this = this.fresh("__tsp_proxy_this");
            let proxy_args = this.fresh("__tsp_proxy_args");
            this.line(&format!(
                "return new Proxy({class_holder}, {{ apply(__tsp_proxy_target, {proxy_this}, {proxy_args}) {{ const instance = {global}.Reflect.construct({class_holder}, {proxy_args}); const targs = {get_targs}(\"class\"); if (targs) instance[{targs_sym}] = targs; return instance; }}, construct(target, args, newTarget) {{ const instance = {global}.Reflect.construct(target, args, newTarget); const targs = {get_targs}(\"class\"); if (targs) instance[{targs_sym}] = targs; return instance; }} }});"
            ));
        });

        if has_class_params {
            self.class_type_params.pop();
        }
        format!("(() => {{\n{inner}{}}})()", "  ".repeat(outer))
    }

    fn render_heritage_type(&mut self, type_node: &TypeNode) -> String {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => self.render_identifier(&name.name),
            TypeNodeKind::Qualified { name, .. } => name
                .segments
                .iter()
                .map(|segment| segment.name.clone())
                .collect::<Vec<_>>()
                .join("."),
            TypeNodeKind::Parenthesized(inner) => self.render_heritage_type(inner),
            _ => "void 0".to_owned(),
        }
    }

    fn emit_class_members(&mut self, members: &[ClassMember], is_derived: bool) {
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    if field.modifiers.is_abstract {
                        continue;
                    }
                    let static_prefix = if field.modifiers.is_static {
                        "static "
                    } else {
                        ""
                    };
                    let name = self.emit_member_name(&field.name);
                    match &field.initializer {
                        Some(initializer) => {
                            let value = match field.type_node.as_ref() {
                                Some(type_node) => {
                                    self.emit_expression_for_type(initializer, type_node)
                                }
                                None => self.emit_expression(initializer),
                            };
                            self.line(&format!("{static_prefix}{name} = {value};"));
                        }
                        None => self.line(&format!("{static_prefix}{name};")),
                    }
                }
                ClassMemberKind::Method(method) => {
                    if method.modifiers.is_abstract {
                        continue;
                    }
                    let static_prefix = if method.modifiers.is_static {
                        "static "
                    } else {
                        ""
                    };
                    let async_prefix = if method.is_async { "async " } else { "" };
                    let generator_prefix = if method.is_generator { "*" } else { "" };
                    let name = self.emit_member_name(&method.name);
                    let parameters = self.emit_parameters(&method.parameters, false);
                    self.line(&format!(
                        "{static_prefix}{async_prefix}{generator_prefix}{name}({parameters}) {{"
                    ));
                    self.indent += 1;
                    self.return_types.push(method.return_type.clone());
                    let saved = self.match_yield;
                    self.match_yield = false;
                    self.emit_statement_list(&method.body.statements, false);
                    self.match_yield = saved;
                    self.return_types.pop();
                    self.indent -= 1;
                    self.line("}");
                }
                ClassMemberKind::Getter(accessor) => {
                    if let Some(body) = &accessor.body {
                        let static_prefix = if accessor.modifiers.is_static {
                            "static "
                        } else {
                            ""
                        };
                        let name = self.emit_member_name(&accessor.name);
                        self.line(&format!("{static_prefix}get {name}() {{"));
                        self.indent += 1;
                        self.return_types.push(accessor.return_type.clone());
                        let saved = self.match_yield;
                        self.match_yield = false;
                        self.emit_statement_list(&body.statements, false);
                        self.match_yield = saved;
                        self.return_types.pop();
                        self.indent -= 1;
                        self.line("}");
                    }
                }
                ClassMemberKind::Setter(accessor) => {
                    if let Some(body) = &accessor.body {
                        let static_prefix = if accessor.modifiers.is_static {
                            "static "
                        } else {
                            ""
                        };
                        let name = self.emit_member_name(&accessor.name);
                        let parameters = self.emit_parameters(&accessor.parameters, false);
                        self.line(&format!("{static_prefix}set {name}({parameters}) {{"));
                        self.indent += 1;
                        self.return_types.push(accessor.return_type.clone());
                        let saved = self.match_yield;
                        self.match_yield = false;
                        self.emit_statement_list(&body.statements, false);
                        self.match_yield = saved;
                        self.return_types.pop();
                        self.indent -= 1;
                        self.line("}");
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    let parameters = self.emit_parameters(&constructor.parameters, true);
                    let mut assignments = Vec::new();
                    for parameter in &constructor.parameters {
                        if parameter.modifiers.is_empty() {
                            continue;
                        }
                        if let BindingPattern::Identifier(identifier) = &parameter.pattern {
                            assignments
                                .push(format!("this.{} = {};", identifier.name, identifier.name));
                        }
                    }
                    self.line(&format!("constructor({parameters}) {{"));
                    self.indent += 1;
                    let saved = self.match_yield;
                    self.match_yield = false;
                    if assignments.is_empty() {
                        self.emit_statement_list(&constructor.body.statements, false);
                    } else if is_derived {
                        let super_index =
                            constructor.body.statements.iter().position(|statement| {
                                matches!(
                                    &statement.kind,
                                    StatementKind::Expression(expression)
                                        if matches!(
                                            &expression.expression.kind,
                                            ExpressionKind::Call { callee, .. }
                                                if matches!(callee.kind, ExpressionKind::Super)
                                        )
                                )
                            });
                        match super_index {
                            Some(index) => {
                                self.emit_statement_list(
                                    &constructor.body.statements[..=index],
                                    false,
                                );
                                for assignment in &assignments {
                                    self.line(assignment);
                                }
                                self.emit_statement_list(
                                    &constructor.body.statements[index + 1..],
                                    false,
                                );
                            }
                            None => {
                                for assignment in &assignments {
                                    self.line(assignment);
                                }
                                self.emit_statement_list(&constructor.body.statements, false);
                            }
                        }
                    } else {
                        for assignment in &assignments {
                            self.line(assignment);
                        }
                        self.emit_statement_list(&constructor.body.statements, false);
                    }
                    self.match_yield = saved;
                    self.indent -= 1;
                    self.line("}");
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.line("static {");
                    self.indent += 1;
                    let saved = self.match_yield;
                    self.match_yield = false;
                    self.emit_statement_list(&block.body.statements, false);
                    self.match_yield = saved;
                    self.indent -= 1;
                    self.line("}");
                }
                ClassMemberKind::IndexSignature(_) => {}
            }
        }
    }

    fn emit_member_name(&mut self, name: &MemberName) -> String {
        match name {
            MemberName::Identifier(identifier) => identifier.name.clone(),
            MemberName::String(string) => js_string(&string.value),
            MemberName::Number { text, .. } => format!("[{text}]"),
            MemberName::Computed(expression) => {
                let value = self.emit_expression(expression);
                format!("[{value}]")
            }
        }
    }

    fn emit_interface_defaults(&mut self, class_expr: &str, defaults: &[DefaultMember]) {
        for member in defaults {
            let key = js_string(&member.name);
            if member.kind != DefaultMemberKind::Method {
                continue;
            }
            let parameters = self.emit_parameters(&member.declaration.parameters, false);
            let async_prefix = if member.declaration.is_async {
                "async "
            } else {
                ""
            };
            self.line(&format!("if (!({key} in {class_expr}.prototype)) {{"));
            self.indent += 1;
            self.line(&format!(
                "Object.defineProperty({class_expr}.prototype, {key}, {{ writable: true, configurable: true, value: {async_prefix}function({parameters}) {{"
            ));
            self.indent += 1;
            let saved = self.match_yield;
            self.match_yield = false;
            self.return_types
                .push(member.declaration.return_type.clone());
            if let Some(body) = &member.declaration.body {
                self.emit_statement_list(&body.statements, false);
            }
            self.return_types.pop();
            self.match_yield = saved;
            self.indent -= 1;
            self.line("} });");
            self.indent -= 1;
            self.line("}");
        }
    }

    fn emit_enum(&mut self, declaration: &EnumDeclaration, exported: bool) {
        self.check_binding_name(&declaration.name);
        let prefix = if exported { "export " } else { "" };
        match declaration.category() {
            EnumCategory::Tagged => {
                let variant = self.need(VARIANT);
                self.line(&format!(
                    "{prefix}const {} = Object.freeze({{",
                    declaration.name.name
                ));
                self.indent += 1;
                for member in &declaration.members {
                    let fields = member
                        .fields
                        .as_ref()
                        .map(|fields| {
                            fields
                                .iter()
                                .map(|field| js_string(&field.name.name))
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    self.line(&format!(
                        "{}: {variant}({}, {}, [{}]),",
                        member.name.name,
                        js_string(&declaration.name.name),
                        js_string(&member.name.name),
                        fields
                    ));
                }
                self.indent -= 1;
                self.line("});");
            }
            _ => {
                let enum_object = self.fresh("__tsp_enum");
                let next = self.fresh("__tsp_enum_next");
                self.line(&format!(
                    "{prefix}const {} = (() => {{",
                    declaration.name.name
                ));
                self.indent += 1;
                self.line(&format!("const {enum_object} = {{}};"));
                self.line(&format!("let {next} = 0n;"));
                for member in &declaration.members {
                    match &member.initializer {
                        Some(initializer) => {
                            let value = self.emit_expression(initializer);
                            self.line(&format!("{enum_object}.{} = {value};", member.name.name));
                            self.line(&format!(
                                "{next} = typeof {enum_object}.{} === \"bigint\" ? {enum_object}.{} + 1n : typeof {enum_object}.{} === \"number\" ? {enum_object}.{} + 1 : void 0;",
                                member.name.name,
                                member.name.name,
                                member.name.name,
                                member.name.name
                            ));
                        }
                        None => {
                            self.line(&format!("{enum_object}.{} = {next};", member.name.name));
                            self.line(&format!(
                                "{next} = typeof {next} === \"bigint\" ? {next} + 1n : {next} + 1;"
                            ));
                        }
                    }
                }
                self.line(&format!("return Object.freeze({enum_object});"));
                self.indent -= 1;
                self.line("})();");
            }
        }
    }

    fn emit_namespace(
        &mut self,
        declaration: &NamespaceDeclaration,
        context: Option<&str>,
        exported: bool,
        parent_key: Option<&str>,
    ) {
        let segments: Vec<String> = declaration
            .name
            .segments
            .iter()
            .map(|segment| segment.name.clone())
            .collect();
        if segments.is_empty() {
            return;
        }
        let namespace_key = match parent_key {
            Some(parent) => format!("{parent}.{}", segments.join(".")),
            None => segments.join("."),
        };
        let mut target = if let Some(parent) = context {
            let first = &segments[0];
            let object = self.fresh("__tsp_namespace");
            self.line(&format!(
                "const {first} = (({object}) => {{ return {object} === void 0 ? ({parent}.{first} = {{}}) : {object}; }})({parent}.{first});"
            ));
            self.line(&format!(
                "if ({parent}.{first} === void 0) {{ {parent}.{first} = {first}; }}"
            ));
            first.clone()
        } else {
            let root = segments[0].clone();
            if !self.declared_namespaces.contains(&root) && !self.existing_values.contains(&root) {
                let prefix = if exported { "export " } else { "" };
                self.line(&format!("{prefix}const {root} = {{}};"));
                self.declared_namespaces.insert(root.clone());
            }
            root
        };
        for segment in &segments[1..] {
            let next = format!("{target}.{segment}");
            self.line(&format!("if ({next} === void 0) {{ {next} = {{}}; }}"));
            target = next;
        }
        let prior_members = self
            .namespace_members
            .get(&namespace_key)
            .cloned()
            .unwrap_or_default();
        self.namespace_scopes.push(NamespaceScope {
            target: target.clone(),
            members: prior_members,
        });
        let mut block_names = BTreeSet::new();
        collect_declared_names(&declaration.body, &mut block_names);
        self.push_local_scope(block_names);
        self.line("(function () {");
        self.indent += 1;
        self.emit_namespace_body(&declaration.body, &target, &namespace_key);
        self.indent -= 1;
        self.line("})();");
        self.pop_local_scope();
        self.namespace_scopes.pop();
        let mut exported_names = BTreeSet::new();
        collect_exported_names(&declaration.body, &mut exported_names);
        self.namespace_members
            .entry(namespace_key)
            .or_default()
            .extend(exported_names);
    }

    fn emit_namespace_body(&mut self, statements: &[Statement], target: &str, namespace_key: &str) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(inner) => {
                        if crate::is_compile_time_statement(inner) {
                            continue;
                        }
                        self.emit_namespace_export(inner, target, namespace_key);
                    }
                    ExportKind::Named {
                        is_type_only: true, ..
                    }
                    | ExportKind::All {
                        is_type_only: true, ..
                    } => {}
                    _ => {
                        self.unsupported(export.span, "命名空间内的该导出形式");
                    }
                },
                StatementKind::Interface(_)
                | StatementKind::TypeAlias(_)
                | StatementKind::Annotation(_)
                | StatementKind::Macro(_)
                | StatementKind::DeclareGlobal(_) => {}
                StatementKind::Namespace(namespace) => {
                    self.emit_namespace(namespace, Some(target), false, Some(namespace_key));
                }
                _ => {
                    self.emit_statement(statement);
                }
            }
        }
    }

    fn emit_namespace_export(&mut self, statement: &Statement, target: &str, namespace_key: &str) {
        match &statement.kind {
            StatementKind::Function(function) => {
                self.emit_function(function, false);
                self.line(&format!(
                    "{target}.{} = {};",
                    function.name.name, function.name.name
                ));
            }
            StatementKind::Class(class) => {
                self.emit_class_declaration(class, false);
                self.line(&format!(
                    "{target}.{} = {};",
                    class.name.name, class.name.name
                ));
            }
            StatementKind::Enum(enumeration) => {
                self.emit_enum(enumeration, false);
                self.line(&format!(
                    "{target}.{} = {};",
                    enumeration.name.name, enumeration.name.name
                ));
            }
            StatementKind::Namespace(namespace) => {
                self.emit_namespace(namespace, Some(target), true, Some(namespace_key));
            }
            StatementKind::Variable(variable) => {
                self.emit_variable(variable, false);
                for declarator in &variable.declarations {
                    let mut names = Vec::new();
                    collect_binding_names(&declarator.pattern, &mut names);
                    for name in names {
                        let accessor = js_string(&name);
                        if variable.kind == VariableKind::Let {
                            let assigned = self.fresh("__tsp_assigned");
                            self.line(&format!(
                                "Object.defineProperty({target}, {accessor}, {{ enumerable: true, configurable: true, get() {{ return {name}; }}, set({assigned}) {{ {name} = {assigned}; }} }});"
                            ));
                        } else {
                            self.line(&format!(
                                "Object.defineProperty({target}, {accessor}, {{ enumerable: true, configurable: true, get() {{ return {name}; }} }});"
                            ));
                        }
                    }
                }
            }
            _ => {
                if !crate::is_compile_time_statement(statement) {
                    self.emit_statement(statement);
                }
            }
        }
    }

    fn emit_arrow(&mut self, arrow: &ArrowFunctionExpression) -> String {
        let parameters = self.emit_parameters(&arrow.parameters, false);
        let async_prefix = if arrow.is_async { "async " } else { "" };
        let mut arrow_scope = BTreeSet::new();
        collect_parameter_names(&arrow.parameters, &mut arrow_scope);
        if let ArrowFunctionBody::Block(block) = &arrow.body {
            collect_declared_names(&block.statements, &mut arrow_scope);
        }
        self.push_local_scope(arrow_scope);
        for parameter in &arrow.parameters {
            self.register_size_receiver(
                &parameter.pattern,
                parameter
                    .type_node
                    .as_ref()
                    .is_some_and(|type_node| self.type_has_intrinsic_size(type_node)),
            );
        }
        let rendered = match &arrow.body {
            ArrowFunctionBody::Expression(expression) => {
                let value = self.emit_expression(expression);
                format!("{async_prefix}({parameters}) => {value}")
            }
            ArrowFunctionBody::Block(block) => {
                let outer = self.indent;
                let body = self.capture(outer + 1, |this| {
                    let saved = this.match_yield;
                    this.match_yield = false;
                    this.emit_statement_list(&block.statements, true);
                    this.match_yield = saved;
                });
                format!(
                    "{async_prefix}({parameters}) => {{\n{body}{}}}",
                    "  ".repeat(outer)
                )
            }
        };
        self.pop_local_scope();
        rendered
    }

    fn emit_function_expression(&mut self, expression: &FunctionExpression) -> String {
        let parameters = self.emit_parameters(&expression.parameters, false);
        let outer = self.indent;
        let mut function_scope = BTreeSet::new();
        collect_parameter_names(&expression.parameters, &mut function_scope);
        collect_declared_names(&expression.body.statements, &mut function_scope);
        self.push_local_scope(function_scope);
        for parameter in &expression.parameters {
            self.register_length_receiver(
                &parameter.pattern,
                parameter.is_rest
                    || parameter
                        .type_node
                        .as_ref()
                        .is_some_and(|type_node| self.type_has_intrinsic_length(type_node)),
            );
            self.register_size_receiver(
                &parameter.pattern,
                parameter
                    .type_node
                    .as_ref()
                    .is_some_and(|type_node| self.type_has_intrinsic_size(type_node)),
            );
        }
        let wrapper = self.need(if expression.is_async { ASYNC_GEN } else { GEN });
        let body = self.capture(outer + 1, |this| {
            let saved = this.match_yield;
            this.match_yield = false;
            this.emit_statement_list(&expression.body.statements, false);
            this.match_yield = saved;
        });
        self.pop_local_scope();
        let inner_async = if expression.is_async { "async " } else { "" };
        let inner = self.fresh("__tsp_generator");
        format!(
            "(function({parameters}) {{\n\
             {}const {inner} = ({inner_async}function* () {{\n{body}{}}})();\n\
             {}return {wrapper}({inner});\n\
             {}}})",
            "  ".repeat(outer + 1),
            "  ".repeat(outer + 1),
            "  ".repeat(outer + 1),
            "  ".repeat(outer)
        )
    }

    fn emit_expression(&mut self, expression: &Expression) -> String {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                if reserved_word(&identifier.name) {
                    self.reserved_reference(identifier.span, &identifier.name);
                }
                if matches!(
                    identifier.name.as_str(),
                    "Int" | "Float" | "String" | "Boolean" | "RegExp"
                ) && !self.existing_values.contains(&identifier.name)
                    && !self.is_locally_bound(&identifier.name)
                {
                    let std = self.need(STD);
                    return format!("{std}.{}", identifier.name);
                }
                self.render_identifier(&identifier.name)
            }
            ExpressionKind::IntLiteral(text) => int_literal_text(text),
            ExpressionKind::FloatLiteral(text) => float_literal_text(text),
            ExpressionKind::StringLiteral(literal) => js_string(&literal.value),
            ExpressionKind::BooleanLiteral(value) => value.to_string(),
            ExpressionKind::NullLiteral => "null".to_owned(),
            ExpressionKind::UndefinedLiteral => "void 0".to_owned(),
            ExpressionKind::This => "this".to_owned(),
            ExpressionKind::Super => "super".to_owned(),
            ExpressionKind::ArrayLiteral(elements) => {
                let mut parts = Vec::with_capacity(elements.len());
                for (index, element) in elements.iter().enumerate() {
                    let rendered = match element {
                        ArrayElement::Expression(expression) => self.emit_expression(expression),
                        ArrayElement::Spread(spread) => {
                            format!("...{}", self.emit_expression(&spread.argument))
                        }
                        ArrayElement::Hole => String::new(),
                    };
                    parts.push(rendered);
                    if index + 1 == elements.len() && matches!(element, ArrayElement::Hole) {
                        parts.push(String::new());
                    }
                }
                format!("[{}]", parts.join(", "))
            }
            ExpressionKind::Parenthesized(inner) => {
                format!("({})", self.emit_expression(inner))
            }
            ExpressionKind::Unary { operator, operand } => {
                let operand = self.emit_expression(operand);
                let unop = self.need(UNOP);
                let op = match operator {
                    UnaryOperator::Negate => "-",
                    UnaryOperator::Positive => "+",
                    UnaryOperator::Not => "!",
                    UnaryOperator::BitwiseNot => "~",
                };
                format!("{unop}({}, {operand})", js_string(op))
            }
            ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                let target = self.emit_assignment_target(operand);
                let delta = match operator {
                    UpdateOperator::Increment => "1n",
                    UpdateOperator::Decrement => "-1n",
                };
                let int = self.need(INT);
                let old = self.fresh("__tsp_update_old");
                let result = if *prefix { target.clone() } else { old.clone() };
                format!(
                    "(() => {{ const {old} = {target}; {target} = {int}.update({target}, {delta}); return {result}; }})()"
                )
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let left = self.emit_expression(left);
                let right = self.emit_expression(right);
                let is_short_circuit = matches!(
                    operator,
                    BinaryOperator::LogicalAnd
                        | BinaryOperator::LogicalOr
                        | BinaryOperator::NullishCoalescing
                );
                if !is_short_circuit {
                    let binop = self.need(BINOP);
                    let op = binary_operator_text(*operator);
                    format!("{binop}({}, {left}, {right})", js_string(op))
                } else {
                    format!("({left} {} {right})", binary_operator_text(*operator))
                }
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                let value = self.emit_expression(value);
                let parameter = self.fresh("__tsp_is");
                let check = self.emit_type_check(type_node, &parameter);
                format!("(({parameter}) => {check})({value})")
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.emit_expression(condition);
                let when_true = self.emit_expression(when_true);
                let when_false = self.emit_expression(when_false);
                format!("({condition} ? {when_true} : {when_false})")
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                let value = self.emit_expression(value);
                let is_logical = matches!(
                    operator,
                    AssignmentOperator::LogicalAndAssign
                        | AssignmentOperator::LogicalOrAssign
                        | AssignmentOperator::NullishAssign
                );
                if !is_logical {
                    if let ExpressionKind::Index { object, index, .. } = &target.kind {
                        let object_text = self.emit_expression(object);
                        let index_text = self.emit_expression(index);
                        let index_get = self.need(INDEX_GET);
                        let index_set = self.need(INDEX_SET);
                        if *operator == AssignmentOperator::Assign {
                            return format!("{index_set}({object_text}, {index_text}, {value})");
                        }
                        if self.operators_enabled
                            || *operator == AssignmentOperator::UnsignedShiftRightAssign
                        {
                            let binop = self.need(BINOP);
                            let op = compound_operator_text(*operator);
                            return format!(
                                "{index_set}({object_text}, {index_text}, {binop}({}, {index_get}({object_text}, {index_text}), {value}))",
                                js_string(op)
                            );
                        }
                    }
                }
                if (self.operators_enabled
                    || *operator == AssignmentOperator::UnsignedShiftRightAssign)
                    && !is_logical
                    && *operator != AssignmentOperator::Assign
                {
                    let binop = self.need(BINOP);
                    let op = compound_operator_text(*operator);
                    let target_text = self.emit_assignment_target(target);
                    return format!(
                        "({target_text} = {binop}({}, {target_text}, {value}))",
                        js_string(op)
                    );
                }
                let target = self.emit_assignment_target(target);
                format!("({target} {} {value})", assignment_operator_text(*operator))
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional,
            } => {
                let callee_text = self.emit_expression(callee);
                let mut rendered = Vec::with_capacity(arguments.len() + 1);
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(argument) => {
                            rendered.push(self.emit_expression(argument));
                        }
                        CallArgument::Spread(spread) => {
                            rendered.push(format!("...{}", self.emit_expression(&spread.argument)));
                        }
                    }
                }
                if let Some(arrow) = trailing_closure {
                    let arrow_text = self.emit_arrow(arrow);
                    rendered.push(arrow_text);
                }
                let call = if *optional {
                    format!("{callee_text}?.({})", rendered.join(", "))
                } else {
                    format!("{callee_text}({})", rendered.join(", "))
                };
                if type_arguments.is_empty() {
                    call
                } else {
                    let descriptors: Vec<String> = type_arguments
                        .iter()
                        .map(|argument| self.emit_type_descriptor(argument))
                        .collect();
                    let with_targs = self.need(WITH_TARGS);
                    let kind = match &callee.kind {
                        ExpressionKind::Identifier(identifier)
                            if self.class_names.contains(&identifier.name) =>
                        {
                            "class"
                        }
                        _ => "fn",
                    };
                    format!(
                        "{with_targs}({}, [{}], () => {call})",
                        js_string(kind),
                        descriptors.join(", ")
                    )
                }
            }
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                let intrinsic_length =
                    property.name == "length" && self.expression_has_intrinsic_length(object);
                let intrinsic_size =
                    property.name == "size" && self.expression_has_intrinsic_size(object);
                let is_super = matches!(object.kind, ExpressionKind::Super);
                let object = self.emit_expression(object);
                if matches!(
                    property.name.as_str(),
                    "iterator"
                        | "entries"
                        | "keys"
                        | "values"
                        | "get"
                        | "set"
                        | "push"
                        | "unshift"
                        | "fromAsync"
                        | "groupBy"
                        | "getOrInsert"
                        | "getOrInsertComputed"
                        | "try"
                        | "from"
                        | "concat"
                        | "sumPrecise"
                        | "charAt"
                        | "charCodeAt"
                        | "codePointAt"
                        | "startsWith"
                        | "endsWith"
                        | "includes"
                        | "indexOf"
                        | "lastIndexOf"
                        | "padStart"
                        | "padEnd"
                        | "normalize"
                        | "isWellFormed"
                        | "toWellFormed"
                        | "search"
                        | "split"
                        | "slice"
                        | "substring"
                        | "repeat"
                        | "at"
                        | "toFloat"
                        | "toString"
                        | "toInt"
                        | "toFloat32"
                        | "toInt8"
                        | "toInt16"
                        | "toInt32"
                        | "toUInt8"
                        | "toUInt16"
                        | "toUInt32"
                        | "toUInt64"
                        | "isFinite"
                        | "isNaN"
                        | "isInteger"
                        | "toExponential"
                        | "toFixed"
                        | "toPrecision"
                        | "add"
                        | "subtract"
                        | "multiply"
                        | "divide"
                        | "remainder"
                        | "exponentiate"
                        | "bitwiseAnd"
                        | "bitwiseOr"
                        | "bitwiseXor"
                        | "leftShift"
                        | "rightShift"
                        | "unsignedRightShift"
                        | "positive"
                        | "negate"
                        | "not"
                        | "bitwiseNot"
                        | "equals"
                        | "compareTo"
                        | "hashCode"
                ) {
                    self.need(STD);
                }
                if intrinsic_length {
                    let global = self.need(GLOBAL);
                    return format!("{global}.BigInt({object}.length)");
                }
                if intrinsic_size {
                    let global = self.need(GLOBAL);
                    return format!("{global}.BigInt({object}.size)");
                }
                if matches!(property.name.as_str(), "prototype") {
                    if *optional {
                        return format!("{object}?.{}", property.name);
                    }
                    return format!("{object}.{}", property.name);
                }
                let should_bind = !is_super && self.method_names.contains(&property.name);
                if should_bind {
                    let bind_method = self.need(BIND_METHOD);
                    let key = js_string(&property.name);
                    if *optional {
                        let value = self.fresh("__tsp_method_object");
                        return format!(
                            "(({value}) => ({value} == null ? void 0 : {bind_method}({value}, {key})))({object})"
                        );
                    }
                    return format!("{bind_method}({object}, {key})");
                }
                if *optional {
                    format!("{object}?.{}", property.name)
                } else {
                    format!("{object}.{}", property.name)
                }
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                let object = self.emit_expression(object);
                let index = self.emit_expression(index);
                let index_get = self.need(INDEX_GET);
                if *optional {
                    let value = self.fresh("__tsp_optional");
                    format!(
                        "(({value}) => ({value} === null || {value} === undefined ? void 0 : {index_get}({value}, {index})))({object})"
                    )
                } else {
                    format!("{index_get}({object}, {index})")
                }
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                let error_ctor = matches!(
                    &callee.kind,
                    ExpressionKind::Identifier(identifier) if identifier.name == "Error"
                );
                let plain_arguments = arguments
                    .iter()
                    .all(|argument| matches!(argument, CallArgument::Expression(_)));
                let callee = self.emit_expression(callee);
                let mut rendered = Vec::with_capacity(arguments.len() + 1);
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(argument) => {
                            rendered.push(self.emit_expression(argument));
                        }
                        CallArgument::Spread(spread) => {
                            rendered.push(format!("...{}", self.emit_expression(&spread.argument)));
                        }
                    }
                }
                if let Some(arrow) = trailing_closure {
                    rendered.push(self.emit_arrow(arrow));
                }
                // TSP declares `constructor(message?: String, cause?: Error)` while
                // the ECMAScript constructor takes an options object as its second
                // argument. Route the declared cause through the `cause` field so
                // both backends observe the same value.
                if error_ctor && plain_arguments && rendered.len() == 2 && type_arguments.is_empty()
                {
                    let message = rendered[0].clone();
                    let cause = rendered[1].clone();
                    return format!(
                        "((e) => {{ e.cause = {cause}; return e; }})(new {callee}({message}))"
                    );
                }
                let constructed = format!("new {callee}({})", rendered.join(", "));
                if type_arguments.is_empty() {
                    constructed
                } else {
                    let descriptors: Vec<String> = type_arguments
                        .iter()
                        .map(|argument| self.emit_type_descriptor(argument))
                        .collect();
                    let with_targs = self.need(WITH_TARGS);
                    format!(
                        "{with_targs}(\"class\", [{}], () => {constructed})",
                        descriptors.join(", ")
                    )
                }
            }
            ExpressionKind::Await(inner) => {
                let inner = self.emit_expression(inner);
                let helper = self.need(AWAIT);
                format!("(await {helper}({inner})).value")
            }
            ExpressionKind::Yield(yield_expression) => {
                if yield_expression.delegate {
                    let iter = self.need(ITER);
                    let argument = match &yield_expression.argument {
                        Some(argument) => self.emit_expression(argument),
                        None => "void 0".to_owned(),
                    };
                    format!("(yield* {iter}({argument}))")
                } else {
                    match &yield_expression.argument {
                        Some(argument) => {
                            let argument = self.emit_expression(argument);
                            format!("(yield {argument})")
                        }
                        None => "(yield)".to_owned(),
                    }
                }
            }
            ExpressionKind::Arrow(arrow) => self.emit_arrow(arrow),
            ExpressionKind::Function(function) => self.emit_function_expression(function),
            ExpressionKind::Class(class) => self.emit_class_value(
                class
                    .name
                    .as_ref()
                    .map(|identifier| identifier.name.as_str()),
                &class.type_parameters,
                class.extends.as_ref(),
                &class.implements,
                &class.members,
            ),
            ExpressionKind::Import(import) => self.emit_dynamic_import(expression.span, import),
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                let value = self.emit_expression_for_type(inner, type_node);
                let parameter = self.fresh("__tsp_cast_value");
                let check = self.emit_type_check(type_node, &parameter);
                let cast = self.need(CAST);
                let description = describe_type(type_node);
                format!(
                    "{cast}({value}, ({parameter}) => {check}, {})",
                    js_string(&description)
                )
            }
            ExpressionKind::Match(match_expression) => self.emit_match_expression(match_expression),
            ExpressionKind::Template(template) => {
                let tick = '\u{60}';
                let mut rendered = String::new();
                rendered.push(tick);
                for (index, quasi) in template.quasis.iter().enumerate() {
                    rendered.push_str(&quasi.raw);
                    if let Some(expression) = template.expressions.get(index) {
                        let value = self.emit_expression(expression);
                        rendered.push('$');
                        rendered.push('{');
                        rendered.push_str(&value);
                        rendered.push('}');
                    }
                }
                rendered.push(tick);
                rendered
            }
            ExpressionKind::Quote(_) => {
                self.unsupported(expression.span, "quote 表达式");
                "void 0".to_owned()
            }
            ExpressionKind::Annotation(_) => {
                self.unsupported(expression.span, "注解表达式");
                "void 0".to_owned()
            }
        }
    }

    fn emit_dynamic_import(&mut self, span: Span, import: &tsp::ast::ImportExpression) -> String {
        if self.bundle.is_some() {
            // Bundled modules are already evaluated in dependency order and
            // bound to their module variable, so a literal relative dynamic
            // import resolves to that namespace without re-evaluation.
            if let Some(source) = crate::static_string_expression(&import.argument) {
                if source.starts_with('.') {
                    let module_var = self.relative_module_var(&source);
                    if module_var != "void 0" {
                        return format!("Promise.resolve({module_var})");
                    }
                }
            }
            self.unsupported(
                span,
                "打包模式下的动态 import 表达式（需要编译期常量相对路径）",
            );
            return "Promise.resolve(void 0)".to_owned();
        }
        // Single-file emission: defer to the host's native dynamic import,
        // which resolves the specifier relative to this module.
        format!("import({})", self.emit_expression(&import.argument))
    }

    fn emit_assignment_target(&mut self, expression: &Expression) -> String {
        match &expression.kind {
            ExpressionKind::Index { object, index, .. } => {
                let object = self.emit_expression(object);
                let index = self.emit_expression(index);
                format!("{object}[{index}]")
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                let object = self.emit_expression(object);
                format!("{object}.{}", property.name)
            }
            ExpressionKind::Parenthesized(inner) => self.emit_assignment_target(inner),
            _ => self.emit_expression(expression),
        }
    }

    fn emit_match_expression(&mut self, match_expression: &MatchExpression) -> String {
        let subject = self.emit_expression(&match_expression.subject);
        let parameter = self.fresh("__tsp_match");
        let outer = self.indent;
        let body = self.capture(outer + 1, |this| {
            for arm in &match_expression.arms {
                let compiled = this.compile_pattern(&arm.pattern, &parameter);
                let condition = if compiled.condition.is_empty() {
                    "true".to_owned()
                } else {
                    compiled.condition
                };
                this.line(&format!("if ({condition}) {{"));
                this.indent += 1;
                for (name, value) in &compiled.bindings {
                    this.line(&format!("const {name} = {value};"));
                }
                let mut length_receivers = Vec::new();
                this.collect_pattern_length_receivers(&arm.pattern, &mut length_receivers);
                this.length_receivers
                    .push(length_receivers.into_iter().collect());
                let mut size_receivers = Vec::new();
                this.collect_pattern_size_receivers(&arm.pattern, &mut size_receivers);
                this.size_receivers
                    .push(size_receivers.into_iter().collect());
                match &arm.guard {
                    Some(guard) => {
                        let guard_text = this.emit_expression(guard);
                        this.line(&format!("if ({guard_text}) {{"));
                        this.indent += 1;
                        this.emit_match_arm_body(arm);
                        this.indent -= 1;
                        this.line("}");
                    }
                    None => this.emit_match_arm_body(arm),
                }
                this.length_receivers.pop();
                this.size_receivers.pop();
                this.indent -= 1;
                this.line("}");
            }
            let trap = this.need(TRAP);
            this.line(&format!("{trap}(\"non-exhaustive match\");"));
        });
        format!(
            "(({parameter}) => {{\n{body}{}}})({subject})",
            "  ".repeat(outer)
        )
    }

    fn emit_match_arm_body(&mut self, arm: &MatchArm) {
        match &arm.body {
            MatchArmBody::Expression(expression) => {
                let value = self.emit_expression(expression);
                self.line(&format!("return {value};"));
            }
            MatchArmBody::Block(block) => {
                let saved = self.match_yield;
                self.match_yield = true;
                self.emit_statement_list(&block.statements, true);
                self.match_yield = saved;
            }
        }
    }

    fn compile_pattern(&mut self, pattern: &Pattern, path: &str) -> CompiledPattern {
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

    fn emit_type_check(&mut self, type_node: &TypeNode, value: &str) -> String {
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

fn collect_binding_names(pattern: &BindingPattern, out: &mut Vec<String>) {
    match pattern {
        BindingPattern::Identifier(identifier) => out.push(identifier.name.clone()),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        collect_binding_names(pattern, out)
                    }
                    ArrayBindingElement::Rest(rest) => collect_binding_names(&rest.pattern, out),
                    ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }
}

fn collect_pattern_names(pattern: &BindingPattern, out: &mut BTreeSet<String>) {
    let mut names = Vec::new();
    collect_binding_names(pattern, &mut names);
    out.extend(names);
}

fn collect_parameter_names(parameters: &[Parameter], out: &mut BTreeSet<String>) {
    for parameter in parameters {
        collect_pattern_names(&parameter.pattern, out);
    }
}

fn collect_declared_names(statements: &[Statement], out: &mut BTreeSet<String>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Function(declaration) => {
                out.insert(declaration.name.name.clone());
            }
            StatementKind::Class(declaration) => {
                out.insert(declaration.name.name.clone());
            }
            StatementKind::Enum(declaration) => {
                out.insert(declaration.name.name.clone());
            }
            StatementKind::Variable(declaration) => {
                for declarator in &declaration.declarations {
                    collect_pattern_names(&declarator.pattern, out);
                }
            }
            StatementKind::Namespace(namespace) => {
                if let Some(first) = namespace.name.segments.first() {
                    out.insert(first.name.clone());
                }
            }
            StatementKind::Export(declaration) => match &declaration.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_declared_names(std::slice::from_ref(inner.as_ref()), out);
                }
                _ => {}
            },
            StatementKind::Block(block) => collect_declared_names(&block.statements, out),
            _ => {}
        }
    }
}

fn collect_exported_names(statements: &[Statement], out: &mut BTreeSet<String>) {
    for statement in statements {
        let StatementKind::Export(declaration) = &statement.kind else {
            continue;
        };
        let inner = match &declaration.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                inner.as_ref()
            }
            _ => continue,
        };
        collect_declared_names(std::slice::from_ref(inner), out);
    }
}

fn pattern_literal_text(literal: &PatternLiteral) -> String {
    match literal {
        PatternLiteral::Int(text) => int_literal_text(text),
        PatternLiteral::Float(text) => float_literal_text(text),
        PatternLiteral::String(string) => js_string(&string.value),
        PatternLiteral::Boolean(value) => value.to_string(),
        PatternLiteral::Null => "null".to_owned(),
        PatternLiteral::Undefined => "void 0".to_owned(),
    }
}

fn type_literal_text(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(string) => js_string(&string.value),
        TypeLiteral::Int(text) => int_literal_text(text),
        TypeLiteral::Float(text) => float_literal_text(text),
        TypeLiteral::Boolean(value) => value.to_string(),
        TypeLiteral::Null => "null".to_owned(),
        TypeLiteral::Undefined => "void 0".to_owned(),
    }
}

fn int_literal_text(text: &str) -> String {
    let normalized = text.replace('_', "");
    if normalized.ends_with('n') || normalized.ends_with('N') {
        normalized
    } else {
        format!("{normalized}n")
    }
}

fn float_literal_text(text: &str) -> String {
    text.replace('_', "")
}

fn describe_type(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => name.name.clone(),
        TypeNodeKind::Qualified { name, .. } => name
            .segments
            .iter()
            .map(|segment| segment.name.clone())
            .collect::<Vec<_>>()
            .join("."),
        TypeNodeKind::Array(_) => "Array".to_owned(),
        TypeNodeKind::Union(_) => "union".to_owned(),
        TypeNodeKind::Intersection(_) => "intersection".to_owned(),
        _ => "type".to_owned(),
    }
}

fn binary_operator_text(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Exponent => "**",
        BinaryOperator::Equal => "===",
        BinaryOperator::StrictEqual => "===",
        BinaryOperator::NotEqual => "!==",
        BinaryOperator::StrictNotEqual => "!==",
        BinaryOperator::Less => "<",
        BinaryOperator::LessEqual => "<=",
        BinaryOperator::Greater => ">",
        BinaryOperator::GreaterEqual => ">=",
        BinaryOperator::LogicalAnd => "&&",
        BinaryOperator::LogicalOr => "||",
        BinaryOperator::NullishCoalescing => "??",
        BinaryOperator::ShiftLeft => "<<",
        BinaryOperator::ShiftRight => ">>",
        BinaryOperator::UnsignedShiftRight => ">>>",
        BinaryOperator::BitwiseAnd => "&",
        BinaryOperator::BitwiseOr => "|",
        BinaryOperator::BitwiseXor => "^",
    }
}

fn compound_operator_text(operator: AssignmentOperator) -> &'static str {
    match operator {
        AssignmentOperator::AddAssign => "+",
        AssignmentOperator::SubtractAssign => "-",
        AssignmentOperator::MultiplyAssign => "*",
        AssignmentOperator::DivideAssign => "/",
        AssignmentOperator::RemainderAssign => "%",
        AssignmentOperator::ExponentAssign => "**",
        AssignmentOperator::BitwiseAndAssign => "&",
        AssignmentOperator::BitwiseOrAssign => "|",
        AssignmentOperator::BitwiseXorAssign => "^",
        AssignmentOperator::ShiftLeftAssign => "<<",
        AssignmentOperator::ShiftRightAssign => ">>",
        AssignmentOperator::UnsignedShiftRightAssign => ">>>",
        _ => "=",
    }
}

fn assignment_operator_text(operator: AssignmentOperator) -> &'static str {
    match operator {
        AssignmentOperator::Assign => "=",
        AssignmentOperator::AddAssign => "+=",
        AssignmentOperator::SubtractAssign => "-=",
        AssignmentOperator::MultiplyAssign => "*=",
        AssignmentOperator::DivideAssign => "/=",
        AssignmentOperator::RemainderAssign => "%=",
        AssignmentOperator::ExponentAssign => "**=",
        AssignmentOperator::LogicalAndAssign => "&&=",
        AssignmentOperator::LogicalOrAssign => "||=",
        AssignmentOperator::NullishAssign => "??=",
        AssignmentOperator::BitwiseAndAssign => "&=",
        AssignmentOperator::BitwiseOrAssign => "|=",
        AssignmentOperator::BitwiseXorAssign => "^=",
        AssignmentOperator::ShiftLeftAssign => "<<=",
        AssignmentOperator::ShiftRightAssign => ">>=",
        AssignmentOperator::UnsignedShiftRightAssign => ">>>=",
    }
}

fn statement_kind_name(kind: &StatementKind) -> &'static str {
    match kind {
        StatementKind::Import(_) => "import",
        StatementKind::Export(_) => "export",
        StatementKind::Function(_) => "function",
        StatementKind::Class(_) => "class",
        StatementKind::Enum(_) => "enum",
        StatementKind::Interface(_) => "interface",
        StatementKind::TypeAlias(_) => "type",
        StatementKind::Namespace(_) => "namespace",
        StatementKind::Annotation(_) => "annotation",
        StatementKind::Macro(_) => "macro",
        StatementKind::DeclareGlobal(_) => "declare global",
        StatementKind::Variable(_) => "let/const",
        StatementKind::Return(_) => "return",
        StatementKind::If(_) => "if",
        StatementKind::While(_) => "while",
        StatementKind::DoWhile(_) => "do-while",
        StatementKind::For(_) => "for",
        StatementKind::ForIn(_) => "for-in",
        StatementKind::ForOf(_) => "for-of",
        StatementKind::Break(_) => "break",
        StatementKind::Continue(_) => "continue",
        StatementKind::Try(_) => "try",
        StatementKind::Using(_) => "using",
        StatementKind::Block(_) => "block",
        StatementKind::Expression(_) => "expression",
        StatementKind::Empty => "empty",
    }
}
