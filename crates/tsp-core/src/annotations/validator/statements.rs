//! Annotations: validator submodule.

use super::*;

impl<'a> AnnotationValidator<'a> {
    pub(crate) fn check_for_each(
        &mut self,
        binding: &'a ForEachBinding,
        expression: &'a Expression,
        body: &'a Statement,
    ) {
        self.check_expression(expression);
        let mut scope = ConstantScope::new();
        match binding {
            ForEachBinding::Variable(variable) => {
                for declaration in &variable.declarations {
                    collect_runtime_bindings(&declaration.pattern, &mut scope);
                    if let Some(initializer) = &declaration.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            ForEachBinding::Expression(expression) => self.check_expression(expression),
        }
        self.with_constant_scope(scope, |validator| {
            validator.check_statements(std::slice::from_ref(body));
        });
    }

    pub(crate) fn check_expression(&mut self, expression: &'a Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(_)
            | ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => self.check_expression(expression),
                        ArrayElement::Spread(spread) => self.check_expression(&spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::Unary { operand: inner, .. }
            | ExpressionKind::Update { operand: inner, .. }
            | ExpressionKind::Await(inner) => self.check_expression(inner),
            ExpressionKind::Binary { left, right, .. } => {
                self.check_expression(left);
                self.check_expression(right);
            }
            ExpressionKind::InstanceOf { value, .. } => self.check_expression(value),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.check_expression(condition);
                self.check_expression(when_true);
                self.check_expression(when_false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.check_expression(target);
                self.check_expression(value);
            }
            ExpressionKind::Call {
                callee,
                arguments,
                trailing_closure,
                ..
            }
            | ExpressionKind::New {
                callee,
                arguments,
                trailing_closure,
                ..
            } => {
                self.check_expression(callee);
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => self.check_expression(expression),
                        CallArgument::Spread(spread) => self.check_expression(&spread.argument),
                    }
                }
                if let Some(closure) = trailing_closure {
                    self.check_arrow_function(closure);
                }
            }
            ExpressionKind::Member { object, .. } => self.check_expression(object),
            ExpressionKind::Index { object, index, .. } => {
                self.check_expression(object);
                self.check_expression(index);
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.check_expression(argument);
                }
            }
            ExpressionKind::Arrow(arrow) => self.check_arrow_function(arrow),
            ExpressionKind::Function(function) => {
                self.check_parameters(&function.parameters, None);
                self.check_body(&function.parameters, &function.body);
            }
            ExpressionKind::Class(class) => {
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.check_expression(expression);
                }
                self.check_class_members(&class.members);
            }
            ExpressionKind::Import(import) => self.check_expression(&import.argument),
            ExpressionKind::As {
                expression: inner, ..
            } => self.check_expression(inner),
            ExpressionKind::Match(match_expression) => {
                self.check_expression(&match_expression.subject);
                for arm in &match_expression.arms {
                    let mut scope = ConstantScope::new();
                    collect_runtime_pattern_bindings(&arm.pattern, &mut scope);
                    self.with_constant_scope(scope, |validator| {
                        if let Some(guard) = &arm.guard {
                            validator.check_expression(guard);
                        }
                        match &arm.body {
                            MatchArmBody::Expression(expression) => {
                                validator.check_expression(expression)
                            }
                            MatchArmBody::Block(block) => {
                                validator.check_statements(&block.statements)
                            }
                        }
                    });
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.check_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.check_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                for argument in &annotation.arguments {
                    match argument {
                        AnnotationArgument::Expression(expression) => {
                            self.check_expression(expression)
                        }
                        AnnotationArgument::Spread(spread) => {
                            self.check_expression(&spread.argument)
                        }
                        AnnotationArgument::Type(_) => {}
                    }
                }
                self.check_nested_annotation(annotation);
            }
        }
    }
}
