use super::{
    expression_boolean_literal, pattern_is_irrefutable, pattern_literal_match_value,
    static_literal_match_value, Resolver, StaticType,
};
use crate::ast::*;
use crate::control_flow::CompletionSet as Flow;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum RejectionSite {
    Await(*const Expression),
    Iteration(*const ForOfStatement),
    Release(*const UsingDeclarator),
}

pub(super) struct Completion<'a> {
    exits: Flow,
    rejections: std::collections::BTreeSet<usize>,
    pub(super) returns: Vec<Option<&'a Expression>>,
    pub(super) yields: Vec<Option<&'a Expression>>,
}

impl<'a> Completion<'a> {
    fn new(exits: Flow) -> Self {
        Self {
            exits,
            rejections: Default::default(),
            returns: Vec::new(),
            yields: Vec::new(),
        }
    }

    pub(super) fn falls_through(&self) -> bool {
        self.exits.intersects(Flow::NORMAL)
    }

    fn union(mut self, other: Self) -> Self {
        self.exits = self.exits.union(other.exits);
        self.rejections.extend(other.rejections);
        self.returns.extend(other.returns);
        self.yields.extend(other.yields);
        self
    }

    fn then(mut self, next: impl FnOnce() -> Self) -> Self {
        if self.falls_through() {
            self.exits = self.exits.without(Flow::NORMAL);
            self = self.union(next());
        }
        self
    }

    fn returning(mut self, value: Option<&'a Expression>) -> Self {
        if self.falls_through() {
            self.exits = self.exits.replace(Flow::NORMAL, Flow::RETURN);
            self.returns.push(value);
        }
        self
    }

    fn yielding(mut self, value: Option<&'a Expression>) -> Self {
        if self.falls_through() {
            self.exits = self.exits.replace(Flow::NORMAL, Flow::YIELD);
            self.yields.push(value);
        }
        self
    }

    fn when(condition: Option<bool>, action: impl FnOnce() -> Self) -> Self {
        match condition {
            Some(true) => action(),
            Some(false) => Self::new(Flow::NORMAL),
            None => action().union(Self::new(Flow::NORMAL)),
        }
    }
}

pub(super) struct CallableFlow<'r> {
    resolver: &'r Resolver,
}

impl<'r> CallableFlow<'r> {
    pub(super) fn new(resolver: &'r Resolver) -> Self {
        Self { resolver }
    }

    pub(super) fn body<'a>(
        &self,
        statements: &'a [Statement],
        implicit_tail: bool,
    ) -> Completion<'a> {
        self.block(statements, implicit_tail, false)
    }

    pub(super) fn expression_body<'a>(&self, expr: &'a Expression) -> Completion<'a> {
        self.expression(expr, false).returning(Some(expr))
    }

    fn match_arm<'a>(&self, body: &'a MatchArmBody) -> Completion<'a> {
        match body {
            MatchArmBody::Expression(expr) => self.expression(expr, true).yielding(Some(expr)),
            MatchArmBody::Block(block) => self.block(&block.statements, true, true),
        }
    }

    fn block<'a>(
        &self,
        statements: &'a [Statement],
        implicit_tail: bool,
        arm: bool,
    ) -> Completion<'a> {
        let mut flow = Completion::new(Flow::NORMAL);
        let mut releases = Vec::new();
        for (index, statement) in statements.iter().enumerate() {
            if !flow.falls_through() {
                break;
            }
            let tail = implicit_tail && index + 1 == statements.len();
            flow = flow.then(|| {
                if let StatementKind::Using(using) = &statement.kind {
                    return self.using(using, arm, &mut releases);
                }
                let mut step = self.statement(statement, tail, arm);
                self.unwind_releases(&mut step, &releases);
                step
            });
        }
        if flow.falls_through() {
            self.add_errors(&mut flow, &releases);
        }
        flow
    }

    fn statement<'a>(&self, statement: &'a Statement, tail: bool, arm: bool) -> Completion<'a> {
        match &statement.kind {
            StatementKind::Return(ret) => self
                .optional_expression(ret.argument.as_ref(), arm)
                .returning(ret.argument.as_ref()),
            StatementKind::Break(_) => Completion::new(Flow::BREAK),
            StatementKind::Continue(_) => Completion::new(Flow::CONTINUE),
            StatementKind::Block(block) => self.block(&block.statements, false, arm),
            StatementKind::Class(class) => {
                self.class_initialization(class.extends.as_ref(), &class.members, arm)
            }
            StatementKind::Variable(variable) => self.variable(variable, arm),
            StatementKind::Using(using) => {
                let mut releases = Vec::new();
                let mut flow = self.using(using, arm, &mut releases);
                if flow.falls_through() {
                    self.add_errors(&mut flow, &releases);
                }
                flow
            }
            StatementKind::If(branch) => self.expression(&branch.condition, arm).then(|| {
                let otherwise = || {
                    branch.else_branch.as_deref().map_or_else(
                        || Completion::new(Flow::NORMAL),
                        |body| self.statement(body, false, arm),
                    )
                };
                match expression_boolean_literal(&branch.condition) {
                    Some(true) => self.statement(&branch.then_branch, false, arm),
                    Some(false) => otherwise(),
                    None => self
                        .statement(&branch.then_branch, false, arm)
                        .union(otherwise()),
                }
            }),
            StatementKind::Try(stmt) => {
                let mut pending = self.block(&stmt.body.statements, false, arm);
                let mut remaining = std::mem::take(&mut pending.rejections);
                for clause in &stmt.catch_clauses {
                    let handler = self
                        .resolver
                        .flow_catch_handlers
                        .get(&std::ptr::from_ref(clause));
                    let matches = |error: usize| {
                        handler.is_none_or(|h| {
                            h.catch_all
                                || h.types
                                    .iter()
                                    .any(|ty| self.resolver.static_types_compatible(*ty, error))
                        })
                    };
                    let unknown = |error: usize| {
                        matches!(self.resolver.types.get(error), Some(StaticType::Unknown))
                    };
                    // With an invalid or unresolved catch, keep checking all its normal exits.
                    if handler.is_some()
                        && !remaining
                            .iter()
                            .any(|&error| unknown(error) || matches(error))
                    {
                        continue;
                    }
                    let guard = clause
                        .parameter
                        .as_ref()
                        .and_then(|param| param.guard.as_ref());
                    let truth = guard.map_or(Some(true), expression_boolean_literal);
                    let guarded = self.optional_expression(guard, arm);
                    if truth == Some(true) || !guarded.falls_through() {
                        remaining.retain(|&error| {
                            if unknown(error) {
                                !handler.is_some_and(|h| h.catch_all)
                            } else {
                                !matches(error)
                            }
                        });
                    }
                    pending = pending.union(guarded.then(|| {
                        if truth == Some(false) {
                            Completion::new(Flow::NONE)
                        } else {
                            self.block(&clause.body.statements, false, arm)
                        }
                    }));
                }
                pending.rejections.extend(remaining);
                if let Some(finally) = &stmt.finally_body {
                    if pending.exits.without(Flow::REPEATS) != Flow::NONE
                        || !pending.rejections.is_empty()
                    {
                        let mut cleanup = self.block(&finally.statements, false, arm);
                        if cleanup.falls_through() {
                            cleanup.exits = cleanup.exits.without(Flow::NORMAL);
                            return pending.union(cleanup);
                        }
                        if pending.exits.intersects(Flow::REPEATS) {
                            cleanup.exits = cleanup.exits.union(Flow::REPEATS);
                        }
                        return cleanup;
                    }
                }
                pending
            }
            StatementKind::While(stmt) => {
                self.pretest_loop(Some(&stmt.condition), None, &stmt.body, arm)
            }
            StatementKind::DoWhile(stmt) => {
                let body = self.statement(&stmt.body, false, arm);
                self.loop_exits(
                    body,
                    Some(&stmt.condition),
                    expression_boolean_literal(&stmt.condition),
                    arm,
                )
            }
            StatementKind::For(stmt) => {
                let init = match &stmt.initializer {
                    Some(ForInitializer::Variable(variable)) => self.variable(variable, arm),
                    Some(ForInitializer::Expression(expr)) => self.expression(expr, arm),
                    None => Completion::new(Flow::NORMAL),
                };
                init.then(|| {
                    self.pretest_loop(
                        stmt.condition.as_ref(),
                        stmt.update.as_ref(),
                        &stmt.body,
                        arm,
                    )
                })
            }
            StatementKind::ForOf(stmt) => self.for_each(
                &stmt.expression,
                &stmt.binding,
                &stmt.body,
                arm,
                false,
                self.rejection(RejectionSite::Iteration(stmt)),
            ),
            StatementKind::ForIn(stmt) => {
                self.for_each(&stmt.expression, &stmt.binding, &stmt.body, arm, true, None)
            }
            StatementKind::Expression(stmt) => {
                let flow = self.expression(&stmt.expression, arm);
                if tail && !stmt.has_semicolon {
                    if arm {
                        flow.yielding(Some(&stmt.expression))
                    } else {
                        flow.returning(Some(&stmt.expression))
                    }
                } else {
                    flow
                }
            }
            _ => Completion::new(Flow::NORMAL),
        }
    }

    fn pretest_loop<'a>(
        &self,
        condition: Option<&'a Expression>,
        update: Option<&'a Expression>,
        body: &'a Statement,
        arm: bool,
    ) -> Completion<'a> {
        let truth = condition.map_or(Some(true), expression_boolean_literal);
        self.optional_expression(condition, arm).then(|| {
            Completion::when(truth, || {
                self.loop_exits(self.statement(body, false, arm), update, truth, arm)
            })
        })
    }

    fn for_each<'a>(
        &self,
        source: &'a Expression,
        binding: &'a ForEachBinding,
        body: &'a Statement,
        arm: bool,
        keys: bool,
        error: Option<usize>,
    ) -> Completion<'a> {
        self.expression(source, arm).then(|| {
            let mut iteration = Completion::when(source.literal_iteration_nonempty(keys), || {
                let binding = match binding {
                    ForEachBinding::Variable(variable) => self.variable(variable, arm),
                    ForEachBinding::Expression(expr) => self.expression(expr, arm),
                };
                self.loop_exits(
                    binding.then(|| self.statement(body, false, arm)),
                    None,
                    None,
                    arm,
                )
            });
            if let Some(error) = error {
                self.add_error(&mut iteration, error);
            }
            iteration
        })
    }

    fn loop_exits<'a>(
        &self,
        mut body: Completion<'a>,
        tail: Option<&'a Expression>,
        condition: Option<bool>,
        arm: bool,
    ) -> Completion<'a> {
        body.exits = body.exits.replace(Flow::CONTINUE, Flow::NORMAL);
        let mut result = body.then(|| self.optional_expression(tail, arm));
        let mut next = Flow::NONE;
        if condition != Some(true) {
            next = next.union(Flow::NORMAL);
        }
        if condition != Some(false) {
            next = next.union(Flow::REPEATS);
        }
        result.exits = result
            .exits
            .replace(Flow::LOOP_TAIL, next)
            .replace(Flow::BREAK, Flow::NORMAL);
        result
    }

    fn variable<'a>(&self, variable: &'a VariableStatement, arm: bool) -> Completion<'a> {
        variable
            .declarations
            .iter()
            .fold(Completion::new(Flow::NORMAL), |flow, decl| {
                flow.then(|| self.optional_expression(decl.initializer.as_ref(), arm))
                    .then(|| self.binding(&decl.pattern, arm))
            })
    }

    fn class_initialization<'a>(
        &self,
        heritage: Option<&'a ClassHeritage>,
        members: &'a [ClassMember],
        arm: bool,
    ) -> Completion<'a> {
        let mut flow = match heritage {
            Some(ClassHeritage::Expression(expression)) => self.expression(expression, arm),
            _ => Completion::new(Flow::NORMAL),
        };
        flow = flow.then(|| {
            self.expressions(
                members
                    .iter()
                    .filter_map(|member| member.kind.computed_name()),
                arm,
            )
        });
        for member in members {
            flow = flow.then(|| match &member.kind {
                ClassMemberKind::StaticBlock(block) => {
                    self.block(&block.body.statements, false, false)
                }
                ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    self.optional_expression(field.initializer.as_ref(), false)
                }
                _ => Completion::new(Flow::NORMAL),
            });
        }
        flow
    }

    fn binding<'a>(&self, pattern: &'a BindingPattern, arm: bool) -> Completion<'a> {
        let BindingPattern::Array(array) = pattern else {
            return Completion::new(Flow::NORMAL);
        };
        array
            .elements
            .iter()
            .fold(Completion::new(Flow::NORMAL), |flow, element| {
                flow.then(|| match element {
                    ArrayBindingElement::Binding {
                        pattern,
                        default_value,
                        ..
                    } => Completion::when(None, || {
                        self.optional_expression(default_value.as_ref(), arm)
                    })
                    .then(|| self.binding(pattern, arm)),
                    ArrayBindingElement::Rest(rest) => self.binding(&rest.pattern, arm),
                    ArrayBindingElement::Hole(_) => Completion::new(Flow::NORMAL),
                })
            })
    }

    fn optional_expression<'a>(&self, expr: Option<&'a Expression>, arm: bool) -> Completion<'a> {
        expr.map_or_else(
            || Completion::new(Flow::NORMAL),
            |expr| self.expression(expr, arm),
        )
    }

    fn expressions<'a>(
        &self,
        expressions: impl Iterator<Item = &'a Expression>,
        arm: bool,
    ) -> Completion<'a> {
        let mut flow = Completion::new(Flow::NORMAL);
        for expr in expressions {
            if !flow.falls_through() {
                break;
            }
            flow = flow.then(|| self.expression(expr, arm));
        }
        flow
    }

    fn arguments<'a>(&self, args: &'a [CallArgument], arm: bool) -> Completion<'a> {
        self.expressions(
            args.iter().map(|arg| match arg {
                CallArgument::Expression(expr) => expr,
                CallArgument::Spread(spread) => &spread.argument,
            }),
            arm,
        )
    }

    fn expression<'a>(&self, expr: &'a Expression, arm: bool) -> Completion<'a> {
        use ExpressionKind::*;
        let mut flow = match &expr.kind {
            Parenthesized(inner)
            | As {
                expression: inner, ..
            }
            | InstanceOf { value: inner, .. }
            | Unary { operand: inner, .. }
            | Update { operand: inner, .. } => self.expression(inner, arm),
            Await(inner) => {
                let mut flow = self.expression(inner, arm);
                if flow.falls_through() {
                    if let Some(error) = self.rejection(RejectionSite::Await(expr)) {
                        self.add_error(&mut flow, error);
                    }
                }
                flow
            }
            Yield(y) => {
                let operand = self.optional_expression(y.argument.as_deref(), arm);
                if arm {
                    operand.yielding(y.argument.as_deref())
                } else {
                    operand
                }
            }
            Binary {
                left,
                operator,
                right,
            } => self.expression(left, arm).then(|| {
                let evaluate = match operator {
                    BinaryOperator::LogicalAnd => expression_boolean_literal(left),
                    BinaryOperator::LogicalOr => expression_boolean_literal(left).map(|v| !v),
                    BinaryOperator::NullishCoalescing => literal_is_nullish(left),
                    _ => Some(true),
                };
                Completion::when(evaluate, || self.expression(right, arm))
            }),
            Assignment {
                target,
                value,
                operator,
            } => self.expression(target, arm).then(|| {
                let conditional = matches!(
                    operator,
                    AssignmentOperator::LogicalAndAssign
                        | AssignmentOperator::LogicalOrAssign
                        | AssignmentOperator::NullishAssign
                );
                Completion::when((!conditional).then_some(true), || {
                    self.expression(value, arm)
                })
            }),
            Conditional {
                condition,
                when_true,
                when_false,
            } => self.expression(condition, arm).then(|| {
                match expression_boolean_literal(condition) {
                    Some(true) => self.expression(when_true, arm),
                    Some(false) => self.expression(when_false, arm),
                    None => self
                        .expression(when_true, arm)
                        .union(self.expression(when_false, arm)),
                }
            }),
            Match(m) => self.visit_match(m, arm, |_, _| {}),
            Member { .. } | Index { .. } | Call { .. } => {
                let mut skipped = false;
                let mut active = self.chain(expr, arm, &mut skipped);
                if skipped {
                    active.exits = active.exits.union(Flow::NORMAL);
                }
                return active;
            }
            New {
                callee, arguments, ..
            } => self
                .expression(callee, arm)
                .then(|| self.arguments(arguments, arm)),
            ArrayLiteral(elements) => self.expressions(
                elements.iter().filter_map(|element| match element {
                    ArrayElement::Expression(expr) => Some(expr),
                    ArrayElement::Spread(spread) => Some(spread.argument.as_ref()),
                    ArrayElement::Hole => None,
                }),
                arm,
            ),
            Template(template) => self.expressions(template.expressions.iter(), arm),
            Import(import) => self.expression(&import.argument, arm),
            Quote(quote) => self.expressions(
                quote.body.items.iter().filter_map(|item| match item {
                    QuoteItem::Interpolation(i) => Some(&i.expression),
                    QuoteItem::Syntax(_) => None,
                }),
                arm,
            ),
            Class(class) => self.class_initialization(class.extends.as_ref(), &class.members, arm),
            _ => Completion::new(Flow::NORMAL),
        };
        if flow.falls_through() && self.resolver.expression_is_known_never(expr) {
            flow.exits = flow.exits.replace(Flow::NORMAL, Flow::REPEATS);
        }
        flow
    }

    /// Visit the value-producing arms in their input order, while routing their
    /// local yields back to the match expression and outer exits to its caller.
    pub(super) fn visit_match<'a>(
        &self,
        m: &'a MatchExpression,
        arm: bool,
        mut visit: impl FnMut(&MatchArm, &Completion<'a>),
    ) -> Completion<'a> {
        self.expression(&m.subject, arm).then(|| {
            let mut alternatives = Completion::new(if m.arms.is_empty() {
                Flow::REPEATS
            } else {
                Flow::NONE
            });
            let subject = self
                .resolver
                .flow_expression_types
                .get(&std::ptr::from_ref(m.subject.as_ref()))
                .and_then(|id| match self.resolver.types.get(*id)? {
                    StaticType::Literal(literal) => Some(static_literal_match_value(literal)),
                    StaticType::Null => Some("null".to_owned()),
                    StaticType::Undefined => Some("undefined".to_owned()),
                    _ => None,
                });
            for branch in &m.arms {
                let matched = pattern_matches(&branch.pattern, subject.as_deref());
                if matched == Some(false) {
                    continue;
                }
                let guard = branch.guard.as_ref();
                let guards = self.optional_expression(guard, arm);
                let can_test_next = matched != Some(true)
                    || (guards.falls_through()
                        && guard.is_some_and(|g| expression_boolean_literal(g) != Some(true)));
                alternatives = alternatives.union(guards.then(|| {
                    if guard.and_then(expression_boolean_literal) == Some(false) {
                        return Completion::new(Flow::NONE);
                    }
                    let mut body = self.match_arm(&branch.body);
                    visit(branch, &body);
                    body.yields.clear();
                    body.exits = body.exits.replace(Flow::YIELD, Flow::NORMAL);
                    body
                }));
                if !can_test_next {
                    break;
                }
            }
            alternatives
        })
    }

    fn rejection(&self, site: RejectionSite) -> Option<usize> {
        self.resolver.flow_rejections.get(&site).copied()
    }

    fn add_error(&self, flow: &mut Completion<'_>, error: usize) {
        match self.resolver.types.get(error) {
            Some(StaticType::Never) => {}
            Some(StaticType::Union(members)) => self.add_errors(flow, members),
            _ => {
                flow.rejections.insert(error);
            }
        }
    }

    fn add_errors(&self, flow: &mut Completion<'_>, errors: &[usize]) {
        for &error in errors {
            self.add_error(flow, error);
        }
    }

    // A registered resource is released only when execution leaves its scope.
    fn unwind_releases(&self, flow: &mut Completion<'_>, releases: &[usize]) {
        if flow.exits.without(Flow::NORMAL.union(Flow::REPEATS)) != Flow::NONE
            || !flow.rejections.is_empty()
        {
            self.add_errors(flow, releases);
        }
    }

    fn using<'a>(
        &self,
        using: &'a UsingStatement,
        arm: bool,
        releases: &mut Vec<usize>,
    ) -> Completion<'a> {
        let mut flow = Completion::new(Flow::NORMAL);
        for declaration in &using.declarations {
            flow = flow.then(|| {
                let mut init = self.expression(&declaration.initializer, arm);
                self.unwind_releases(&mut init, releases);
                if init.falls_through() {
                    if let Some(error) = self.rejection(RejectionSite::Release(declaration)) {
                        releases.push(error);
                    }
                }
                init
            });
        }
        flow
    }

    // Short-circuiting skips every remaining link up to the next expression boundary.
    fn chain<'a>(&self, expr: &'a Expression, arm: bool, skipped: &mut bool) -> Completion<'a> {
        let (base, optional) = match &expr.kind {
            ExpressionKind::Member {
                object, optional, ..
            }
            | ExpressionKind::Index {
                object, optional, ..
            } => (object, *optional),
            ExpressionKind::Call {
                callee, optional, ..
            } => (callee, *optional),
            _ => return self.expression(expr, arm),
        };
        self.chain(base, arm, skipped).then(|| {
            if optional {
                let nullish = literal_is_nullish(base);
                *skipped |= nullish != Some(false);
                if nullish == Some(true) {
                    return Completion::new(Flow::NONE);
                }
            }
            let mut flow = match &expr.kind {
                ExpressionKind::Index { index, .. } => self.expression(index, arm),
                ExpressionKind::Call { arguments, .. } => self.arguments(arguments, arm),
                _ => Completion::new(Flow::NORMAL),
            };
            if self.resolver.expression_is_known_never(expr) {
                flow.exits = flow.exits.replace(Flow::NORMAL, Flow::REPEATS);
            }
            flow
        })
    }
}

fn pattern_matches(pattern: &Pattern, subject: Option<&str>) -> Option<bool> {
    if pattern_is_irrefutable(pattern) {
        return Some(true);
    }
    let subject = subject?;
    match &pattern.kind {
        PatternKind::Literal(literal) => Some(pattern_literal_match_value(literal) == subject),
        PatternKind::Or(patterns) => {
            let mut matched = Some(false);
            for pattern in patterns {
                match pattern_matches(pattern, Some(subject)) {
                    Some(true) => return Some(true),
                    None => matched = None,
                    Some(false) => {}
                }
            }
            matched
        }
        _ => None,
    }
}

fn literal_is_nullish(expr: &Expression) -> Option<bool> {
    match &expr.kind {
        ExpressionKind::NullLiteral | ExpressionKind::UndefinedLiteral => Some(true),
        ExpressionKind::Parenthesized(inner) => literal_is_nullish(inner),
        ExpressionKind::NumberLiteral(_)
        | ExpressionKind::BigIntLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::ArrayLiteral(_)
        | ExpressionKind::Arrow(_)
        | ExpressionKind::Function(_)
        | ExpressionKind::New { .. } => Some(false),
        _ => None,
    }
}
