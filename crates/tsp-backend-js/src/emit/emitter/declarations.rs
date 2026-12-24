//! JavaScript emitter: function, variable, class, enum and namespace emission.

use super::*;

impl Emitter {
    pub(super) fn emit_function(&mut self, declaration: &FunctionDeclaration, exported: bool) {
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

    pub(super) fn emit_parameters(
        &mut self,
        parameters: &[Parameter],
        allow_modifiers: bool,
    ) -> String {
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

    pub(super) fn emit_binding_pattern(&mut self, pattern: &BindingPattern) -> String {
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

    pub(super) fn emit_variable(&mut self, declaration: &VariableStatement, exported: bool) {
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

    pub(super) fn render_variable_inline(&mut self, declaration: &VariableStatement) -> String {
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

    pub(super) fn emit_class_declaration(
        &mut self,
        declaration: &ClassDeclaration,
        exported: bool,
    ) {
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

    pub(super) fn emit_class_value(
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
        let implements_iterator_object = implements
            .iter()
            .any(crate::modules::is_iterator_object_type);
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
            if implements_iterator_object {
                let std = this.need(STD);
                this.line(&format!(
                    "{std}.Iterator.installDefaults({class_holder}.prototype);"
                ));
            }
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

    pub(super) fn render_heritage_type(&mut self, type_node: &TypeNode) -> String {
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

    pub(super) fn emit_class_members(&mut self, members: &[ClassMember], is_derived: bool) {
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

    pub(super) fn emit_member_name(&mut self, name: &MemberName) -> String {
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

    pub(super) fn emit_interface_defaults(&mut self, class_expr: &str, defaults: &[DefaultMember]) {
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

    pub(super) fn emit_enum(&mut self, declaration: &EnumDeclaration, exported: bool) {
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

    pub(super) fn emit_namespace(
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

    pub(super) fn emit_namespace_body(
        &mut self,
        statements: &[Statement],
        target: &str,
        namespace_key: &str,
    ) {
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

    pub(super) fn emit_namespace_export(
        &mut self,
        statement: &Statement,
        target: &str,
        namespace_key: &str,
    ) {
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
}
