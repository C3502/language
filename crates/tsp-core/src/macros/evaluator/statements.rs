//! Macro evaluator: block and control-flow statement evaluation.

use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn execute_block(&mut self, block: &BlockStatement) -> MacroResult<Flow> {
        self.execute_block_with_tail(block, false)
    }

    pub(in crate::macros) fn execute_block_with_tail(
        &mut self,
        block: &BlockStatement,
        match_tail: bool,
    ) -> MacroResult<Flow> {
        self.push_block_scope(block);
        let result = (|| {
            for (index, statement) in block.statements.iter().enumerate() {
                if match_tail && index + 1 == block.statements.len() {
                    if let Some(tail) = crate::compile_time::match_tail_expression(statement) {
                        self.state.tick(statement.span)?;
                        return self.evaluate_expression(tail).map(Flow::MatchYield);
                    }
                }
                let flow = self.execute_statement(statement)?;
                if !matches!(flow, Flow::None) {
                    return Ok(flow);
                }
            }
            Ok(Flow::None)
        })();
        self.pop_scope();
        result
    }

    pub(in crate::macros) fn execute_statement(
        &mut self,
        statement: &Statement,
    ) -> MacroResult<Flow> {
        self.execute_statement_inner(statement)
            .or_else(|mut error| error.flow.take().map(|flow| *flow).ok_or(error))
    }

    pub(in crate::macros) fn execute_statement_inner(
        &mut self,
        statement: &Statement,
    ) -> MacroResult<Flow> {
        self.state.tick(statement.span)?;
        match &statement.kind {
            StatementKind::Function(function) => {
                let closure = self.closure_from_function_declaration(function);
                self.bind(function.name.name.clone(), MacroValue::Closure(closure));
                Ok(Flow::None)
            }
            StatementKind::Class(class) => {
                let data = self.define_local_class(class)?;
                self.bind(class.name.name.clone(), MacroValue::Class(data));
                Ok(Flow::None)
            }
            StatementKind::Enum(declaration) => {
                let data = self.define_local_enum(declaration)?;
                self.bind(declaration.name.name.clone(), MacroValue::Enum(data));
                Ok(Flow::None)
            }
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    let value = match &declaration.initializer {
                        Some(initializer) => self.evaluate_expression(initializer)?,
                        None => MacroValue::Undefined,
                    };
                    self.bind_parameter_pattern(&declaration.pattern, value)?;
                }
                Ok(Flow::None)
            }
            StatementKind::Return(return_statement) => {
                let value = match &return_statement.argument {
                    Some(argument) => self.evaluate_expression(argument)?,
                    None => MacroValue::Void,
                };
                Ok(Flow::Return(value))
            }
            StatementKind::If(if_statement) => {
                if truthy(&self.evaluate_expression(&if_statement.condition)?) {
                    self.execute_statement(&if_statement.then_branch)
                } else if let Some(else_branch) = &if_statement.else_branch {
                    self.execute_statement(else_branch)
                } else {
                    Ok(Flow::None)
                }
            }
            StatementKind::Block(block) => self.execute_block(block),
            StatementKind::Expression(expression) => {
                match &crate::compile_time::strip_parenthesized(&expression.expression).kind {
                    ExpressionKind::Yield(value) => {
                        return self.evaluate_match_yield(value).map(Flow::MatchYield)
                    }
                    ExpressionKind::Match(arm) => {
                        self.evaluate_match(arm.span, arm)?;
                    }
                    _ => {
                        self.evaluate_expression(&expression.expression)?;
                    }
                }
                Ok(Flow::None)
            }
            StatementKind::While(while_statement) => {
                while truthy(&self.evaluate_expression(&while_statement.condition)?) {
                    self.state.tick(while_statement.span)?;
                    match self.execute_statement(&while_statement.body)? {
                        Flow::None | Flow::Continue => {}
                        Flow::Break => break,
                        flow => return Ok(flow),
                    }
                }
                Ok(Flow::None)
            }
            StatementKind::DoWhile(do_while) => {
                loop {
                    self.state.tick(do_while.span)?;
                    match self.execute_statement(&do_while.body)? {
                        Flow::None | Flow::Continue => {}
                        Flow::Break => break,
                        flow => return Ok(flow),
                    }
                    if !truthy(&self.evaluate_expression(&do_while.condition)?) {
                        break;
                    }
                }
                Ok(Flow::None)
            }
            StatementKind::For(for_statement) => {
                self.scopes.push(HashMap::new());
                let result = self.execute_for(for_statement);
                self.pop_scope();
                result
            }
            StatementKind::ForIn(loop_) => {
                let source = self.evaluate_expression(&loop_.expression)?;
                let keys =
                    crate::compile_time::iteration_keys(source.as_array(), source.string_units())
                        .ok_or_else(|| {
                        MacroError::new(
                            loop_.expression.span,
                            "macro-execution",
                            "macro for-in requires an array or String",
                        )
                    })?;
                self.execute_for_each(
                    &loop_.binding,
                    &loop_.body,
                    loop_.span,
                    keys.map(MacroValue::String),
                )
            }
            StatementKind::ForOf(loop_) if !loop_.is_await => {
                let source = self.evaluate_expression(&loop_.expression)?;
                if let MacroValue::Iterator(iterator) = source {
                    return self.execute_for_each_iterator(
                        &loop_.binding,
                        &loop_.body,
                        loop_.span,
                        iterator,
                    );
                }
                let elements = self.iterable_values(&source, loop_.expression.span)?;
                self.execute_for_each(
                    &loop_.binding,
                    &loop_.body,
                    loop_.span,
                    elements.into_iter(),
                )
            }
            StatementKind::Break(_) => Ok(Flow::Break),
            StatementKind::Continue(_) => Ok(Flow::Continue),
            StatementKind::Empty => Ok(Flow::None),
            StatementKind::Try(try_statement) => self.execute_try(try_statement),
            _ => Err(MacroError::new(
                statement.span,
                "macro-unsupported",
                format!(
                    "{} is not supported in the synchronous macro interpreter",
                    statement_kind_name(&statement.kind)
                ),
            )),
        }
    }

    fn execute_try(&mut self, statement: &TryStatement) -> MacroResult<Flow> {
        let mut result = self.execute_block(&statement.body);
        let thrown = match &result {
            Err(error) => error.throw_value.as_deref().cloned(),
            Ok(_) => None,
        };
        if let Some(thrown) = thrown {
            for clause in &statement.catch_clauses {
                self.scopes.push(HashMap::new());
                let matched = (|| {
                    if let Some(parameter) = &clause.parameter {
                        if let Some(pattern) = &parameter.pattern {
                            if !self.pattern_matches(pattern, &thrown)? {
                                return Ok(false);
                            }
                        } else if let Some(type_node) = &parameter.type_node {
                            let matches = MacroParameterTypes::new(
                                &self.world.modules[self.module].types,
                                &[],
                            )
                            .matches(&thrown, type_node);
                            if !matches {
                                return Ok(false);
                            }
                        }
                        if let Some(guard) = &parameter.guard {
                            if !truthy(&self.evaluate_expression(guard)?) {
                                return Ok(false);
                            }
                        }
                        if parameter.pattern.is_none() {
                            self.bind(parameter.name.name.clone(), thrown.clone());
                        }
                    }
                    Ok(true)
                })();
                match matched {
                    Ok(true) => {
                        let caught = self.execute_block(&clause.body);
                        self.pop_scope();
                        result = caught;
                        break;
                    }
                    Ok(false) => self.pop_scope(),
                    Err(error) => {
                        self.pop_scope();
                        result = Err(error);
                        break;
                    }
                }
            }
        }
        if let Some(finally_body) = &statement.finally_body {
            match self.execute_block(finally_body)? {
                Flow::None => {}
                flow => return Ok(flow),
            }
        }
        result
    }

    pub(in crate::macros) fn execute_for_each(
        &mut self,
        binding: &ForEachBinding,
        body: &Statement,
        span: Span,
        elements: impl Iterator<Item = MacroValue>,
    ) -> MacroResult<Flow> {
        for value in elements {
            self.state.tick(span)?;
            self.scopes.push(HashMap::new());
            let result = (|| {
                match binding {
                    ForEachBinding::Variable(declaration) => {
                        self.bind_parameter_pattern(&declaration.declarations[0].pattern, value)?
                    }
                    ForEachBinding::Expression(target) => {
                        let place = self.resolve_place(target)?;
                        self.write_place(place, value, target.span)?;
                    }
                }
                self.execute_statement(body)
            })();
            self.pop_scope();
            match result? {
                Flow::Break => break,
                Flow::None | Flow::Continue => {}
                flow => return Ok(flow),
            }
        }
        Ok(Flow::None)
    }

    fn execute_for_each_iterator(
        &mut self,
        binding: &ForEachBinding,
        body: &Statement,
        span: Span,
        iterator: std::rc::Rc<std::cell::RefCell<MacroIterator>>,
    ) -> MacroResult<Flow> {
        loop {
            self.state.tick(span)?;
            let Some(value) = self.iterator_next(&iterator, span)? else {
                break;
            };
            self.scopes.push(HashMap::new());
            let result = (|| {
                match binding {
                    ForEachBinding::Variable(declaration) => {
                        self.bind_parameter_pattern(&declaration.declarations[0].pattern, value)?
                    }
                    ForEachBinding::Expression(target) => {
                        let place = self.resolve_place(target)?;
                        self.write_place(place, value, target.span)?;
                    }
                }
                self.execute_statement(body)
            })();
            self.pop_scope();
            match result? {
                Flow::Break => {
                    self.dispose_iterator(&iterator);
                    break;
                }
                Flow::None | Flow::Continue => {}
                flow => {
                    self.dispose_iterator(&iterator);
                    return Ok(flow);
                }
            }
        }
        Ok(Flow::None)
    }

    pub(in crate::macros) fn execute_for(
        &mut self,
        for_statement: &ForStatement,
    ) -> MacroResult<Flow> {
        match &for_statement.initializer {
            Some(ForInitializer::Variable(variable)) => {
                self.execute_statement(&Statement {
                    span: variable.span,
                    kind: StatementKind::Variable(variable.clone()),
                })?;
            }
            Some(ForInitializer::Expression(expression)) => {
                self.evaluate_expression(expression)?;
            }
            None => {}
        }
        loop {
            self.state.tick(for_statement.span)?;
            if let Some(condition) = &for_statement.condition {
                if !truthy(&self.evaluate_expression(condition)?) {
                    break;
                }
            }
            match self.execute_statement(&for_statement.body)? {
                Flow::None | Flow::Continue => {}
                Flow::Break => break,
                flow => return Ok(flow),
            }
            if let Some(update) = &for_statement.update {
                self.evaluate_expression(update)?;
            }
        }
        Ok(Flow::None)
    }
}
