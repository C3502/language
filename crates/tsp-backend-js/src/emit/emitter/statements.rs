//! JavaScript emitter: statement, control-flow and using emission.

use super::*;

impl Emitter {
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

    pub(super) fn emit_statement_list(&mut self, statements: &[Statement], implicit_return: bool) {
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

    pub(super) fn emit_expression_statement(
        &mut self,
        expression: &Expression,
        implicit_return: bool,
    ) {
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

    pub(super) fn emit_using(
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

    pub(super) fn emit_return(&mut self, statement: &ReturnStatement) {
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

    pub(super) fn emit_expression_for_type(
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
            return format!("{global}.Math.fround({global}.Number({literal}))");
        }
        self.emit_expression(expression)
    }

    pub(super) fn emit_if(&mut self, statement: &IfStatement) {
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

    pub(super) fn emit_embedded_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Block(block) => self.emit_statement_list(&block.statements, false),
            _ => self.emit_statement(statement),
        }
    }

    pub(super) fn emit_while(&mut self, statement: &WhileStatement) {
        let condition = self.emit_expression(&statement.condition);
        self.line(&format!("while ({condition}) {{"));
        self.indent += 1;
        self.emit_embedded_statement(&statement.body);
        self.indent -= 1;
        self.line("}");
    }

    pub(super) fn emit_do_while(&mut self, statement: &DoWhileStatement) {
        self.line("do {");
        self.indent += 1;
        self.emit_embedded_statement(&statement.body);
        self.indent -= 1;
        let condition = self.emit_expression(&statement.condition);
        self.line(&format!("}} while ({condition});"));
    }

    pub(super) fn emit_for(&mut self, statement: &ForStatement) {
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

    pub(super) fn emit_for_in(&mut self, statement: &ForInStatement) {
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

    pub(super) fn emit_for_of(&mut self, statement: &ForOfStatement) {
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

    pub(super) fn emit_block(&mut self, block: &BlockStatement) {
        self.line("{");
        self.indent += 1;
        self.emit_statement_list(&block.statements, false);
        self.indent -= 1;
        self.line("}");
    }

    pub(super) fn emit_try(&mut self, statement: &TryStatement) {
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

    pub(super) fn emit_catch_clause(&mut self, clause: &CatchClause, error: &str, caught: &str) {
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
}
