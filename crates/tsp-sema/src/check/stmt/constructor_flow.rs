//! Forward must-analysis for instance fields. Each exit kind keeps its own
//! intersection of assigned fields so abrupt paths do not pollute fallthrough.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_syntax::ast::*;

use super::TypeChecker;

type Assigned<'a> = HashSet<&'a str>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Exit<'a> {
    Next,
    Return,
    Throw,
    Trap,
    Break(Option<&'a str>),
    Continue(Option<&'a str>),
}

#[derive(Default)]
struct Flow<'a>(HashMap<Exit<'a>, Assigned<'a>>);

impl<'a> Flow<'a> {
    fn next(assigned: Assigned<'a>) -> Self {
        Self(HashMap::from([(Exit::Next, assigned)]))
    }

    fn add(&mut self, exit: Exit<'a>, assigned: Assigned<'a>) {
        self.0
            .entry(exit)
            .and_modify(|current| {
                current.retain(|field| assigned.contains(field));
            })
            .or_insert(assigned);
    }

    fn merge(&mut self, other: Self) {
        for (exit, fields) in other.0 {
            self.add(exit, fields);
        }
    }

    fn then(mut self, run: impl FnOnce(Assigned<'a>) -> Self) -> Self {
        if let Some(fields) = self.0.remove(&Exit::Next) {
            self.merge(run(fields));
        }
        self
    }

    fn redirect(&mut self, from: Exit<'a>, to: Exit<'a>) {
        if let Some(fields) = self.0.remove(&from) {
            self.add(to, fields);
        }
    }

    fn possible_exit(&mut self, exit: Exit<'a>) {
        if let Some(fields) = self.0.get(&Exit::Next) {
            self.add(exit, fields.clone());
        }
    }
}

struct ConstructorFlow<'a> {
    required: HashSet<&'a str>,
    early_reads: HashSet<(&'a str, Span)>,
    methods: HashMap<&'a str, Vec<Option<&'a BlockStmt>>>,
    accessors: HashSet<&'a str>,
    active_methods: HashSet<&'a str>,
    call_span: Option<Span>,
}

impl TypeChecker<'_> {
    pub(super) fn check_uninitialized_instance_fields(&mut self, class: &ClassDeclaration) {
        let required: Vec<_> = class
            .members
            .iter()
            .filter_map(|member| match member {
                ClassMember::Field {
                    is_static: false,
                    is_abstract: false,
                    is_optional: false,
                    default: None,
                    name,
                    ..
                } => Some(name),
                _ => None,
            })
            .collect();
        if required.is_empty() {
            return;
        }
        let mut methods: HashMap<_, Vec<_>> = HashMap::new();
        let mut accessors = HashSet::new();
        for member in &class.members {
            match member {
                ClassMember::Method {
                    name,
                    body,
                    is_static: false,
                    ..
                } => {
                    methods
                        .entry(name.name.as_str())
                        .or_default()
                        .push(body.as_ref());
                }
                ClassMember::Getter {
                    name,
                    is_static: false,
                    ..
                }
                | ClassMember::Setter {
                    name,
                    is_static: false,
                    ..
                } => {
                    accessors.insert(name.name.as_str());
                }
                _ => {}
            }
        }
        // An override can dispatch to a body not summarized by this class.
        if let Some(symbol) = class
            .name
            .as_ref()
            .and_then(|name| self.symbol_at(name.span))
        {
            for decl in self.decls.values() {
                let super::super::DeclRef::Class(other) = decl else {
                    continue;
                };
                if other
                    .name
                    .as_ref()
                    .and_then(|name| self.symbol_at(name.span))
                    .is_some_and(|other| other != symbol && self.class_is_subclass(other, symbol))
                {
                    for member in &other.members {
                        if let ClassMember::Method {
                            name,
                            is_static: false,
                            ..
                        } = member
                        {
                            if let Some(bodies) = methods.get_mut(name.name.as_str()) {
                                bodies.push(None);
                            }
                        }
                    }
                }
            }
        }
        let mut checker = ConstructorFlow {
            required: required.iter().map(|name| name.name.as_str()).collect(),
            early_reads: HashSet::new(),
            methods,
            accessors,
            active_methods: HashSet::new(),
            call_span: None,
        };
        let mut constructors = class
            .members
            .iter()
            .filter_map(|member| match member {
                ClassMember::Constructor {
                    params,
                    body: Some(body),
                    ..
                } => Some((params, body)),
                _ => None,
            })
            .peekable();
        let mut exits = Flow::default();
        if constructors.peek().is_none() {
            exits = Flow::next(Assigned::new());
        }
        for (params, body) in constructors {
            let assigned = params
                .iter()
                .filter_map(|param| match &param.pattern {
                    BindingPattern::Ident { name, .. }
                        if param.access.is_some() || param.is_readonly =>
                    {
                        checker.required.get(name.name.as_str()).copied()
                    }
                    _ => None,
                })
                .collect();
            exits.merge(checker.block(body, assigned));
        }
        exits.redirect(Exit::Return, Exit::Next);
        if let Some(assigned) = exits.0.get(&Exit::Next) {
            for field in required {
                if !assigned.contains(field.name.as_str()) {
                    self.error("E3071", format!("instance field `{}` is not definitely assigned on every constructor exit", field.name), field.span);
                }
            }
        }
        let mut reads: Vec<_> = checker.early_reads.into_iter().collect();
        reads.sort_unstable_by_key(|(_, span)| span.start);
        for (name, span) in reads {
            self.error(
                "E3070",
                format!("instance field `{name}` is read before definite assignment"),
                span,
            );
        }
    }
}

impl<'a> ConstructorFlow<'a> {
    fn block(&mut self, block: &'a BlockStmt, fields: Assigned<'a>) -> Flow<'a> {
        block
            .statements
            .iter()
            .fold(Flow::next(fields), |flow, stmt| {
                flow.then(|fields| self.stmt(stmt, fields))
            })
    }

    fn stmt(&mut self, stmt: &'a Statement, fields: Assigned<'a>) -> Flow<'a> {
        match &stmt.kind {
            StmtKind::Block(block) => self.block(block, fields),
            StmtKind::Expr { expr, .. } => self.expr(expr, fields),
            StmtKind::Variable(var) => self.maybe_expr(var.default.as_deref(), fields),
            StmtKind::If(branch) => self.expr(&branch.condition, fields).then(|fields| {
                let mut out = Flow::default();
                if boolean(&branch.condition) != Some(false) {
                    out.merge(self.stmt(&branch.then_branch, fields.clone()));
                }
                if boolean(&branch.condition) != Some(true) {
                    out.merge(match &branch.else_branch {
                        Some(other) => self.stmt(other, fields),
                        None => Flow::next(fields),
                    });
                }
                out
            }),
            StmtKind::Return(ret) => {
                let mut out = match &ret.value {
                    Some(ReturnValue::Expr(expr)) => self.expr(expr, fields),
                    _ => Flow::next(fields),
                };
                out.redirect(Exit::Next, Exit::Return);
                out
            }
            StmtKind::Break(stmt) => Flow(HashMap::from([(
                Exit::Break(label_name(stmt.label.as_ref())),
                fields,
            )])),
            StmtKind::Continue(stmt) => Flow(HashMap::from([(
                Exit::Continue(label_name(stmt.label.as_ref())),
                fields,
            )])),
            StmtKind::Try(stmt) => self.try_stmt(stmt, fields),
            StmtKind::While(stmt) => self.pretest_loop(
                &stmt.body,
                stmt.label.as_ref(),
                Some(&stmt.condition),
                None,
                fields,
            ),
            StmtKind::For(stmt) => {
                let initial = match stmt.init.as_deref() {
                    Some(ForTarget::Variable(var)) => {
                        self.maybe_expr(var.default.as_deref(), fields)
                    }
                    Some(ForTarget::Expr(expr)) => self.expr(expr, fields),
                    None => Flow::next(fields),
                };
                initial.then(|fields| {
                    self.pretest_loop(
                        &stmt.body,
                        stmt.label.as_ref(),
                        stmt.condition.as_deref(),
                        stmt.update.as_deref(),
                        fields,
                    )
                })
            }
            StmtKind::DoWhile(stmt) => {
                let body = self.loop_body(&stmt.body, stmt.label.as_ref(), fields);
                let mut out = body.then(|fields| self.expr(&stmt.condition, fields));
                if boolean(&stmt.condition) == Some(true) {
                    out.0.remove(&Exit::Next);
                }
                finish_loop(&mut out, stmt.label.as_ref());
                out
            }
            StmtKind::ForIn(stmt) => self.iterating_loop(
                &stmt.iterable,
                &stmt.target,
                &stmt.body,
                stmt.label.as_ref(),
                fields,
            ),
            StmtKind::ForOf(stmt) => self.iterating_loop(
                &stmt.iterable,
                &stmt.target,
                &stmt.body,
                stmt.label.as_ref(),
                fields,
            ),
            StmtKind::Decl(_) | StmtKind::TypeAlias(_) => Flow::next(fields),
        }
    }

    fn loop_body(
        &mut self,
        body: &'a Statement,
        label: Option<&'a Ident>,
        fields: Assigned<'a>,
    ) -> Flow<'a> {
        let mut out = self.stmt(body, fields);
        out.redirect(Exit::Continue(None), Exit::Next);
        if let Some(label) = label_name(label) {
            out.redirect(Exit::Continue(Some(label)), Exit::Next);
        }
        out
    }

    fn pretest_loop(
        &mut self,
        body: &'a Statement,
        label: Option<&'a Ident>,
        condition: Option<&'a Expr>,
        update: Option<&'a Expr>,
        fields: Assigned<'a>,
    ) -> Flow<'a> {
        self.maybe_expr(condition, fields).then(|fields| {
            let known = condition.map_or(Some(true), boolean);
            let mut out = Flow::default();
            if known != Some(false) {
                // Assignments only add facts. The first trip through the body
                // and update therefore has the weakest assignment state.
                out.merge(
                    self.loop_body(body, label, fields.clone())
                        .then(|fields| self.maybe_expr(update, fields)),
                );
                out.0.remove(&Exit::Next);
                finish_loop(&mut out, label);
            }
            if known != Some(true) {
                out.add(Exit::Next, fields);
            }
            out
        })
    }

    fn iterating_loop(
        &mut self,
        iterable: &'a Expr,
        target: &'a ForTarget,
        body: &'a Statement,
        label: Option<&'a Ident>,
        fields: Assigned<'a>,
    ) -> Flow<'a> {
        self.expr(iterable, fields).then(|fields| {
            let start = match target {
                ForTarget::Variable(_) => Flow::next(fields.clone()),
                ForTarget::Expr(target) => self.write(target, fields.clone()),
            };
            let mut out = start.then(|fields| self.loop_body(body, label, fields));
            finish_loop(&mut out, label);
            out.add(Exit::Next, fields); // The iterable can be empty.
            out
        })
    }

    fn try_stmt(&mut self, stmt: &'a TryStmt, fields: Assigned<'a>) -> Flow<'a> {
        let mut out = self.block(&stmt.body, fields);
        // TSP has no throw statement. Rejected awaits produce the catchable
        // Throw exit; runtime traps and returns still execute `finally`.
        let mut uncaught = out.0.remove(&Exit::Throw);
        for catch in &stmt.catches {
            let Some(fields) = uncaught.take() else {
                break;
            };
            let mut guard = self.maybe_expr(catch.guard.as_ref(), fields.clone());
            if let Some(passed) = guard.0.remove(&Exit::Next) {
                if catch.guard.as_ref().and_then(boolean) != Some(false) {
                    out.merge(self.block(&catch.body, passed.clone()));
                }
                if catch.guard.is_some() && catch.guard.as_ref().and_then(boolean) != Some(true) {
                    uncaught = Some(passed);
                }
            }
            if catch
                .pattern
                .as_ref()
                .is_some_and(|pattern| !irrefutable(pattern))
            {
                let mut failures = Flow::next(fields);
                if let Some(guard_failed) = uncaught.take() {
                    failures.add(Exit::Next, guard_failed);
                }
                uncaught = failures.0.remove(&Exit::Next);
            }
            out.merge(guard);
        }
        if let Some(fields) = uncaught {
            out.add(Exit::Throw, fields);
        }
        let Some(finally) = &stmt.finally else {
            return out;
        };
        let mut result = Flow::default();
        for (exit, fields) in out.0 {
            let mut finalized = self.block(finally, fields);
            if exit != Exit::Next {
                finalized.redirect(Exit::Next, exit);
            }
            result.merge(finalized);
        }
        result
    }

    fn maybe_expr(&mut self, expr: Option<&'a Expr>, fields: Assigned<'a>) -> Flow<'a> {
        match expr {
            Some(expr) => self.expr(expr, fields),
            None => Flow::next(fields),
        }
    }

    fn write(&mut self, target: &'a Expr, mut fields: Assigned<'a>) -> Flow<'a> {
        if let Some(field) = self.field(target) {
            fields.insert(field);
            Flow::next(fields)
        } else {
            self.expr(target, fields)
        }
    }

    fn field(&self, expr: &'a Expr) -> Option<&'a str> {
        let name = match &unparen(expr).kind {
            ExprKind::Member {
                object,
                property,
                optional: false,
            } if matches!(unparen(object).kind, ExprKind::This) => property.name.as_str(),
            ExprKind::Index {
                object,
                index,
                optional: false,
            } if matches!(unparen(object).kind, ExprKind::This) => {
                let ExprKind::Literal(Literal {
                    kind: LiteralKind::String(raw),
                    ..
                }) = &unparen(index).kind
                else {
                    return None;
                };
                return self
                    .required
                    .get(tsp_syntax::decode_string_literal(raw).as_str())
                    .copied();
            }
            _ => return None,
        };
        self.required.get(name).copied()
    }

    fn escape(&mut self, fields: &Assigned<'a>, span: Span) {
        self.early_reads.extend(
            self.required
                .difference(fields)
                .map(|field| (*field, self.call_span.unwrap_or(span))),
        );
    }

    fn call_this(&mut self, member: &'a str, fields: Assigned<'a>, span: Span) -> Flow<'a> {
        if fields.len() == self.required.len() {
            return Flow::next(fields);
        }
        let Some(bodies) = self.methods.get(member).cloned() else {
            self.escape(&fields, span);
            return Flow::next(fields);
        };
        if !self.active_methods.insert(member) {
            // A recursive edge does not establish any new definite writes.
            return Flow::next(fields);
        }
        let previous = self.call_span;
        self.call_span = previous.or(Some(span));
        let mut out = Flow::default();
        for body in bodies {
            if let Some(body) = body {
                out.merge(self.block(body, fields.clone()));
            } else {
                self.escape(&fields, span);
                out.add(Exit::Next, fields.clone());
            }
        }
        self.call_span = previous;
        self.active_methods.remove(member);
        out.redirect(Exit::Return, Exit::Next);
        out
    }

    fn expr(&mut self, expr: &'a Expr, fields: Assigned<'a>) -> Flow<'a> {
        match &expr.kind {
            ExprKind::Assign {
                op: AssignOp::Assign,
                left,
                right,
            } => {
                // Evaluate the reference before the value, but a direct
                // write to `this.x` does not read the uninitialized field.
                if self.field(left).is_some() {
                    self.expr(right, fields)
                        .then(|fields| self.write(left, fields))
                } else {
                    self.expr(left, fields)
                        .then(|fields| self.expr(right, fields))
                }
            }
            ExprKind::Assign { op, left, right } => self.expr(left, fields).then(|fields| {
                let mut out = self.expr(right, fields.clone());
                if matches!(
                    op,
                    AssignOp::LogicalAndAssign
                        | AssignOp::LogicalOrAssign
                        | AssignOp::NullishAssign
                ) {
                    out.add(Exit::Next, fields);
                }
                out
            }),
            ExprKind::Member { object, .. } | ExprKind::Index { object, .. } => {
                if let Some(field) = self.field(expr) {
                    if !fields.contains(field) {
                        self.early_reads
                            .insert((field, self.call_span.unwrap_or(expr.span)));
                    }
                }
                let receiver = if matches!(unparen(object).kind, ExprKind::This) {
                    if let ExprKind::Member { property, .. } = &expr.kind {
                        if self.accessors.contains(property.name.as_str()) {
                            self.escape(&fields, expr.span);
                        }
                    }
                    Flow::next(fields)
                } else {
                    self.expr(object, fields)
                };
                receiver.then(|fields| {
                    if let ExprKind::Index {
                        index, optional, ..
                    } = &expr.kind
                    {
                        let mut out = self.expr(index, fields.clone());
                        if *optional {
                            out.add(Exit::Next, fields);
                        }
                        out
                    } else {
                        Flow::next(fields)
                    }
                })
            }
            ExprKind::Paren(value)
            | ExprKind::As { expr: value, .. }
            | ExprKind::InstanceOf { expr: value, .. }
            | ExprKind::Unary { operand: value, .. }
            | ExprKind::Update { operand: value, .. } => self.expr(value, fields),
            ExprKind::Await(value) => {
                let mut out = self.expr(value, fields);
                out.possible_exit(Exit::Throw);
                out
            }
            ExprKind::Binary { op, left, right } => self.expr(left, fields).then(|fields| {
                let skip = match op {
                    BinaryOp::LogicalAnd => boolean(left).map(|value| !value),
                    BinaryOp::LogicalOr => boolean(left),
                    _ => None,
                };
                if skip == Some(true) {
                    return Flow::next(fields);
                }
                let mut out = self.expr(right, fields.clone());
                if skip.is_none()
                    && matches!(
                        op,
                        BinaryOp::LogicalAnd | BinaryOp::LogicalOr | BinaryOp::NullishCoalescing
                    )
                {
                    out.add(Exit::Next, fields);
                }
                if matches!(op, BinaryOp::Divide | BinaryOp::Remainder) {
                    out.possible_exit(Exit::Trap);
                }
                out
            }),
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => self
                .expr(condition, fields)
                .then(|fields| match boolean(condition) {
                    Some(true) => self.expr(then_branch, fields),
                    Some(false) => self.expr(else_branch, fields),
                    None => {
                        let mut out = self.expr(then_branch, fields.clone());
                        out.merge(self.expr(else_branch, fields));
                        out
                    }
                }),
            ExprKind::Call {
                callee,
                args,
                is_optional,
                ..
            } => {
                let this_member = match &unparen(callee).kind {
                    ExprKind::Member {
                        object, property, ..
                    } if matches!(unparen(object).kind, ExprKind::This) => {
                        Some(property.name.as_str())
                    }
                    _ => None,
                };
                let callee_flow = self.expr(callee, fields);
                callee_flow.then(|fields| {
                    let mut out = args.iter().fold(Flow::next(fields.clone()), |out, arg| {
                        out.then(|fields| self.expr(&arg.expr, fields))
                    });
                    out.possible_exit(Exit::Trap);
                    if let Some(member) = this_member {
                        out = out.then(|fields| self.call_this(member, fields, expr.span));
                    } else if matches!(&unparen(callee).kind, ExprKind::Index { object, .. } if matches!(unparen(object).kind, ExprKind::This)) {
                        if let Some(fields) = out.0.get(&Exit::Next) {
                            self.escape(fields, expr.span);
                        }
                    }
                    if *is_optional || matches!(&unparen(callee).kind, ExprKind::Member { optional: true, .. } | ExprKind::Index { optional: true, .. }) {
                        out.add(Exit::Next, fields);
                    }
                    out
                })
            }
            ExprKind::Array(items) => items
                .iter()
                .flatten()
                .fold(Flow::next(fields), |out, item| {
                    out.then(|fields| self.expr(&item.expr, fields))
                }),
            ExprKind::Template(template) => template.parts.iter().fold(
                self.maybe_expr(template.tag.as_deref(), fields),
                |out, part| match part {
                    TemplatePart::Raw(_) => out,
                    TemplatePart::Interpolation(part) => {
                        out.then(|fields| self.expr(&part.expr, fields))
                    }
                },
            ),
            ExprKind::Quote(quote) => {
                quote
                    .parts
                    .iter()
                    .fold(Flow::next(fields), |out, part| match part {
                        QuotePart::Raw(_) => out,
                        QuotePart::Interpolation(part) => {
                            out.then(|fields| self.expr(&part.expr, fields))
                        }
                    })
            }
            ExprKind::Yield {
                value: Some(YieldValue::Expr(value)),
                ..
            } => self.expr(value, fields),
            ExprKind::Match(matched) => self.expr(&matched.scrutinee, fields).then(|fields| {
                let mut remaining = Flow::next(fields);
                let mut out = Flow::default();
                for arm in &matched.arms {
                    let Some(fields) = remaining.0.remove(&Exit::Next) else {
                        break;
                    };
                    let mut guard = self.maybe_expr(arm.guard.as_deref(), fields.clone());
                    if let Some(passed) = guard.0.remove(&Exit::Next) {
                        if arm.guard.as_deref().and_then(boolean) != Some(false) {
                            out.merge(match &arm.body {
                                MatchArmBody::Block(block) => self.block(block, passed.clone()),
                                MatchArmBody::Expr(expr) => self.expr(expr, passed.clone()),
                            });
                        }
                        if arm.guard.is_some()
                            && arm.guard.as_deref().and_then(boolean) != Some(true)
                        {
                            remaining.add(Exit::Next, passed);
                        }
                    }
                    if !irrefutable(&arm.pattern) {
                        remaining.add(Exit::Next, fields);
                    }
                    out.merge(guard);
                }
                // An unmatched scrutinee traps, never continuing the constructor.
                out
            }),
            ExprKind::This => {
                self.escape(&fields, expr.span);
                Flow::next(fields)
            }
            ExprKind::Literal(_)
            | ExprKind::Ident(_)
            | ExprKind::Super
            | ExprKind::Import(_)
            | ExprKind::ArrowFunction(_)
            | ExprKind::GeneratorFunction(_)
            | ExprKind::Yield { .. } => Flow::next(fields),
        }
    }
}

fn unparen(mut expr: &Expr) -> &Expr {
    while let ExprKind::Paren(inner) = &expr.kind {
        expr = inner;
    }
    expr
}

fn boolean(expr: &Expr) -> Option<bool> {
    match &unparen(expr).kind {
        ExprKind::Literal(Literal {
            kind: LiteralKind::Boolean(value),
            ..
        }) => Some(*value),
        _ => None,
    }
}

fn label_name(label: Option<&Ident>) -> Option<&str> {
    label.map(|label| label.name.as_str())
}

fn finish_loop<'a>(out: &mut Flow<'a>, label: Option<&'a Ident>) {
    out.redirect(Exit::Break(None), Exit::Next);
    if let Some(label) = label_name(label) {
        out.redirect(Exit::Break(Some(label)), Exit::Next);
    }
}

fn irrefutable(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Ident { .. } | PatternKind::Wildcard => true,
        PatternKind::Or(patterns) => patterns.iter().any(irrefutable),
        _ => false,
    }
}
