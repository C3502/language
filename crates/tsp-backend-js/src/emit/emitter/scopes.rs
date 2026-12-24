//! JavaScript emitter: naming, scopes and intrinsic receiver tracking.

use super::*;

impl Emitter {
    pub(super) fn fresh(&mut self, prefix: &str) -> String {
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

    pub(super) fn need(&mut self, key: &'static str) -> String {
        self.runtime.need(key)
    }

    pub(super) fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        if text.starts_with(['(', '[', '+', '-', '!', '/', '\u{60}']) {
            self.out.push(';');
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    pub(super) fn unsupported(&mut self, span: Span, feature: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-unsupported",
            format!("JS 后端暂不支持{}", feature.into()),
        ));
    }

    pub(super) fn reserved_binding(&mut self, span: Span, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-reserved-js-binding",
            format!(
                "JS 后端无法生成绑定名 \u{60}{name}\u{60}：它是 JavaScript 严格模式或模块的保留字"
            ),
        ));
    }

    pub(super) fn reserved_reference(&mut self, span: Span, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-reserved-js-binding",
            format!(
                "JS 后端无法生成标识符 \u{60}{name}\u{60}：它是 JavaScript 严格模式或模块的保留字"
            ),
        ));
    }

    pub(super) fn check_binding_name(&mut self, identifier: &Identifier) {
        if unbindable_name(&identifier.name) {
            self.reserved_binding(identifier.span, &identifier.name);
        }
    }

    pub(super) fn is_locally_bound(&self, name: &str) -> bool {
        self.local_scopes
            .iter()
            .rev()
            .any(|scope| scope.contains(name))
    }

    pub(super) fn push_local_scope(&mut self, names: BTreeSet<String>) {
        self.local_scopes.push(names);
        self.length_receivers.push(BTreeSet::new());
        self.size_receivers.push(BTreeSet::new());
    }

    pub(super) fn pop_local_scope(&mut self) {
        self.local_scopes.pop();
        self.length_receivers.pop();
        self.size_receivers.pop();
    }

    pub(super) fn register_length_receiver(&mut self, pattern: &BindingPattern, receiver: bool) {
        if !receiver {
            return;
        }
        if let BindingPattern::Identifier(identifier) = pattern {
            if let Some(scope) = self.length_receivers.last_mut() {
                scope.insert(identifier.name.clone());
            }
        }
    }

    pub(super) fn register_size_receiver(&mut self, pattern: &BindingPattern, receiver: bool) {
        if !receiver {
            return;
        }
        if let BindingPattern::Identifier(identifier) = pattern {
            if let Some(scope) = self.size_receivers.last_mut() {
                scope.insert(identifier.name.clone());
            }
        }
    }

    pub(super) fn intrinsic_length_type(&self, name: &str) -> bool {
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

    pub(super) fn type_has_intrinsic_length(&self, type_node: &TypeNode) -> bool {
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

    pub(super) fn expression_has_intrinsic_length(&self, expression: &Expression) -> bool {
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

    pub(super) fn intrinsic_size_type(&self, name: &str) -> bool {
        !self.class_names.contains(name)
            && matches!(
                name,
                "Map" | "ReadonlyMap" | "Set" | "ReadonlySet" | "ReadonlySetLike"
            )
    }

    pub(super) fn type_has_intrinsic_size(&self, type_node: &TypeNode) -> bool {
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

    pub(super) fn expression_has_intrinsic_size(&self, expression: &Expression) -> bool {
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

    pub(super) fn collect_pattern_size_receivers(
        &self,
        pattern: &Pattern,
        receivers: &mut Vec<String>,
    ) {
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

    pub(super) fn collect_array_value_length_receivers(
        &self,
        pattern: &Pattern,
        receivers: &mut Vec<String>,
    ) {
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

    pub(super) fn collect_pattern_length_receivers(
        &self,
        pattern: &Pattern,
        receivers: &mut Vec<String>,
    ) {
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

    pub(super) fn render_identifier(&self, name: &str) -> String {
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

    pub(super) fn capture<F>(&mut self, indent: usize, body: F) -> String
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
}
