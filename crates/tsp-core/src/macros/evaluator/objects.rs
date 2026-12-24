//! Macro evaluator: closures, user classes and user enums.

use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn closure_from_arrow(
        &self,
        arrow: &ArrowFunctionExpression,
        this_value: Option<MacroValue>,
        super_value: Option<std::rc::Rc<MacroClassData>>,
    ) -> std::rc::Rc<MacroClosure> {
        let body = match &arrow.body {
            ArrowFunctionBody::Block(block) => MacroClosureBody::Block(block.clone()),
            ArrowFunctionBody::Expression(expression) => {
                MacroClosureBody::Expression(expression.clone())
            }
        };
        std::rc::Rc::new(MacroClosure {
            module: self.module,
            type_parameters: arrow
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect(),
            parameters: arrow.parameters.clone(),
            body,
            captured: self.scopes.clone(),
            this_value,
            super_value,
            is_async: arrow.is_async,
            name: None,
        })
    }

    pub(in crate::macros) fn closure_from_function_expression(
        &self,
        function: &FunctionExpression,
    ) -> std::rc::Rc<MacroClosure> {
        std::rc::Rc::new(MacroClosure {
            module: self.module,
            type_parameters: function
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect(),
            parameters: function.parameters.clone(),
            body: MacroClosureBody::Block(function.body.clone()),
            captured: self.scopes.clone(),
            this_value: None,
            super_value: None,
            is_async: function.is_async,
            name: None,
        })
    }

    pub(in crate::macros) fn closure_from_function_declaration(
        &self,
        function: &FunctionDeclaration,
    ) -> std::rc::Rc<MacroClosure> {
        let mut captured = self.scopes.clone();
        if let Some(scope) = captured.last_mut() {
            scope.remove(&function.name.name);
        }
        std::rc::Rc::new(MacroClosure {
            module: self.module,
            type_parameters: function
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect(),
            parameters: function.parameters.clone(),
            body: MacroClosureBody::Block(function.body.clone()),
            captured,
            this_value: None,
            super_value: None,
            is_async: function.is_async,
            name: Some(function.name.name.clone()),
        })
    }

    fn class_scope(
        &self,
        class: &std::rc::Rc<MacroClassData>,
    ) -> Vec<HashMap<String, MacroBinding>> {
        let mut captured = class.captured.clone();
        if !class.name.is_empty() {
            let mut scope = HashMap::new();
            scope.insert(
                class.name.clone(),
                MacroBinding::new(std::cell::RefCell::new(Some(MacroValue::Class(
                    class.clone(),
                )))),
            );
            captured.push(scope);
        }
        captured
    }

    fn closure_from_class_method(
        &self,
        class: &std::rc::Rc<MacroClassData>,
        method: &ClassMethodDeclaration,
        this_value: MacroValue,
    ) -> std::rc::Rc<MacroClosure> {
        std::rc::Rc::new(MacroClosure {
            module: class.module,
            type_parameters: method
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect(),
            parameters: method.parameters.clone(),
            body: MacroClosureBody::Block(method.body.clone()),
            captured: self.class_scope(class),
            this_value: Some(this_value),
            super_value: class.base.borrow().clone(),
            is_async: method.is_async,
            name: member_name_static(&method.name),
        })
    }

    fn closure_from_class_getter(
        &self,
        class: &std::rc::Rc<MacroClassData>,
        getter: &ClassAccessorDeclaration,
        this_value: MacroValue,
    ) -> std::rc::Rc<MacroClosure> {
        let body = getter.body.clone().unwrap_or(BlockStatement {
            span: getter.span,
            statements: Vec::new(),
        });
        std::rc::Rc::new(MacroClosure {
            module: class.module,
            type_parameters: HashSet::new(),
            parameters: Vec::new(),
            body: MacroClosureBody::Block(body),
            captured: self.class_scope(class),
            this_value: Some(this_value),
            super_value: class.base.borrow().clone(),
            is_async: getter.is_async,
            name: member_name_static(&getter.name),
        })
    }

    pub(in crate::macros) fn member_name_value_text(
        &mut self,
        name: &MemberName,
    ) -> MacroResult<Option<String>> {
        if let Some(text) = member_name_static(name) {
            return Ok(Some(text));
        }
        let MemberName::Computed(expression) = name else {
            return Ok(None);
        };
        let value = self.evaluate_expression(expression)?;
        let text = macro_value_to_utf8_lossy(&value, expression.span)?;
        Ok(Some(text))
    }

    fn resolve_heritage(
        &mut self,
        heritage: &ClassHeritage,
    ) -> Option<std::rc::Rc<MacroClassData>> {
        match heritage {
            ClassHeritage::Type(type_node) => {
                let name = match &type_node.kind {
                    TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
                    TypeNodeKind::Qualified { name, .. } => {
                        name.segments.last().map(|segment| segment.name.clone())
                    }
                    _ => None,
                };
                if let Some(name) = name {
                    if let Some(Some(MacroValue::Class(class))) = self.lookup(&name) {
                        return Some(class);
                    }
                }
                self.world.resolve_heritage_base(self.module, heritage)
            }
            ClassHeritage::Expression(expression) => {
                let inner = crate::compile_time::strip_parenthesized(expression);
                if let ExpressionKind::Identifier(identifier) = &inner.kind {
                    if let Some(Some(MacroValue::Class(class))) = self.lookup(&identifier.name) {
                        return Some(class);
                    }
                }
                if let Ok(MacroValue::Class(class)) = self.evaluate_expression(inner) {
                    return Some(class);
                }
                self.world.resolve_heritage_base(self.module, heritage)
            }
        }
    }

    pub(in crate::macros) fn define_local_class(
        &mut self,
        class: &ClassDeclaration,
    ) -> MacroResult<std::rc::Rc<MacroClassData>> {
        let base = match &class.extends {
            Some(heritage) => self.resolve_heritage(heritage),
            None => None,
        };
        let mut captured = self.scopes.clone();
        if let Some(scope) = captured.last_mut() {
            scope.remove(&class.name.name);
        }
        Ok(std::rc::Rc::new(MacroClassData {
            module: self.module,
            name: class.name.name.clone(),
            declaration: class.clone(),
            captured,
            type_parameters: class
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect(),
            statics: std::cell::RefCell::new(HashMap::new()),
            base: std::cell::RefCell::new(base),
            static_state: std::cell::Cell::new(0),
        }))
    }

    pub(in crate::macros) fn define_local_class_expression(
        &mut self,
        class: &ClassExpression,
    ) -> MacroResult<std::rc::Rc<MacroClassData>> {
        let declaration = ClassDeclaration {
            span: class.span,
            annotations: Vec::new(),
            name: class
                .name
                .clone()
                .unwrap_or_else(|| Identifier::new(class.span, "")),
            is_abstract: class.is_abstract,
            type_parameters: class.type_parameters.clone(),
            extends: class.extends.clone(),
            implements: class.implements.clone(),
            members: class.members.clone(),
        };
        self.define_local_class(&declaration)
    }

    pub(in crate::macros) fn define_local_enum(
        &mut self,
        declaration: &EnumDeclaration,
    ) -> MacroResult<std::rc::Rc<MacroEnumData>> {
        let is_tagged = declaration
            .members
            .iter()
            .any(|member| member.fields.is_some());
        let mut captured = self.scopes.clone();
        if let Some(scope) = captured.last_mut() {
            scope.remove(&declaration.name.name);
        }
        Ok(std::rc::Rc::new(MacroEnumData {
            module: self.module,
            name: declaration.name.name.clone(),
            declaration: declaration.clone(),
            captured,
            values: std::cell::RefCell::new(if is_tagged {
                HashMap::new()
            } else {
                constant_enum_values(declaration)
            }),
            is_tagged,
        }))
    }

    pub(in crate::macros) fn ensure_class_statics(
        &mut self,
        class: &std::rc::Rc<MacroClassData>,
    ) -> MacroResult<()> {
        if class.static_state.get() != 0 {
            return Ok(());
        }
        class.static_state.set(1);
        let base = class.base.borrow().clone();
        if let Some(base) = base {
            self.ensure_class_statics(&base)?;
        }
        let members = class.declaration.members.clone();
        for member in &members {
            match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    let Some(name) = self.member_name_value_text(&field.name)? else {
                        continue;
                    };
                    let value = match &field.initializer {
                        Some(initializer) => self.evaluate_in_class(
                            class,
                            initializer,
                            MacroValue::Class(class.clone()),
                        )?,
                        None => MacroValue::Undefined,
                    };
                    class.statics.borrow_mut().insert(name, value);
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.execute_in_class_block(
                        class,
                        &block.body,
                        MacroValue::Class(class.clone()),
                    )?;
                }
                _ => {}
            }
        }
        class.static_state.set(2);
        Ok(())
    }

    fn evaluate_in_class(
        &mut self,
        class: &std::rc::Rc<MacroClassData>,
        expression: &Expression,
        this_value: MacroValue,
    ) -> MacroResult<MacroValue> {
        let mut evaluator = Evaluator {
            world: self.world,
            module: class.module,
            invocation_module: self.invocation_module,
            type_parameters: class.type_parameters.clone(),
            scopes: self.class_scope(class),
            state: &mut *self.state,
            call_depth: self.call_depth + 1,
            invocation_span: self.invocation_span,
            this_value: Some(this_value),
            super_value: class.base.borrow().clone(),
        };
        evaluator.evaluate_expression(expression)
    }

    fn execute_in_class_block(
        &mut self,
        class: &std::rc::Rc<MacroClassData>,
        block: &BlockStatement,
        this_value: MacroValue,
    ) -> MacroResult<()> {
        let mut evaluator = Evaluator {
            world: self.world,
            module: class.module,
            invocation_module: self.invocation_module,
            type_parameters: class.type_parameters.clone(),
            scopes: self.class_scope(class),
            state: &mut *self.state,
            call_depth: self.call_depth + 1,
            invocation_span: self.invocation_span,
            this_value: Some(this_value),
            super_value: class.base.borrow().clone(),
        };
        match evaluator.execute_block(block)? {
            Flow::None => Ok(()),
            _ => Err(MacroError::new(
                block.span,
                "macro-execution",
                "static blocks cannot return, break, or continue",
            )),
        }
    }

    pub(in crate::macros) fn instantiate_class(
        &mut self,
        class: std::rc::Rc<MacroClassData>,
        arguments: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        if class.declaration.is_abstract {
            return Err(MacroError::new(
                span,
                "macro-execution",
                format!("cannot instantiate abstract class `{}`", class.name),
            ));
        }
        self.ensure_class_statics(&class)?;
        let instance = std::rc::Rc::new(std::cell::RefCell::new(MacroInstance {
            class: class.clone(),
            fields: HashMap::new(),
        }));
        let chain = class_chain(&class);
        for cls in chain.iter().rev() {
            let members = cls.declaration.members.clone();
            for member in &members {
                let ClassMemberKind::Field(field) = &member.kind else {
                    continue;
                };
                if field.modifiers.is_static {
                    continue;
                }
                let Some(name) = self.member_name_value_text(&field.name)? else {
                    continue;
                };
                let value = match &field.initializer {
                    Some(initializer) => self.evaluate_in_class(
                        cls,
                        initializer,
                        MacroValue::Instance(instance.clone()),
                    )?,
                    None => MacroValue::Undefined,
                };
                instance.borrow_mut().fields.insert(name, value);
            }
        }
        self.run_class_constructor(&class, &instance, arguments, span)?;
        Ok(MacroValue::Instance(instance))
    }

    fn run_class_constructor(
        &mut self,
        class: &std::rc::Rc<MacroClassData>,
        instance: &std::rc::Rc<std::cell::RefCell<MacroInstance>>,
        arguments: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<()> {
        let Some((owner, constructor)) = find_constructor(class) else {
            return Ok(());
        };
        if self.call_depth >= MAX_MACRO_CALL_DEPTH {
            return Err(MacroError::new(
                constructor.span,
                "macro-recursion-limit",
                format!("macro function calls exceeded the depth limit of {MAX_MACRO_CALL_DEPTH}"),
            ));
        }
        let mut evaluator = Evaluator {
            world: self.world,
            module: owner.module,
            invocation_module: self.invocation_module,
            type_parameters: owner.type_parameters.clone(),
            scopes: self.class_scope(&owner),
            state: &mut *self.state,
            call_depth: self.call_depth + 1,
            invocation_span: self.invocation_span,
            this_value: Some(MacroValue::Instance(instance.clone())),
            super_value: owner.base.borrow().clone(),
        };
        evaluator.bind_callback_parameters(&constructor.parameters, arguments)?;
        for parameter in &constructor.parameters {
            if parameter.modifiers.is_empty() {
                continue;
            }
            let Some(identifier) = parameter.pattern.as_identifier() else {
                continue;
            };
            if let Some(Some(value)) = evaluator.lookup(&identifier.name) {
                instance
                    .borrow_mut()
                    .fields
                    .insert(identifier.name.clone(), value);
            }
        }
        match evaluator.execute_block(&constructor.body)? {
            Flow::None | Flow::Return(_) | Flow::MatchYield(_) => Ok(()),
            Flow::Break | Flow::Continue => Err(MacroError::new(
                span,
                "macro-execution",
                "constructors cannot break or continue outside a loop",
            )),
        }
    }

    pub(in crate::macros) fn call_super_constructor(
        &mut self,
        span: Span,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let Some(base) = self.super_value.clone() else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "`super` is not available outside a derived class",
            ));
        };
        let Some(MacroValue::Instance(instance)) = self.this_value.clone() else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "`super(...)` can only run inside a class constructor",
            ));
        };
        self.run_class_constructor(&base, &instance, arguments, span)?;
        Ok(MacroValue::Undefined)
    }

    pub(in crate::macros) fn call_super_method(
        &mut self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let Some(base) = self.super_value.clone() else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "`super` is not available outside a derived class",
            ));
        };
        let Some(this) = self.this_value.clone() else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "`super` requires a class instance or class receiver",
            ));
        };
        match &this {
            MacroValue::Instance(_) => {
                if let Some((owner, method)) = find_instance_method(&base, name) {
                    let closure = self.closure_from_class_method(&owner, &method, this);
                    return self.invoke_closure(&closure, arguments, span);
                }
            }
            MacroValue::Class(_) => {
                self.ensure_class_statics(&base)?;
                if let Some((owner, method)) = find_static_method(&base, name) {
                    let closure = self.closure_from_class_method(&owner, &method, this);
                    return self.invoke_closure(&closure, arguments, span);
                }
            }
            _ => {}
        }
        Err(MacroError::new(
            span,
            "macro-execution",
            format!("superclass has no method `{name}`"),
        ))
    }

    pub(in crate::macros) fn read_super_member(
        &mut self,
        span: Span,
        name: &str,
    ) -> MacroResult<MacroValue> {
        let Some(base) = self.super_value.clone() else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "`super` is not available outside a derived class",
            ));
        };
        let Some(this) = self.this_value.clone() else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "`super` requires a class instance or class receiver",
            ));
        };
        match &this {
            MacroValue::Instance(instance) => {
                if let Some((owner, getter)) = find_instance_getter(&base, name) {
                    let closure = self.closure_from_class_getter(&owner, &getter, this.clone());
                    return self.invoke_closure(&closure, Vec::new(), span);
                }
                if let Some((owner, method)) = find_instance_method(&base, name) {
                    let closure = self.closure_from_class_method(&owner, &method, this.clone());
                    return Ok(MacroValue::Closure(closure));
                }
                if let Some(value) = instance.borrow().fields.get(name) {
                    return Ok(value.clone());
                }
                Ok(MacroValue::Undefined)
            }
            MacroValue::Class(class) => {
                self.ensure_class_statics(&base)?;
                if let Some((owner, getter)) = find_static_getter(&base, name) {
                    let closure = self.closure_from_class_getter(
                        &owner,
                        &getter,
                        MacroValue::Class(class.clone()),
                    );
                    return self.invoke_closure(&closure, Vec::new(), span);
                }
                if let Some((owner, method)) = find_static_method(&base, name) {
                    let closure = self.closure_from_class_method(
                        &owner,
                        &method,
                        MacroValue::Class(class.clone()),
                    );
                    return Ok(MacroValue::Closure(closure));
                }
                if let Some(value) = base.statics.borrow().get(name) {
                    return Ok(value.clone());
                }
                Ok(MacroValue::Undefined)
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                "`super` requires a class instance or class receiver",
            )),
        }
    }

    pub(in crate::macros) fn read_class_member_value(
        &mut self,
        span: Span,
        class: &std::rc::Rc<MacroClassData>,
        name: &str,
    ) -> MacroResult<MacroValue> {
        if name == "name" {
            return Ok(MacroValue::String(class.name.clone()));
        }
        self.ensure_class_statics(class)?;
        if let Some(value) = class.statics.borrow().get(name) {
            return Ok(value.clone());
        }
        if let Some((owner, getter)) = find_static_getter(class, name) {
            let closure =
                self.closure_from_class_getter(&owner, &getter, MacroValue::Class(class.clone()));
            return self.invoke_closure(&closure, Vec::new(), span);
        }
        if let Some((owner, method)) = find_static_method(class, name) {
            let closure =
                self.closure_from_class_method(&owner, &method, MacroValue::Class(class.clone()));
            return Ok(MacroValue::Closure(closure));
        }
        Ok(MacroValue::Undefined)
    }

    pub(in crate::macros) fn read_instance_member_value(
        &mut self,
        span: Span,
        instance: &std::rc::Rc<std::cell::RefCell<MacroInstance>>,
        name: &str,
    ) -> MacroResult<MacroValue> {
        let class = instance.borrow().class.clone();
        if name == "constructor" {
            return Ok(MacroValue::Class(class));
        }
        if let Some(value) = instance.borrow().fields.get(name) {
            return Ok(value.clone());
        }
        if let Some((owner, getter)) = find_instance_getter(&class, name) {
            let closure = self.closure_from_class_getter(
                &owner,
                &getter,
                MacroValue::Instance(instance.clone()),
            );
            return self.invoke_closure(&closure, Vec::new(), span);
        }
        if let Some((owner, method)) = find_instance_method(&class, name) {
            let closure = self.closure_from_class_method(
                &owner,
                &method,
                MacroValue::Instance(instance.clone()),
            );
            return Ok(MacroValue::Closure(closure));
        }
        Ok(MacroValue::Undefined)
    }

    pub(in crate::macros) fn read_enum_member_value(
        &mut self,
        span: Span,
        data: &std::rc::Rc<MacroEnumData>,
        name: &str,
    ) -> MacroResult<MacroValue> {
        if let Some(value) = data.values.borrow().get(name) {
            return Ok(value.clone());
        }
        let Some(member) = data
            .declaration
            .members
            .iter()
            .find(|member| member.name.name == name)
        else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                format!("enum `{}` has no member `{name}`", data.name),
            ));
        };
        if data.is_tagged && member.fields.is_some() {
            return Ok(MacroValue::Closure(std::rc::Rc::new(MacroClosure {
                module: data.module,
                type_parameters: HashSet::new(),
                parameters: Vec::new(),
                body: MacroClosureBody::EnumConstructor {
                    data: data.clone(),
                    member: name.to_owned(),
                },
                captured: data.captured.clone(),
                this_value: None,
                super_value: None,
                is_async: false,
                name: Some(name.to_owned()),
            })));
        }
        if let Some(value) = enum_member_int_value(&data.declaration, name) {
            return Ok(MacroValue::Int(value));
        }
        Err(MacroError::new(
            span,
            "macro-execution",
            format!("enum `{}` member `{name}` has no macro value", data.name),
        ))
    }

    pub(in crate::macros) fn call_class_static(
        &mut self,
        span: Span,
        class: std::rc::Rc<MacroClassData>,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        self.ensure_class_statics(&class)?;
        if let Some(MacroValue::Closure(closure)) = class.statics.borrow().get(name).cloned() {
            return self.invoke_closure(&closure, arguments, span);
        }
        if let Some((owner, method)) = find_static_method(&class, name) {
            let closure =
                self.closure_from_class_method(&owner, &method, MacroValue::Class(class.clone()));
            return self.invoke_closure(&closure, arguments, span);
        }
        Err(MacroError::new(
            span,
            "macro-execution",
            format!("class `{}` has no static method `{name}`", class.name),
        ))
    }

    pub(in crate::macros) fn call_instance_method(
        &mut self,
        span: Span,
        instance: std::rc::Rc<std::cell::RefCell<MacroInstance>>,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        if let Some(MacroValue::Closure(closure)) = instance.borrow().fields.get(name).cloned() {
            return self.invoke_closure(&closure, arguments, span);
        }
        let class = instance.borrow().class.clone();
        if let Some((owner, method)) = find_instance_method(&class, name) {
            let closure = self.closure_from_class_method(
                &owner,
                &method,
                MacroValue::Instance(instance.clone()),
            );
            return self.invoke_closure(&closure, arguments, span);
        }
        if name == "toString" && arguments.is_empty() {
            return Ok(MacroValue::String(format!(
                "[object {}]",
                instance.borrow().class.name
            )));
        }
        Err(MacroError::new(
            span,
            "macro-execution",
            format!("class `{}` has no method `{name}`", class.name),
        ))
    }

    pub(in crate::macros) fn invoke_closure(
        &mut self,
        closure: &std::rc::Rc<MacroClosure>,
        arguments: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        if let MacroClosureBody::Native(native) = &closure.body {
            let first = arguments.into_iter().next();
            return match native {
                NativeClosure::PromiseResolve(promise) => {
                    let Some(handle) = promise.upgrade() else {
                        return Ok(MacroValue::Undefined);
                    };
                    self.resolve_promise_value(
                        &handle,
                        first.unwrap_or(MacroValue::Undefined),
                        span,
                    )?;
                    Ok(MacroValue::Undefined)
                }
                NativeClosure::PromiseReject(promise) => {
                    let Some(handle) = promise.upgrade() else {
                        return Ok(MacroValue::Undefined);
                    };
                    self.reject_promise_value(
                        &handle,
                        first.unwrap_or(MacroValue::Undefined),
                        span,
                    )?;
                    Ok(MacroValue::Undefined)
                }
                NativeClosure::RejectWith(promise, reason) => {
                    if let Some(handle) = promise.upgrade() {
                        self.reject_promise_value(&handle, reason.clone(), span)?;
                    }
                    Ok(MacroValue::Undefined)
                }
            };
        }
        if let MacroClosureBody::EnumConstructor { data, member } = &closure.body {
            let fields = data
                .declaration
                .members
                .iter()
                .find(|candidate| candidate.name.name == *member)
                .and_then(|candidate| candidate.fields.clone())
                .unwrap_or_default();
            let mut values = Vec::with_capacity(fields.len());
            let mut arguments = arguments.into_iter();
            for field in &fields {
                values.push((
                    field.name.name.clone(),
                    arguments.next().unwrap_or(MacroValue::Undefined),
                ));
            }
            return Ok(MacroValue::EnumValue(std::rc::Rc::new(MacroEnumValue {
                enum_name: data.name.clone(),
                member: member.clone(),
                fields: values,
            })));
        }
        if self.call_depth >= MAX_MACRO_CALL_DEPTH {
            return Err(MacroError::new(
                span,
                "macro-recursion-limit",
                format!("macro function calls exceeded the depth limit of {MAX_MACRO_CALL_DEPTH}"),
            ));
        }
        let mut scopes = closure.captured.clone();
        if let Some(name) = &closure.name {
            let mut scope = HashMap::new();
            scope.insert(
                name.clone(),
                MacroBinding::new(std::cell::RefCell::new(Some(MacroValue::Closure(
                    closure.clone(),
                )))),
            );
            scopes.push(scope);
        }
        let mut evaluator = Evaluator {
            world: self.world,
            module: closure.module,
            invocation_module: self.invocation_module,
            type_parameters: closure.type_parameters.clone(),
            scopes,
            state: &mut *self.state,
            call_depth: self.call_depth + 1,
            invocation_span: self.invocation_span,
            this_value: closure.this_value.clone(),
            super_value: closure.super_value.clone(),
        };
        let result = (|| {
            evaluator.bind_callback_parameters(&closure.parameters, arguments)?;
            match &closure.body {
                MacroClosureBody::Expression(expression) => {
                    evaluator.evaluate_expression(expression)
                }
                MacroClosureBody::Block(block) => match evaluator.execute_block(block)? {
                    Flow::Return(value) | Flow::MatchYield(value) => Ok(value),
                    Flow::None => Ok(MacroValue::Undefined),
                    Flow::Break | Flow::Continue => Err(MacroError::new(
                        span,
                        "macro-execution",
                        "functions cannot break or continue outside a loop",
                    )),
                },
                _ => unreachable!(),
            }
        })();
        drop(evaluator);
        if closure.is_async {
            self.async_result(result, span)
        } else {
            result
        }
    }
}

fn member_name_static(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

fn class_chain(class: &std::rc::Rc<MacroClassData>) -> Vec<std::rc::Rc<MacroClassData>> {
    let mut chain = Vec::new();
    let mut current = Some(class.clone());
    let mut guard = 0;
    while let Some(cls) = current {
        let next = cls.base.borrow().clone();
        chain.push(cls);
        guard += 1;
        if guard > 64 {
            break;
        }
        current = next;
    }
    chain
}

fn find_constructor(
    class: &std::rc::Rc<MacroClassData>,
) -> Option<(std::rc::Rc<MacroClassData>, ClassConstructorDeclaration)> {
    for cls in class_chain(class) {
        for member in &cls.declaration.members {
            if let ClassMemberKind::Constructor(constructor) = &member.kind {
                return Some((cls.clone(), constructor.clone()));
            }
        }
    }
    None
}

fn find_instance_method(
    class: &std::rc::Rc<MacroClassData>,
    name: &str,
) -> Option<(std::rc::Rc<MacroClassData>, ClassMethodDeclaration)> {
    for cls in class_chain(class) {
        for member in &cls.declaration.members {
            if let ClassMemberKind::Method(method) = &member.kind {
                if !method.modifiers.is_static
                    && member_name_static(&method.name).as_deref() == Some(name)
                {
                    return Some((cls.clone(), method.clone()));
                }
            }
        }
    }
    None
}

fn find_static_method(
    class: &std::rc::Rc<MacroClassData>,
    name: &str,
) -> Option<(std::rc::Rc<MacroClassData>, ClassMethodDeclaration)> {
    for cls in class_chain(class) {
        for member in &cls.declaration.members {
            if let ClassMemberKind::Method(method) = &member.kind {
                if method.modifiers.is_static
                    && member_name_static(&method.name).as_deref() == Some(name)
                {
                    return Some((cls.clone(), method.clone()));
                }
            }
        }
    }
    None
}

fn find_instance_getter(
    class: &std::rc::Rc<MacroClassData>,
    name: &str,
) -> Option<(std::rc::Rc<MacroClassData>, ClassAccessorDeclaration)> {
    for cls in class_chain(class) {
        for member in &cls.declaration.members {
            if let ClassMemberKind::Getter(getter) = &member.kind {
                if !getter.modifiers.is_static
                    && member_name_static(&getter.name).as_deref() == Some(name)
                {
                    return Some((cls.clone(), getter.clone()));
                }
            }
        }
    }
    None
}

fn find_static_getter(
    class: &std::rc::Rc<MacroClassData>,
    name: &str,
) -> Option<(std::rc::Rc<MacroClassData>, ClassAccessorDeclaration)> {
    for cls in class_chain(class) {
        for member in &cls.declaration.members {
            if let ClassMemberKind::Getter(getter) = &member.kind {
                if getter.modifiers.is_static
                    && member_name_static(&getter.name).as_deref() == Some(name)
                {
                    return Some((cls.clone(), getter.clone()));
                }
            }
        }
    }
    None
}
