//! JavaScript emitter: expression, arrow, match and assignment-target emission.

use super::*;

impl Emitter {
    pub(super) fn emit_arrow(&mut self, arrow: &ArrowFunctionExpression) -> String {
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

    pub(super) fn emit_function_expression(&mut self, expression: &FunctionExpression) -> String {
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

    pub(super) fn emit_expression(&mut self, expression: &Expression) -> String {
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
                        | "firstIndexOf"
                        | "findFirst"
                        | "findFirstIndex"
                        | "findLast"
                        | "findLastIndex"
                        | "toSorted"
                        | "toReversed"
                        | "clone"
                        | "entries"
                        | "keys"
                        | "values"
                        | "get"
                        | "set"
                        | "push"
                        | "unshift"
                        | "flat"
                        | "flatMap"
                        | "copyWithin"
                        | "fill"
                        | "sort"
                        | "splice"
                        | "with"
                        | "toSpliced"
                        | "reduce"
                        | "reduceRight"
                        | "map"
                        | "filter"
                        | "forEach"
                        | "some"
                        | "every"
                        | "find"
                        | "take"
                        | "drop"
                        | "toArray"
                        | "union"
                        | "intersection"
                        | "difference"
                        | "symmetricDifference"
                        | "isSubsetOf"
                        | "isSupersetOf"
                        | "isDisjointFrom"
                        | "delete"
                        | "clear"
                        | "has"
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

    pub(super) fn emit_dynamic_import(
        &mut self,
        span: Span,
        import: &tsp::ast::ImportExpression,
    ) -> String {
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

    pub(super) fn emit_assignment_target(&mut self, expression: &Expression) -> String {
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

    pub(super) fn emit_match_expression(&mut self, match_expression: &MatchExpression) -> String {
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

    pub(super) fn emit_match_arm_body(&mut self, arm: &MatchArm) {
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
}
