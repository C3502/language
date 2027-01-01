//! Forward must/may analysis for constructor field initialization.
//! Each exit kind has its own state so abrupt paths do not pollute fallthrough.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_syntax::ast::*;

use super::TypeChecker;
use crate::{symbol::SymbolId, ModuleId, ModuleNodeId};

#[derive(Clone, Default, PartialEq, Eq)]
struct FieldState<'a> {
    assigned: HashSet<&'a str>,
    maybe_assigned: HashSet<&'a str>,
    super_called: bool,
    maybe_super: bool,
}

impl<'a> FieldState<'a> {
    fn join(&mut self, other: &Self) {
        self.assigned.retain(|field| other.assigned.contains(field));
        self.maybe_assigned.extend(&other.maybe_assigned);
        self.super_called &= other.super_called;
        self.maybe_super |= other.maybe_super;
    }

    fn write(&mut self, field: &'a str) {
        self.assigned.insert(field);
        self.maybe_assigned.insert(field);
    }

    fn call_super(&mut self) {
        self.super_called = true;
        self.maybe_super = true;
    }
}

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
struct Flow<'a>(HashMap<Exit<'a>, FieldState<'a>>);

impl<'a> Flow<'a> {
    fn next(assigned: FieldState<'a>) -> Self {
        Self(HashMap::from([(Exit::Next, assigned)]))
    }

    fn add(&mut self, exit: Exit<'a>, assigned: FieldState<'a>) {
        self.0
            .entry(exit)
            .and_modify(|current| current.join(&assigned))
            .or_insert(assigned);
    }

    fn merge(&mut self, other: Self) {
        for (exit, fields) in other.0 {
            self.add(exit, fields);
        }
    }

    fn then(mut self, run: impl FnOnce(FieldState<'a>) -> Self) -> Self {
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

struct ConstructorFlow<'a, 'sema> {
    required: HashSet<&'a str>,
    early_reads: HashSet<(&'a str, Span)>,
    readonly: HashSet<&'a str>,
    repeated_writes: HashSet<(&'a str, Span)>,
    methods: HashMap<&'a str, Vec<Option<&'a BlockStmt>>>,
    accessors: HashSet<&'a str>,
    active_methods: HashSet<&'a str>,
    call_span: Option<Span>,
    in_closure: bool,
    requires_super: bool,
    early_super: HashSet<Span>,
    super_errors: HashSet<Span>,
    deferred: Option<HashSet<&'a str>>,
    closures: HashMap<SymbolId, HashSet<&'a str>>,
    module: ModuleId,
    declarations: &'sema HashMap<Span, SymbolId>,
    references: &'sema HashMap<ModuleNodeId, SymbolId>,
}

impl TypeChecker<'_> {
    pub(super) fn check_uninitialized_instance_fields(&mut self, class: &ClassDeclaration) {
        let required: Vec<_> = class
            .members
            .iter()
            .filter_map(|member| match member {
                ClassMember::Field {
                    annotations,
                    is_static: false,
                    is_abstract: false,
                    is_optional: false,
                    default: None,
                    name,
                    ..
                } if !annotations
                    .iter()
                    .any(|annotation| self.is_capability_annotation(annotation, "Inject")) =>
                {
                    Some(name)
                }
                _ => None,
            })
            .collect();
        let readonly: HashSet<_> = class
            .members
            .iter()
            .flat_map(|member| match member {
                ClassMember::Field {
                    is_static: false,
                    is_readonly: true,
                    name,
                    ..
                } => vec![name.name.as_str()],
                ClassMember::Constructor { params, .. } => params
                    .iter()
                    .filter_map(|param| match &param.pattern {
                        BindingPattern::Ident { name, .. } if param.is_readonly => {
                            Some(name.name.as_str())
                        }
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        let has_explicit_constructor = class
            .members
            .iter()
            .any(|member| matches!(member, ClassMember::Constructor { body: Some(_), .. }));
        let requires_super = class.extends.is_some() && has_explicit_constructor;
        if required.is_empty() && readonly.is_empty() && !requires_super {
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
            readonly,
            repeated_writes: HashSet::new(),
            methods,
            accessors,
            active_methods: HashSet::new(),
            call_span: None,
            in_closure: false,
            requires_super,
            early_super: HashSet::new(),
            super_errors: HashSet::new(),
            deferred: None,
            closures: HashMap::new(),
            module: self.module,
            declarations: &self.span_symbols,
            references: &self.analysis.value_refs,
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
        let mut initialized = FieldState::default();
        for member in &class.members {
            if let ClassMember::Field {
                is_static: false,
                default: Some(_),
                name,
                ..
            } = member
            {
                initialized.write(name.name.as_str());
            }
        }
        let mut exits = Flow::default();
        if constructors.peek().is_none() {
            exits = Flow::next(initialized.clone());
        }
        for (params, body) in constructors {
            let mut fields = initialized.clone();
            for param in params {
                if let BindingPattern::Ident { name, .. } = &param.pattern {
                    if param.access.is_some() || param.is_readonly {
                        fields.write(name.name.as_str());
                    }
                }
            }
            exits.merge(checker.block(body, fields));
        }
        exits.redirect(Exit::Return, Exit::Next);
        let missing_super = requires_super
            && exits
                .0
                .get(&Exit::Next)
                .is_some_and(|state| !state.super_called);
        let mut super_errors: Vec<_> = checker.super_errors.into_iter().collect();
        super_errors.extend(checker.early_super);
        super_errors.sort_unstable_by_key(|span| span.start);
        super_errors.dedup();
        let mut repeated_writes: Vec<_> = checker.repeated_writes.into_iter().collect();
        let mut reads: Vec<_> = checker.early_reads.into_iter().collect();
        if missing_super {
            let span = class.name.as_ref().map_or(class.span, |name| name.span);
            self.error(
                "E3073",
                "derived constructor must call `super()` on every normal exit",
                span,
            );
        }
        for span in super_errors {
            self.error(
                "E3074",
                "cannot access or escape `this` before calling `super()`",
                span,
            );
        }
        if let Some(assigned) = exits.0.get(&Exit::Next) {
            for field in required {
                if !assigned.assigned.contains(field.name.as_str()) {
                    self.error("E3071", format!("instance field `{}` is not definitely assigned on every constructor exit", field.name), field.span);
                }
            }
        }
        repeated_writes.sort_unstable_by_key(|(_, span)| span.start);
        for (name, span) in repeated_writes {
            self.error(
                "E3046",
                format!("cannot reassign readonly field `{name}`"),
                span,
            );
        }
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

impl<'a> ConstructorFlow<'a, '_> {
    fn block(&mut self, block: &'a BlockStmt, fields: FieldState<'a>) -> Flow<'a> {
        block
            .statements
            .iter()
            .fold(Flow::next(fields), |flow, stmt| {
                flow.then(|fields| self.stmt(stmt, fields))
            })
    }

    /// Check a directly escaping closure at its creation site. A closure kept
    /// in a local is summarized instead and checked at each later use of that
    /// binding, so deferring invocation until after initialization is valid.
    fn check_closure(&mut self, check: impl FnOnce(&mut Self)) {
        let old = std::mem::replace(&mut self.in_closure, true);
        check(self);
        self.in_closure = old;
    }

    fn closure_variable(&mut self, var: &'a VariableStmt, fields: FieldState<'a>) -> Flow<'a> {
        // Only direct, immutable local bindings can defer the check. Every
        // reference to one of these locals may invoke it or expose it to code
        // that can. Other forms are checked at the closure creation site.
        if !self.in_closure && var.kind == VariableKind::Const {
            if let (
                BindingPattern::Ident {
                    name,
                    is_mutable: false,
                    ..
                },
                Some(default),
            ) = (&var.pattern, var.default.as_deref())
            {
                if let Some(&symbol) = self.declarations.get(&name.span) {
                    if matches!(unparen(default).kind, ExprKind::ArrowFunction(_)) {
                        self.deferred = Some(HashSet::new());
                        self.expr(default, FieldState::default());
                        let reads = self.deferred.take().unwrap_or_default();
                        self.closures.insert(symbol, reads);
                        return Flow::next(fields);
                    }
                }
            }
        }
        self.maybe_expr(var.default.as_deref(), fields)
    }

    fn record_read(&mut self, field: &'a str, span: Span) {
        if let Some(summary) = &mut self.deferred {
            summary.insert(field);
        } else {
            self.early_reads
                .insert((field, self.call_span.unwrap_or(span)));
        }
    }

    fn stmt(&mut self, stmt: &'a Statement, fields: FieldState<'a>) -> Flow<'a> {
        match &stmt.kind {
            StmtKind::Block(block) => self.block(block, fields),
            StmtKind::Throw(throw_stmt) => self.expr(&throw_stmt.value, fields),
            StmtKind::Expr { expr, .. } => self.expr(expr, fields),
            StmtKind::Variable(var) => self.closure_variable(var, fields),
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
                let known = boolean(&stmt.condition);
                self.repeat(fields, stmt.label.as_ref(), |checker, fields| {
                    let mut out = checker
                        .loop_body(&stmt.body, stmt.label.as_ref(), fields)
                        .then(|fields| checker.expr(&stmt.condition, fields));
                    let back = out
                        .0
                        .get(&Exit::Next)
                        .cloned()
                        .filter(|_| known != Some(false));
                    if known == Some(true) {
                        out.0.remove(&Exit::Next);
                    }
                    (out, back)
                })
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
        fields: FieldState<'a>,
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
        fields: FieldState<'a>,
    ) -> Flow<'a> {
        self.repeat(fields, label, |checker, fields| {
            let known = condition.map_or(Some(true), boolean);
            let mut condition_flow = checker.maybe_expr(condition, fields);
            let mut out = Flow::default();
            let mut back = None;
            if let Some(fields) = condition_flow.0.remove(&Exit::Next) {
                if known != Some(false) {
                    let mut trip = checker
                        .loop_body(body, label, fields.clone())
                        .then(|fields| checker.maybe_expr(update, fields));
                    back = trip.0.remove(&Exit::Next);
                    out.merge(trip);
                }
                if known != Some(true) {
                    out.add(Exit::Next, fields);
                }
            }
            out.merge(condition_flow);
            (out, back)
        })
    }

    fn iterating_loop(
        &mut self,
        iterable: &'a Expr,
        target: &'a ForTarget,
        body: &'a Statement,
        label: Option<&'a Ident>,
        fields: FieldState<'a>,
    ) -> Flow<'a> {
        self.expr(iterable, fields).then(|fields| {
            self.repeat(fields, label, |checker, fields| {
                let start = match target {
                    ForTarget::Variable(_) => Flow::next(fields.clone()),
                    ForTarget::Expr(target) => checker.write(target, fields.clone()),
                };
                let mut out = start.then(|fields| checker.loop_body(body, label, fields));
                let back = out.0.remove(&Exit::Next);
                out.add(Exit::Next, fields); // The iterable can be exhausted.
                (out, back)
            })
        })
    }

    /// Join the first entry with reachable back edges. A write on a path
    /// that always breaks or returns cannot make another iteration's write
    /// a reassignment.
    fn repeat(
        &mut self,
        entry: FieldState<'a>,
        label: Option<&'a Ident>,
        mut trip: impl FnMut(&mut Self, FieldState<'a>) -> (Flow<'a>, Option<FieldState<'a>>),
    ) -> Flow<'a> {
        let mut head = entry.clone();
        loop {
            let (mut exits, back) = trip(self, head.clone());
            let mut next = entry.clone();
            if let Some(back) = back {
                next.join(&back);
            }
            if next == head {
                finish_loop(&mut exits, label);
                return exits;
            }
            head = next;
        }
    }

    fn try_stmt(&mut self, stmt: &'a TryStmt, fields: FieldState<'a>) -> Flow<'a> {
        self.try_parts(&stmt.body, &stmt.catches, stmt.finally.as_ref(), fields)
    }

    fn try_parts(
        &mut self,
        body: &'a BlockStmt,
        catches: &'a [CatchClause],
        finally: Option<&'a BlockStmt>,
        fields: FieldState<'a>,
    ) -> Flow<'a> {
        let mut out = self.block(body, fields);
        // TSP has no throw statement. Rejected awaits produce the catchable
        // Throw exit; runtime traps and returns still execute `finally`.
        let mut uncaught = out.0.remove(&Exit::Throw);
        for catch in catches {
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
            if catch.pattern().is_some_and(|pattern| !irrefutable(pattern)) {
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
        let Some(finally) = finally else {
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

    fn maybe_expr(&mut self, expr: Option<&'a Expr>, fields: FieldState<'a>) -> Flow<'a> {
        match expr {
            Some(expr) => self.expr(expr, fields),
            None => Flow::next(fields),
        }
    }

    fn write(&mut self, target: &'a Expr, mut fields: FieldState<'a>) -> Flow<'a> {
        if let Some(field) = self.field(target) {
            if self.call_span.is_none()
                && self.readonly.contains(field)
                && fields.maybe_assigned.contains(field)
            {
                self.repeated_writes.insert((field, target.span));
            }
            fields.write(field);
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
                return self.tracked_field(&tsp_syntax::decode_string_literal(raw));
            }
            _ => return None,
        };
        self.tracked_field(name)
    }

    fn tracked_field(&self, name: &str) -> Option<&'a str> {
        self.required
            .get(name)
            .or_else(|| self.readonly.get(name))
            .copied()
    }

    fn escape(&mut self, fields: &FieldState<'a>, span: Span) {
        if self.requires_super && !fields.super_called {
            self.early_super.insert(self.call_span.unwrap_or(span));
        }
        let missing = self.required.difference(&fields.assigned).copied();
        if let Some(summary) = &mut self.deferred {
            summary.extend(missing);
        } else {
            let span = self.call_span.unwrap_or(span);
            self.early_reads.extend(missing.map(|field| (field, span)));
        }
    }

    fn call_this(&mut self, member: &'a str, fields: FieldState<'a>, span: Span) -> Flow<'a> {
        if self.required.is_subset(&fields.assigned) {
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

    fn expr(&mut self, expr: &'a Expr, fields: FieldState<'a>) -> Flow<'a> {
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
                if self.requires_super
                    && !fields.super_called
                    && matches!(unparen(object).kind, ExprKind::This)
                {
                    self.early_super.insert(self.call_span.unwrap_or(expr.span));
                }
                if let Some(field) = self.field(expr) {
                    if self.required.contains(field) && !fields.assigned.contains(field) {
                        self.record_read(field, expr.span);
                    }
                }
                let receiver = if matches!(unparen(object).kind, ExprKind::This) {
                    match &expr.kind {
                        ExprKind::Member { property, .. }
                            if self.accessors.contains(property.name.as_str())
                                || (self.in_closure && self.field(expr).is_none()) =>
                        {
                            self.escape(&fields, expr.span);
                        }
                        ExprKind::Index { .. } if self.in_closure && self.field(expr).is_none() => {
                            self.escape(&fields, expr.span);
                        }
                        _ => {}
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
                trailing_closure,
                ..
            } => {
                let is_super_constructor = matches!(unparen(callee).kind, ExprKind::Super);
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
                    if let Some(block) = trailing_closure {
                        out = out.then(|fields| {
                            self.check_closure(|this| { this.block(block, fields.clone()); });
                            Flow::next(fields)
                        });
                    }
                    if is_super_constructor {
                        out = out.then(|mut fields| {
                            if fields.maybe_super {
                                self.super_errors.insert(expr.span);
                            }
                            fields.call_super();
                            Flow::next(fields)
                        });
                    }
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
            ExprKind::ArrowFunction(arrow) => {
                self.check_closure(|this| {
                    if let ArrowFnParams::List { params, .. } = &arrow.params {
                        for param in params {
                            this.maybe_expr(param.default.as_ref(), fields.clone());
                        }
                    }
                    match &arrow.body {
                        ArrowBody::Expr(body) => this.expr(body, fields.clone()),
                        ArrowBody::Block(body) => this.block(body, fields.clone()),
                    };
                });
                Flow::next(fields)
            }
            ExprKind::Super if self.in_closure => {
                self.escape(&fields, expr.span);
                Flow::next(fields)
            }
            ExprKind::Ident(_) => {
                if let Some(reads) = self
                    .references
                    .get(&(self.module, expr.id))
                    .and_then(|symbol| self.closures.get(symbol))
                {
                    let missing = reads.difference(&fields.assigned).copied();
                    if let Some(summary) = &mut self.deferred {
                        summary.extend(missing);
                    } else {
                        let span = self.call_span.unwrap_or(expr.span);
                        self.early_reads.extend(missing.map(|field| (field, span)));
                    }
                }
                Flow::next(fields)
            }
            // Ordinary functions and generator expressions have no lexical
            // class context. Their bodies are checked separately by sema.
            ExprKind::Try(try_expr) => self.try_parts(
                &try_expr.body,
                &try_expr.catches,
                try_expr.finally.as_ref(),
                fields,
            ),
            ExprKind::Literal(_)
            | ExprKind::Super
            | ExprKind::Import(_)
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
