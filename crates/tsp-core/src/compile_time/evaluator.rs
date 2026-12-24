//! Compile-time evaluation: 编译期求值器和表达式/statement 执行。

use super::*;
use errors::namespace_callee;
use helpers::{
    annotated_eval_error, arm_pattern_span, assignment_binary_operator, bind_pattern,
    function_key_name, parse_bigint, parse_number, scalar_key, type_node_name, value_size,
};
use model::{
    Budget, Completion, Frame, FunctionKey, ModuleState, INSTRUCTION_BUDGET, RECURSION_BUDGET,
    RESULT_SIZE_BUDGET, VALUE_BUDGET,
};

#[derive(Debug, Clone)]
pub(crate) struct EvalError {
    pub(super) span: Span,
    pub(super) message: String,
    pub(super) completion: Option<Box<Completion>>,
}

impl EvalError {
    pub(crate) fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
            completion: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ScalarKey {
    Int(i64),
    Float(u64),
    String(String),
    UnpairedString(Utf16String),
    Boolean(bool),
    Null,
    Undefined,
    Enum(String, String),
}

pub(super) type EvaluationKey = (FunctionKey, Vec<ScalarKey>, Vec<TypeNode>);
pub(super) type EvaluationCacheEntry = (EvaluationKey, ConstantValue);

pub(super) enum Place<'a> {
    Binding(&'a Identifier),
    Element(EvalArray<ConstantValue>, usize),
}

pub(super) struct Evaluator<'a, 'b> {
    pub(super) context: &'b Context<'a>,
    pub(super) module: &'b ModuleState<'a>,
    pub(super) frames: Vec<Frame>,
    pub(super) active: Vec<Option<EvaluationKey>>,
    pub(super) active_constants: Vec<(PathBuf, String)>,
    pub(super) cache: Vec<EvaluationCacheEntry>,
    pub(super) constant_cache: Vec<((PathBuf, String), ConstantValue)>,
    pub(super) budget: Budget,
}

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(super) fn new(context: &'b Context<'a>, caller: &'b ModuleState<'a>) -> Self {
        Self {
            context,
            module: caller,
            frames: Vec::new(),
            active: Vec::new(),
            active_constants: Vec::new(),
            cache: Vec::new(),
            constant_cache: Vec::new(),
            budget: Budget {
                instructions: 0,
                values: 0,
            },
        }
    }

    pub(super) fn evaluate_arguments(
        &mut self,
        arguments: &[CallArgument],
    ) -> Result<Vec<ConstantValue>, EvalError> {
        evaluate_call_arguments(
            arguments,
            |expr| self.evaluate_expression(expr),
            |span| EvalError::new(span, "compile-time spread arguments require an array"),
        )
    }

    pub(super) fn call_entry(
        &mut self,
        key: FunctionKey,
        entry: &FunctionDeclaration,
        module: &'b ModuleState<'a>,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        if entry.is_async || entry.is_generator {
            return Err(EvalError::new(
                span,
                "compile-time functions cannot be async or generators",
            ));
        }
        let values = self.evaluate_arguments(arguments)?;
        // A reference argument can be mutated, and a reference result can be a
        // fresh allocation. Memoize only calls with value-semantic inputs/results.
        let cache_key = values
            .iter()
            .map(scalar_key)
            .collect::<Option<Vec<_>>>()
            .map(|arguments| (key.clone(), arguments, type_arguments.to_vec()));
        if let Some(cache_key) = &cache_key {
            if let Some((_, value)) = self.cache.iter().find(|(cached, _)| cached == cache_key) {
                let value = value.clone();
                self.charge_result(&value, span)?;
                return Ok(value);
            }
            if self
                .active
                .iter()
                .flatten()
                .any(|active| active == cache_key)
            {
                return Err(EvalError::new(
                    span,
                    format!(
                        "compile-time recursive dependency cycle through `{}`",
                        function_key_name(&key)
                    ),
                ));
            }
        }
        if self.active.len() >= RECURSION_BUDGET {
            return Err(EvalError::new(
                span,
                "compile-time evaluation recursion budget exceeded",
            ));
        }
        self.active.push(cache_key.clone());
        let previous_module = std::mem::replace(&mut self.module, module);
        let previous_frames = std::mem::take(&mut self.frames);
        let result = (|| {
            let frame = self.bind_parameters(entry, &values, type_arguments)?;
            self.frames.push(frame);
            self.execute_block(&entry.body)
        })();
        self.frames = previous_frames;
        self.module = previous_module;
        self.active.pop();
        let value = match result? {
            Completion::Return(value) => value,
            Completion::Normal | Completion::Break | Completion::Continue => {
                ConstantValue::Undefined
            }
            Completion::MatchYield { span, .. } => {
                return Err(EvalError::new(
                    span,
                    "compile-time yield must belong to a match branch",
                ));
            }
        };
        self.charge_result(&value, span)?;
        if let Some(cache_key) = cache_key {
            if !matches!(
                value,
                ConstantValue::Array(_) | ConstantValue::Annotation { .. }
            ) {
                self.cache.push((cache_key, value.clone()));
            }
        }
        Ok(value)
    }

    pub(super) fn bind_parameters(
        &mut self,
        entry: &FunctionDeclaration,
        values: &[ConstantValue],
        type_arguments: &[TypeNode],
    ) -> Result<Frame, EvalError> {
        let mut frame = Frame::default();
        for parameter in &entry.parameters {
            collect_binding_names(&parameter.pattern, &mut frame.bindings);
        }
        for (index, parameter) in entry.type_parameters.iter().enumerate() {
            frame.type_parameters.insert(parameter.name.name.clone());
            let value = type_arguments
                .get(index)
                .map(type_node_name)
                .unwrap_or_default();
            frame
                .values
                .insert(parameter.name.name.clone(), ConstantValue::String(value));
        }
        for (index, parameter) in entry.parameters.iter().enumerate() {
            self.frames.push(frame.clone());
            let value = if parameter.is_rest {
                ConstantValue::Array(values.get(index..).unwrap_or_default().to_vec().into())
            } else if let Some(value) = values
                .get(index)
                .filter(|value| !matches!(value, ConstantValue::Undefined))
            {
                value.clone()
            } else if let Some(default_value) = &parameter.default_value {
                let default_value = default_value.clone();
                match self.evaluate_expression(&default_value) {
                    Ok(value) => value,
                    Err(error) => {
                        self.frames.pop();
                        return Err(error);
                    }
                }
            } else {
                ConstantValue::Undefined
            };
            let mut evaluator = Some(&mut *self);
            let result = bind_pattern(&parameter.pattern, value, &mut frame.values, &mut evaluator);
            self.frames.pop();
            result?;
        }
        Ok(frame)
    }

    pub(super) fn charge(&mut self, span: Span, amount: usize) -> Result<(), EvalError> {
        self.budget.instructions =
            self.budget
                .instructions
                .checked_add(amount)
                .ok_or_else(|| {
                    EvalError::new(span, "compile-time evaluation instruction budget exceeded")
                })?;
        if self.budget.instructions > INSTRUCTION_BUDGET {
            return Err(EvalError::new(
                span,
                "compile-time evaluation instruction budget exceeded",
            ));
        }
        Ok(())
    }

    pub(super) fn charge_value(
        &mut self,
        value: &ConstantValue,
        span: Span,
    ) -> Result<(), EvalError> {
        self.charge_value_size(value_size(value), span)
    }

    pub(super) fn charge_value_size(&mut self, size: usize, span: Span) -> Result<(), EvalError> {
        self.budget.values = self.budget.values.checked_add(size).ok_or_else(|| {
            EvalError::new(span, "compile-time evaluation memory budget exceeded")
        })?;
        if self.budget.values > VALUE_BUDGET {
            return Err(EvalError::new(
                span,
                "compile-time evaluation memory budget exceeded",
            ));
        }
        Ok(())
    }

    pub(super) fn charge_result(
        &mut self,
        value: &ConstantValue,
        span: Span,
    ) -> Result<(), EvalError> {
        if value_size(value) > RESULT_SIZE_BUDGET {
            return Err(EvalError::new(
                span,
                "compile-time evaluation result-size budget exceeded",
            ));
        }
        Ok(())
    }

    pub(super) fn execute_block(
        &mut self,
        block: &BlockStatement,
    ) -> Result<Completion, EvalError> {
        self.execute_block_with_tail(block, false)
    }

    pub(super) fn execute_block_with_tail(
        &mut self,
        block: &BlockStatement,
        match_tail: bool,
    ) -> Result<Completion, EvalError> {
        self.frames.push(Frame {
            bindings: declared_value_bindings(&block.statements),
            ..Frame::default()
        });
        let result = self.execute_statements(&block.statements, match_tail);
        self.frames.pop();
        result
    }

    pub(super) fn execute_statements(
        &mut self,
        statements: &[Statement],
        match_tail: bool,
    ) -> Result<Completion, EvalError> {
        for (index, statement) in statements.iter().enumerate() {
            if match_tail && index + 1 == statements.len() {
                if let Some(tail) = match_tail_expression(statement) {
                    self.charge(statement.span, 1)?;
                    return Ok(Completion::MatchYield {
                        value: self.evaluate_expression(tail)?,
                        span: tail.span,
                    });
                }
            }
            match self.execute_statement(statement)? {
                Completion::Normal => {}
                completion => return Ok(completion),
            }
        }
        Ok(Completion::Normal)
    }

    pub(super) fn execute_statement(
        &mut self,
        statement: &Statement,
    ) -> Result<Completion, EvalError> {
        self.execute_statement_inner(statement)
            .or_else(|mut error| error.completion.take().map(|flow| *flow).ok_or(error))
    }

    pub(super) fn execute_statement_inner(
        &mut self,
        statement: &Statement,
    ) -> Result<Completion, EvalError> {
        self.charge(statement.span, 1)?;
        match &statement.kind {
            StatementKind::Variable(variable) => {
                self.execute_variable_statement(variable)?;
                Ok(Completion::Normal)
            }
            StatementKind::Expression(expression) => {
                if let ExpressionKind::Yield(yield_expression) =
                    &strip_parenthesized(&expression.expression).kind
                {
                    return Ok(Completion::MatchYield {
                        value: self.evaluate_match_yield(yield_expression)?,
                        span: yield_expression.span,
                    });
                }
                if let ExpressionKind::Match(arm) =
                    &strip_parenthesized(&expression.expression).kind
                {
                    self.evaluate_match(arm)?;
                } else {
                    self.evaluate_expression(&expression.expression)?;
                }
                Ok(Completion::Normal)
            }
            StatementKind::Return(return_statement) => {
                let value = match &return_statement.argument {
                    Some(argument) => self.evaluate_expression(argument)?,
                    None => ConstantValue::Undefined,
                };
                Ok(Completion::Return(value))
            }
            StatementKind::If(if_statement) => {
                let condition = self.evaluate_expression(&if_statement.condition)?;
                if crate::annotations::constant_is_truthy(&condition) {
                    self.execute_statement(&if_statement.then_branch)
                } else if let Some(else_branch) = &if_statement.else_branch {
                    self.execute_statement(else_branch)
                } else {
                    Ok(Completion::Normal)
                }
            }
            StatementKind::Block(block) => self.execute_block(block),
            StatementKind::While(while_statement) => {
                let mut iterations = 0usize;
                while crate::annotations::constant_is_truthy(
                    &self.evaluate_expression(&while_statement.condition)?,
                ) {
                    iterations += 1;
                    if iterations > INSTRUCTION_BUDGET {
                        return Err(EvalError::new(
                            while_statement.span,
                            "compile-time evaluation instruction budget exceeded",
                        ));
                    }
                    match self.execute_statement(&while_statement.body)? {
                        Completion::Normal | Completion::Continue => {}
                        Completion::Break => break,
                        completion => return Ok(completion),
                    }
                }
                Ok(Completion::Normal)
            }
            StatementKind::DoWhile(do_while) => loop {
                match self.execute_statement(&do_while.body)? {
                    Completion::Normal | Completion::Continue => {}
                    Completion::Break => break Ok(Completion::Normal),
                    completion => break Ok(completion),
                }
                if !crate::annotations::constant_is_truthy(
                    &self.evaluate_expression(&do_while.condition)?,
                ) {
                    break Ok(Completion::Normal);
                }
            },
            StatementKind::For(for_statement) => {
                self.frames.push(Frame::default());
                let result = self.execute_for(for_statement);
                self.frames.pop();
                result
            }
            StatementKind::ForIn(for_in) => {
                let source = self.evaluate_expression(&for_in.expression)?;
                let keys =
                    iteration_keys(source.as_array(), source.string_units()).ok_or_else(|| {
                        EvalError::new(
                            for_in.expression.span,
                            "compile-time for-in requires an array or String",
                        )
                    })?;
                self.execute_for_each(
                    &for_in.binding,
                    &for_in.body,
                    keys.map(ConstantValue::String),
                )
            }
            StatementKind::ForOf(for_of) => {
                if for_of.is_await {
                    return Err(EvalError::new(
                        statement.span,
                        "compile-time functions cannot use await",
                    ));
                }
                let iterable = self.evaluate_expression(&for_of.expression)?;
                let elements = iteration_values(
                    iterable.as_array(),
                    iterable.string_units(),
                    ConstantValue::from_utf16_string,
                )
                .ok_or_else(|| {
                    EvalError::new(
                        for_of.expression.span,
                        "compile-time for-of requires an array or String",
                    )
                })?;
                self.execute_for_each(&for_of.binding, &for_of.body, elements)
            }
            StatementKind::Break(_) => Ok(Completion::Break),
            StatementKind::Continue(_) => Ok(Completion::Continue),
            StatementKind::Empty => Ok(Completion::Normal),
            StatementKind::Try(_)
            | StatementKind::Using(_)
            | StatementKind::Function(_)
            | StatementKind::Export(_)
            | StatementKind::Class(_)
            | StatementKind::Enum(_)
            | StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Namespace(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
            | StatementKind::Import(_) => Err(EvalError::new(
                statement.span,
                "compile-time functions cannot execute this statement",
            )),
        }
    }

    pub(super) fn execute_for_each(
        &mut self,
        binding: &ForEachBinding,
        body: &Statement,
        elements: impl Iterator<Item = ConstantValue>,
    ) -> Result<Completion, EvalError> {
        for element in elements {
            self.frames.push(Frame::default());
            let result = self
                .bind_for_each_binding(binding, element)
                .and_then(|()| self.execute_statement(body));
            self.frames.pop();
            match result? {
                Completion::Normal | Completion::Continue => {}
                Completion::Break => break,
                completion => return Ok(completion),
            }
        }
        Ok(Completion::Normal)
    }

    pub(super) fn execute_for(
        &mut self,
        for_statement: &ForStatement,
    ) -> Result<Completion, EvalError> {
        match &for_statement.initializer {
            Some(ForInitializer::Variable(variable)) => {
                self.execute_variable_statement(variable)?;
            }
            Some(ForInitializer::Expression(expression)) => {
                self.evaluate_expression(expression)?;
            }
            None => {}
        }
        let mut iterations = 0usize;
        loop {
            if let Some(condition) = &for_statement.condition {
                if !crate::annotations::constant_is_truthy(&self.evaluate_expression(condition)?) {
                    break;
                }
            }
            iterations += 1;
            if iterations > INSTRUCTION_BUDGET {
                return Err(EvalError::new(
                    for_statement.span,
                    "compile-time evaluation instruction budget exceeded",
                ));
            }
            match self.execute_statement(&for_statement.body)? {
                Completion::Normal | Completion::Continue => {}
                Completion::Break => break,
                completion => return Ok(completion),
            }
            if let Some(update) = &for_statement.update {
                self.evaluate_expression(update)?;
            }
        }
        Ok(Completion::Normal)
    }

    pub(super) fn execute_variable_statement(
        &mut self,
        variable: &VariableStatement,
    ) -> Result<(), EvalError> {
        let frame = self.frames.last_mut().ok_or_else(|| {
            EvalError::new(
                variable.span,
                "compile-time evaluation frame is unavailable",
            )
        })?;
        for declarator in &variable.declarations {
            collect_binding_names(&declarator.pattern, &mut frame.bindings);
        }
        for declarator in &variable.declarations {
            let value = match &declarator.initializer {
                Some(initializer) => self.evaluate_expression(initializer)?,
                None => ConstantValue::Undefined,
            };
            self.charge_value(&value, declarator.span)?;
            let mut frame_values = self
                .frames
                .last()
                .map(|frame| frame.values.clone())
                .unwrap_or_default();
            let mut evaluator = Some(&mut *self);
            bind_pattern(
                &declarator.pattern,
                value,
                &mut frame_values,
                &mut evaluator,
            )?;
            if let Some(frame) = self.frames.last_mut() {
                frame.values = frame_values;
            }
        }
        Ok(())
    }

    pub(super) fn bind_for_each_binding(
        &mut self,
        binding: &ForEachBinding,
        value: ConstantValue,
    ) -> Result<(), EvalError> {
        match binding {
            ForEachBinding::Variable(variable) => {
                let Some(declarator) = variable.declarations.first() else {
                    return Ok(());
                };
                self.charge_value(&value, declarator.span)?;
                let frame = self.frames.last_mut().ok_or_else(|| {
                    EvalError::new(
                        variable.span,
                        "compile-time evaluation frame is unavailable",
                    )
                })?;
                collect_binding_names(&declarator.pattern, &mut frame.bindings);
                let mut frame_values = frame.values.clone();
                let mut evaluator = Some(&mut *self);
                bind_pattern(
                    &declarator.pattern,
                    value,
                    &mut frame_values,
                    &mut evaluator,
                )?;
                if let Some(frame) = self.frames.last_mut() {
                    frame.values = frame_values;
                }
                Ok(())
            }
            ForEachBinding::Expression(expression) => self.assign_expression(expression, value),
        }
    }

    pub(super) fn evaluate_expression(
        &mut self,
        expression: &Expression,
    ) -> Result<ConstantValue, EvalError> {
        let value = self
            .evaluate_chain(expression)?
            .unwrap_or(ConstantValue::Undefined);
        Ok(value)
    }

    pub(super) fn evaluate_chain(
        &mut self,
        expression: &Expression,
    ) -> Result<ChainValue, EvalError> {
        self.charge(expression.span, 1)?;
        let value = match &expression.kind {
            ExpressionKind::IntLiteral(text) => parse_number(text, expression.span),
            ExpressionKind::FloatLiteral(text) => parse_bigint(text, expression.span),
            ExpressionKind::StringLiteral(string) => {
                Ok(ConstantValue::String(string.value.clone()))
            }
            ExpressionKind::BooleanLiteral(value) => Ok(ConstantValue::Boolean(*value)),
            ExpressionKind::NullLiteral => Ok(ConstantValue::Null),
            ExpressionKind::UndefinedLiteral => Ok(ConstantValue::Undefined),
            ExpressionKind::Parenthesized(inner) => self.evaluate_expression(inner),
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                let value = self.evaluate_expression(inner)?;
                crate::evaluation::checked_cast(value, type_node, &self.module.cast_types, |name| {
                    self.frames
                        .iter()
                        .any(|frame| frame.type_parameters.contains(name))
                })
                .map_err(|message| EvalError::new(expression.span, message))
            }
            ExpressionKind::Identifier(identifier) => {
                self.lookup_identifier(identifier, expression.span)
            }
            ExpressionKind::ArrayLiteral(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(self.evaluate_expression(expression)?);
                        }
                        ArrayElement::Spread(spread) => {
                            match self.evaluate_expression(&spread.argument)? {
                                ConstantValue::Array(elements) => {
                                    values.extend(elements.snapshot().iter().cloned())
                                }
                                _ => {
                                    return Err(EvalError::new(
                                        spread.span,
                                        "compile-time array spread requires an array",
                                    ));
                                }
                            }
                        }
                        ArrayElement::Hole => values.push(ConstantValue::Undefined),
                    }
                }
                let value = ConstantValue::Array(values.into());
                self.charge_value(&value, expression.span)?;
                Ok(value)
            }
            ExpressionKind::Unary { operator, operand } => self.evaluate_unary(*operator, operand),
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => self.evaluate_binary(*operator, left, right, expression.span),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.evaluate_expression(condition)?;
                if crate::annotations::constant_is_truthy(&condition) {
                    self.evaluate_expression(when_true)
                } else {
                    self.evaluate_expression(when_false)
                }
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                let place = self.resolve_place(target)?;
                let current = if *operator == AssignmentOperator::Assign {
                    None
                } else {
                    Some(self.read_place(&place, target.span)?)
                };
                if let Some(current) = &current {
                    let short_circuit = match operator {
                        AssignmentOperator::LogicalAndAssign => {
                            !crate::annotations::constant_is_truthy(current)
                        }
                        AssignmentOperator::LogicalOrAssign => {
                            crate::annotations::constant_is_truthy(current)
                        }
                        AssignmentOperator::NullishAssign => {
                            !matches!(current, ConstantValue::Null | ConstantValue::Undefined)
                        }
                        _ => false,
                    };
                    if short_circuit {
                        return Ok(Some(current.clone()));
                    }
                }
                let value = self.evaluate_expression(value)?;
                let value = if *operator == AssignmentOperator::Assign {
                    value
                } else {
                    let Some(current) = current else {
                        return Err(EvalError::new(
                            expression.span,
                            "compile-time compound assignment is missing its current value",
                        ));
                    };
                    match operator {
                        AssignmentOperator::LogicalAndAssign
                        | AssignmentOperator::LogicalOrAssign
                        | AssignmentOperator::NullishAssign => value,
                        _ => self.apply_binary(
                            assignment_binary_operator(*operator),
                            current,
                            value,
                            expression.span,
                        )?,
                    }
                };
                self.write_place(place, value.clone(), target.span)?;
                Ok(value)
            }
            ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                let place = self.resolve_place(operand)?;
                let current = self.read_place(&place, operand.span)?;
                let delta = match operator {
                    UpdateOperator::Increment => 1,
                    UpdateOperator::Decrement => -1,
                };
                let value = match current {
                    ConstantValue::Int(value) => {
                        ConstantValue::Int(value.checked_add(delta).ok_or_else(|| {
                            EvalError::new(expression.span, "compile-time integer overflow")
                        })?)
                    }
                    ConstantValue::Float(value) => ConstantValue::Float(value + delta as f64),
                    _ => {
                        return Err(EvalError::new(
                            expression.span,
                            "compile-time update expressions require an Int or Float",
                        ));
                    }
                };
                self.write_place(place, value.clone(), operand.span)?;
                Ok(if *prefix { value } else { current })
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                optional,
                ..
            } => {
                return self.evaluate_call(
                    callee,
                    type_arguments,
                    arguments,
                    *optional,
                    expression.span,
                )
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                let Some(object) = chain_receiver(self.evaluate_chain(object)?, *optional) else {
                    return Ok(None);
                };
                let index = self.evaluate_expression(index)?;
                crate::annotations::evaluate_constant_index(&object, &index, expression.span)
                    .map_err(annotated_eval_error)
            }
            ExpressionKind::Template(template) => self.evaluate_template(template),
            ExpressionKind::Match(match_expression) => {
                self.evaluate_match(match_expression)?.ok_or_else(|| {
                    EvalError::new(
                        expression.span,
                        "compile-time match arm must produce a value",
                    )
                })
            }
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => return self.evaluate_member(object, property, *optional, expression.span),
            ExpressionKind::Await(_)
            | ExpressionKind::Import(_)
            | ExpressionKind::New { .. }
            | ExpressionKind::This
            | ExpressionKind::Super
            | ExpressionKind::Arrow(_)
            | ExpressionKind::Function(_)
            | ExpressionKind::Class(_)
            | ExpressionKind::Quote(_)
            | ExpressionKind::Annotation(_)
            | ExpressionKind::InstanceOf { .. } => Err(EvalError::new(
                expression.span,
                "compile-time functions cannot use this expression",
            )),
            ExpressionKind::Yield(yield_expression) => Err(EvalError::new(
                yield_expression.span,
                "compile-time yield must be a match branch statement or result expression",
            )),
        }?;
        Ok(Some(value))
    }

    pub(super) fn evaluate_call(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        optional: bool,
        span: Span,
    ) -> Result<ChainValue, EvalError> {
        let conversion = self
            .module
            .semantics
            .prelude_callee(callee, |name| {
                self.has_frame_binding(name) || self.module.declares_value(name)
            })
            .and_then(ConstantConversion::from_std_name);
        if let Some(conversion) = conversion {
            let values = self.evaluate_arguments(arguments)?;
            let [value] = values.as_slice() else {
                return Err(EvalError::new(
                    span,
                    "compile-time conversions require exactly one argument",
                ));
            };
            return crate::annotations::apply_constant_conversion(conversion, value.clone(), span)
                .map(Some)
                .map_err(annotated_eval_error);
        }
        let (key, binding_module) = match self.resolve_call_target(callee, span) {
            Ok(target) => target,
            Err(error) if optional || callee_contains_optional_link(callee) => {
                if chain_receiver(self.evaluate_chain(callee)?, optional).is_none() {
                    return Ok(None);
                }
                self.evaluate_arguments(arguments)?;
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let (entry, module) = self.context.function_entry(binding_module, &key)?;
        self.call_entry(key, entry, module, arguments, type_arguments, span)
            .map(Some)
    }

    pub(super) fn resolve_call_target(
        &self,
        callee: &Expression,
        span: Span,
    ) -> Result<(FunctionKey, &'b ModuleState<'a>), EvalError> {
        let invalid_callee = || {
            EvalError::new(
                span,
                "compile-time calls must target a named compile-time function or conversion",
            )
        };
        let (name, binding_module) = match &strip_parenthesized(callee).kind {
            ExpressionKind::Identifier(identifier) => {
                let module = self.binding_module(identifier).ok_or_else(invalid_callee)?;
                if identifier.quote_origin.is_none() && self.has_frame_binding(&identifier.name) {
                    return Err(EvalError::new(
                        span,
                        format!(
                            "compile-time binding `{}` is not a compile-time function",
                            identifier.name
                        ),
                    ));
                }
                (Cow::Borrowed(identifier.name.as_str()), module)
            }
            _ => {
                let (namespace, property) = namespace_callee(callee).ok_or_else(invalid_callee)?;
                let module = self.binding_module(namespace).ok_or_else(invalid_callee)?;
                if (namespace.quote_origin.is_none() && self.has_frame_binding(&namespace.name))
                    || module.declares_value(&namespace.name)
                    || !module.imports.namespaces.contains_key(&namespace.name)
                {
                    return Err(invalid_callee());
                }
                (Cow::Owned(format!("{}.{property}", namespace.name)), module)
            }
        };
        let key = self
            .context
            .resolve_local(binding_module, &name)
            .map_err(|error| EvalError::new(span, error.message))?;
        Ok((key, binding_module))
    }

    pub(super) fn has_frame_binding(&self, name: &str) -> bool {
        self.frames
            .iter()
            .any(|frame| frame.values.contains_key(name) || frame.bindings.contains(name))
    }

    pub(super) fn binding_module(&self, identifier: &Identifier) -> Option<&'b ModuleState<'a>> {
        match identifier.quote_origin.as_deref() {
            Some(origin) => self.context.quote_definition(origin),
            None => Some(self.module),
        }
    }

    pub(super) fn lookup(&mut self, name: &str, span: Span) -> Result<ConstantValue, EvalError> {
        if let Some(value) = self.lookup_optional(name) {
            return Ok(value);
        }
        let module = self.module;
        if !self.has_frame_binding(name) {
            if let Some(initializer) = module.constants.get(name).copied() {
                return self.evaluate_module_constant(module, name, initializer);
            }
            if let Some((owner, name, initializer)) = module
                .imports
                .named
                .get(name)
                .filter(|import| !import.type_only && !module.declares_value(name))
                .and_then(|import| self.context.exported_constant(&import.export))
            {
                return self.evaluate_module_constant(owner, name, initializer);
            }
        }
        Err(EvalError::new(
            span,
            format!("unknown compile-time binding `{name}`"),
        ))
    }

    pub(super) fn lookup_identifier(
        &mut self,
        identifier: &Identifier,
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        let Some(origin) = identifier.quote_origin.as_deref() else {
            return self.lookup(&identifier.name, span);
        };
        let definition = self.binding_module(identifier).ok_or_else(|| {
            EvalError::new(
                origin.invocation,
                format!(
                    "cannot find quoted constant `{}` in its definition scope",
                    identifier.name
                ),
            )
        })?;
        let previous = std::mem::replace(&mut self.module, definition);
        let frames = std::mem::take(&mut self.frames);
        let result = self.lookup(&identifier.name, origin.invocation);
        self.frames = frames;
        self.module = previous;
        result
    }

    pub(super) fn lookup_optional(&self, name: &str) -> Option<ConstantValue> {
        self.frames
            .iter()
            .rev()
            .find_map(|frame| frame.values.get(name).cloned())
    }

    pub(super) fn evaluate_module_constant(
        &mut self,
        module: &'b ModuleState<'a>,
        name: &str,
        initializer: &Expression,
    ) -> Result<ConstantValue, EvalError> {
        let key = (module.path.clone(), name.to_owned());
        if let Some(value) = self
            .constant_cache
            .iter()
            .find(|(cached_key, _)| cached_key == &key)
            .map(|(_, value)| value.clone())
        {
            return Ok(value);
        }
        if self.active_constants.contains(&key) {
            return Err(EvalError::new(
                initializer.span,
                format!("compile-time constant cycle through `{name}`"),
            ));
        }
        self.active_constants.push(key.clone());
        let previous_module = std::mem::replace(&mut self.module, module);
        let frames = std::mem::take(&mut self.frames);
        let result = self.evaluate_expression(initializer);
        self.frames = frames;
        self.module = previous_module;
        self.active_constants.pop();
        let mut value = result?;
        self.charge_value(&value, initializer.span)?;
        module.share_constant_array(name, initializer.span, &mut value);
        self.constant_cache.push((key, value.clone()));
        Ok(value)
    }

    pub(super) fn assign_expression(
        &mut self,
        expression: &Expression,
        value: ConstantValue,
    ) -> Result<(), EvalError> {
        let place = self.resolve_place(expression)?;
        self.write_place(place, value, expression.span)
    }

    pub(super) fn read_place(
        &mut self,
        place: &Place<'_>,
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        match place {
            Place::Binding(id) => self.lookup_identifier(id, span),
            Place::Element(array, index) => array
                .snapshot()
                .get(*index)
                .cloned()
                .ok_or_else(|| EvalError::new(span, "array index is out of bounds")),
        }
    }

    pub(super) fn write_place(
        &mut self,
        place: Place<'_>,
        value: ConstantValue,
        span: Span,
    ) -> Result<(), EvalError> {
        match place {
            Place::Binding(id) => {
                for frame in self.frames.iter_mut().rev() {
                    if let Some(slot) = frame.values.get_mut(&id.name) {
                        *slot = value;
                        return Ok(());
                    }
                }
                Err(EvalError::new(
                    span,
                    format!("unknown compile-time binding `{}`", id.name),
                ))
            }
            Place::Element(array, index) => self
                .context
                .array_writes
                .borrow_mut()
                .set(&array, index, value)
                .map_err(|msg| EvalError::new(span, msg)),
        }
    }

    pub(super) fn resolve_place<'e>(
        &mut self,
        expression: &'e Expression,
    ) -> Result<Place<'e>, EvalError> {
        let expression = strip_parenthesized(expression);
        match &expression.kind {
            ExpressionKind::Identifier(id) => Ok(Place::Binding(id)),
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                if *optional {
                    return Err(EvalError::new(
                        expression.span,
                        "compile-time optional indexing cannot be assigned",
                    ));
                }
                let object_value = self.evaluate_expression(object)?;
                let index_value = self.evaluate_expression(index)?;
                let index = crate::annotations::constant_index_value(&index_value, index.span)
                    .map_err(annotated_eval_error)?;
                match object_value {
                    ConstantValue::Array(elements) => {
                        if index >= elements.len() {
                            return Err(EvalError::new(
                                expression.span,
                                "annotation constant array index is out of bounds",
                            ));
                        }
                        Ok(Place::Element(elements, index))
                    }
                    value if value.is_string() => Err(EvalError::new(
                        expression.span,
                        "annotation constant String values are immutable and cannot be indexed for assignment",
                    )),
                    other => Err(EvalError::new(
                        expression.span,
                        format!(
                            "compile-time index assignment is not supported for `{}` values",
                            other.category()
                        ),
                    )),
                }
            }
            ExpressionKind::Member { .. } => Err(EvalError::new(
                expression.span,
                "compile-time member assignments are not supported; only identifiers and array indices are writable",
            )),
            _ => Err(EvalError::new(
                expression.span,
                "compile-time assignments only support identifiers and array indices",
            )),
        }
    }

    pub(super) fn evaluate_unary(
        &mut self,
        operator: UnaryOperator,
        operand: &Expression,
    ) -> Result<ConstantValue, EvalError> {
        let value = self.evaluate_expression(operand)?;
        crate::annotations::apply_constant_unary(operator, value, operand.span)
            .map_err(annotated_eval_error)
    }

    pub(super) fn evaluate_binary(
        &mut self,
        operator: BinaryOperator,
        left: &Expression,
        right: &Expression,
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        let left_value = self.evaluate_expression(left)?;
        let left_truthy = crate::annotations::constant_is_truthy(&left_value);
        match operator {
            BinaryOperator::LogicalAnd if !left_truthy => return Ok(left_value),
            BinaryOperator::LogicalOr if left_truthy => return Ok(left_value),
            BinaryOperator::NullishCoalescing
                if !matches!(left_value, ConstantValue::Null | ConstantValue::Undefined) =>
            {
                return Ok(left_value);
            }
            _ => {}
        }
        let right_value = self.evaluate_expression(right)?;
        match operator {
            BinaryOperator::LogicalAnd
            | BinaryOperator::LogicalOr
            | BinaryOperator::NullishCoalescing => Ok(right_value),
            _ => self.apply_binary(operator, left_value, right_value, span),
        }
    }

    pub(super) fn apply_binary(
        &mut self,
        operator: BinaryOperator,
        left: ConstantValue,
        right: ConstantValue,
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        match (operator, left, right) {
            (BinaryOperator::Add, ConstantValue::String(left), ConstantValue::String(right)) => {
                let size = left.len().saturating_add(right.len()).saturating_add(1);
                self.charge_value_size(size, span)?;
                Ok(ConstantValue::String(left + &right))
            }
            (operator, left, right) => {
                let value = crate::annotations::apply_constant_binary(operator, left, right, span)
                    .map_err(annotated_eval_error)?;
                if value.is_string() {
                    self.charge_value(&value, span)?;
                }
                Ok(value)
            }
        }
    }

    pub(super) fn evaluate_template(
        &mut self,
        template: &TemplateLiteral,
    ) -> Result<ConstantValue, EvalError> {
        let mut value = Utf16String::default();
        for (index, quasi) in template.quasis.iter().enumerate() {
            crate::annotations::push_cooked_utf16_quasi(&mut value, &quasi.raw);
            if let Some(expression) = template.expressions.get(index) {
                let expression_value = self.evaluate_expression(expression)?;
                let Some(text) = crate::annotations::constant_to_string(&expression_value) else {
                    return Err(EvalError::new(
                        expression.span,
                        "compile-time template interpolation cannot convert the value to String",
                    ));
                };
                value.push_string(&text);
            }
        }
        let value = ConstantValue::from_utf16_string(value);
        self.charge_value(&value, template.span)?;
        Ok(value)
    }

    pub(super) fn evaluate_match(
        &mut self,
        expression: &MatchExpression,
    ) -> Result<Option<ConstantValue>, EvalError> {
        let subject = self.evaluate_expression(&expression.subject)?;
        for arm in &expression.arms {
            let mut bindings = HashMap::new();
            if !self.match_pattern(&arm.pattern.kind, &subject, &mut bindings)? {
                continue;
            }
            if let Some(guard) = &arm.guard {
                self.frames.push(Frame {
                    values: bindings.clone(),
                    ..Frame::default()
                });
                let guard_value = self.evaluate_expression(guard);
                self.frames.pop();
                if !crate::annotations::constant_is_truthy(&guard_value?) {
                    continue;
                }
            }
            self.frames.push(Frame {
                values: bindings,
                ..Frame::default()
            });
            let result = match &arm.body {
                MatchArmBody::Expression(expression) => {
                    if let ExpressionKind::Yield(yield_expression) =
                        &strip_parenthesized(expression).kind
                    {
                        self.evaluate_match_yield(yield_expression)
                    } else {
                        self.evaluate_expression(expression)
                    }
                }
                .map(Some),
                MatchArmBody::Block(block) => {
                    self.execute_block_with_tail(block, true)
                        .and_then(|flow| match flow {
                            Completion::MatchYield { value, .. } => Ok(Some(value)),
                            Completion::Normal => Ok(None),
                            completion => Err(EvalError {
                                span: arm.span,
                                message: "match control flow escaped its statement".to_owned(),
                                completion: Some(Box::new(completion)),
                            }),
                        })
                }
            };
            self.frames.pop();
            return result;
        }
        Err(EvalError::new(
            expression.span,
            "compile-time match has no matching arm",
        ))
    }

    pub(super) fn evaluate_match_yield(
        &mut self,
        expression: &YieldExpression,
    ) -> Result<ConstantValue, EvalError> {
        if expression.delegate {
            return Err(EvalError::new(
                expression.span,
                "compile-time match cannot delegate yield",
            ));
        }
        let value = match &expression.argument {
            Some(argument) => self.evaluate_expression(argument)?,
            None => ConstantValue::Undefined,
        };
        self.charge_value(&value, expression.span)?;
        Ok(value)
    }

    pub(super) fn match_pattern(
        &mut self,
        pattern: &PatternKind,
        subject: &ConstantValue,
        bindings: &mut HashMap<String, ConstantValue>,
    ) -> Result<bool, EvalError> {
        match pattern {
            PatternKind::Wildcard | PatternKind::Hole => Ok(true),
            PatternKind::Binding(name) => {
                bindings.insert(name.name.clone(), subject.clone());
                Ok(true)
            }
            PatternKind::Literal(literal) => Ok(
                crate::annotations::constant_matches_pattern_literal(subject, literal),
            ),
            PatternKind::Or(patterns) => {
                for alternative in patterns {
                    let mut alternative_bindings = HashMap::new();
                    if self.match_pattern(&alternative.kind, subject, &mut alternative_bindings)? {
                        bindings.extend(alternative_bindings);
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            PatternKind::Array(array_pattern) => {
                let ConstantValue::Array(elements) = subject else {
                    return Ok(false);
                };
                let elements = elements.snapshot();
                let rest_position = array_pattern
                    .elements
                    .iter()
                    .position(|element| matches!(element.kind, PatternKind::Rest(_)));
                if let Some(rest_index) = rest_position {
                    if array_pattern
                        .elements
                        .iter()
                        .enumerate()
                        .any(|(index, element)| {
                            index != rest_index && matches!(element.kind, PatternKind::Rest(_))
                        })
                        || rest_index + 1 != array_pattern.elements.len()
                    {
                        return Err(EvalError::new(
                            array_pattern.span,
                            "compile-time array patterns allow one trailing rest pattern",
                        ));
                    }
                    if elements.len() < rest_index {
                        return Ok(false);
                    }
                    for (index, element) in array_pattern.elements.iter().enumerate() {
                        if index == rest_index {
                            let PatternKind::Rest(inner) = &element.kind else {
                                unreachable!("checked rest pattern position");
                            };
                            let rest = ConstantValue::Array(elements[rest_index..].to_vec().into());
                            if !self.match_pattern(&inner.kind, &rest, bindings)? {
                                return Ok(false);
                            }
                        } else if !self.match_pattern(&element.kind, &elements[index], bindings)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                } else {
                    if elements.len() != array_pattern.elements.len() {
                        return Ok(false);
                    }
                    for (index, element) in array_pattern.elements.iter().enumerate() {
                        if !self.match_pattern(&element.kind, &elements[index], bindings)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
            }
            PatternKind::Rest(_) => Err(EvalError::new(
                arm_pattern_span(pattern),
                "a rest pattern is only valid inside an array pattern",
            )),
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                let ConstantValue::Enum {
                    name: actual_name,
                    member: actual_member,
                } = subject
                else {
                    return Ok(false);
                };
                let scope = crate::annotations::nominal::DeclarationScope {
                    project: &self.context.linked,
                    path: &self.module.path,
                };
                if let Some(crate::project::LinkedType::Enum {
                    declaration,
                    canonical,
                }) = scope.lookup(&name.segments, name.span, true)
                {
                    return Ok(payload.is_none()
                        && *actual_name
                            == crate::annotations::nominal::enum_identity(
                                &canonical,
                                &declaration,
                            )
                        && crate::pattern_values::same_enum_member(
                            &declaration,
                            actual_member,
                            &member.name,
                        ));
                }
                let expected_name = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if *actual_name != expected_name {
                    return Ok(false);
                }
                if actual_member != &member.name
                    && !self.module.enums.get(&expected_name).is_some_and(|decl| {
                        crate::pattern_values::same_enum_member(decl, actual_member, &member.name)
                    })
                {
                    return Ok(false);
                }
                if let Some(_expected_payload) = payload {
                    return Err(EvalError::new(
                        name.span,
                        "compile-time match does not support data-carrying enum variants",
                    ));
                }
                Ok(true)
            }
            PatternKind::FloatConstant(name) => Ok(matches!(subject, ConstantValue::Float(value)
                if crate::pattern_values::matches_special_number(&name.name, *value))),
            PatternKind::Type { .. } => Err(EvalError::new(
                arm_pattern_span(pattern),
                "compile-time match does not support this pattern",
            )),
        }
    }

    pub(super) fn evaluate_member(
        &mut self,
        object: &Expression,
        property: &Identifier,
        optional: bool,
        span: Span,
    ) -> Result<ChainValue, EvalError> {
        if let Some(path) = crate::annotations::nominal::member_path(object) {
            if path[0].quote_origin.is_some() || !self.has_frame_binding(&path[0].name) {
                let scope = crate::annotations::nominal::DeclarationScope {
                    project: &self.context.linked,
                    path: &self.module.path,
                };
                if let Some(crate::project::LinkedType::Enum {
                    declaration,
                    canonical,
                }) = scope.lookup(&path, object.span, true)
                {
                    return crate::annotations::nominal::enum_constant(
                        &declaration,
                        &canonical,
                        property,
                    )
                    .map(Some)
                    .map_err(annotated_eval_error);
                }
            }
        }
        let binding = match &strip_parenthesized(object).kind {
            ExpressionKind::Identifier(identifier)
                if identifier.quote_origin.is_some()
                    || !self.has_frame_binding(&identifier.name) =>
            {
                self.binding_module(identifier)
                    .map(|module| (identifier, module))
            }
            _ => None,
        };
        if let Some((identifier, module)) = binding {
            if !module.declares_value(&identifier.name) {
                if let Some((owner, name, initializer)) = self
                    .context
                    .namespace_export(module, &identifier.name, &property.name)
                    .and_then(|export| self.context.exported_constant(export))
                {
                    return self
                        .evaluate_module_constant(owner, name, initializer)
                        .map(Some);
                }
            }
        }
        let enum_binding = binding.and_then(|(identifier, module)| {
            module
                .enums
                .get(&identifier.name)
                .map(|declaration| (identifier, declaration))
        });
        let Some((identifier, enum_declaration)) = enum_binding else {
            let Some(value) = chain_receiver(self.evaluate_chain(object)?, optional) else {
                return Ok(None);
            };
            if property.name == "length" {
                return crate::annotations::evaluate_constant_length(value, span)
                    .map(Some)
                    .map_err(annotated_eval_error);
            }
            return Err(EvalError::new(
                property.span,
                format!(
                    "cannot read compile-time member `{}` of `{}`",
                    property.name,
                    value.category()
                ),
            ));
        };
        let member = enum_declaration
            .members
            .iter()
            .find(|member| member.name.name == property.name)
            .ok_or_else(|| {
                EvalError::new(
                    property.span,
                    format!(
                        "unknown enum member `{}.{}`",
                        identifier.name, property.name
                    ),
                )
            })?;
        if member.fields.is_some() {
            return Err(EvalError::new(
                span,
                "compile-time evaluation cannot construct data-carrying enum members",
            ));
        }
        Ok(Some(ConstantValue::Enum {
            name: identifier.name.clone(),
            member: property.name.clone(),
        }))
    }
}
