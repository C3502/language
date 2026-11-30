use super::{expression_boolean_literal, BlockFlow};
use crate::ast::*;
use crate::control_flow::CompletionSet as Flow;

pub(super) fn block_flow(
    statements: &[Statement],
    implicit_tail: bool,
    expression_is_never: &impl Fn(&Expression) -> bool,
) -> BlockFlow {
    let analysis = CallableFlow {
        expression_is_never,
    };
    if analysis
        .block(statements, implicit_tail, false)
        .intersects(Flow::NORMAL)
    {
        BlockFlow::FallsThrough
    } else {
        BlockFlow::Returns
    }
}

struct CallableFlow<'a, F> {
    expression_is_never: &'a F,
}

impl<F: Fn(&Expression) -> bool> CallableFlow<'_, F> {
    fn block(&self, statements: &[Statement], implicit_tail: bool, match_arm: bool) -> Flow {
        let mut flow = Flow::NORMAL;
        for (index, statement) in statements.iter().enumerate() {
            if !flow.intersects(Flow::NORMAL) {
                break;
            }
            let tail = implicit_tail && index + 1 == statements.len();
            flow = flow.replace(Flow::NORMAL, self.statement(statement, tail, match_arm));
        }
        flow
    }

    fn statement(&self, statement: &Statement, tail: bool, match_arm: bool) -> Flow {
        match &statement.kind {
            StatementKind::Return(_) => Flow::RETURN,
            StatementKind::Break(_) => Flow::BREAK,
            StatementKind::Continue(_) => Flow::CONTINUE,
            StatementKind::Block(block) => self.block(&block.statements, false, match_arm),
            StatementKind::If(branch) => {
                let then = self.statement(&branch.then_branch, false, match_arm);
                let otherwise = branch
                    .else_branch
                    .as_deref()
                    .map_or(Flow::NORMAL, |body| self.statement(body, false, match_arm));
                match expression_boolean_literal(&branch.condition) {
                    Some(true) => then,
                    Some(false) => otherwise,
                    None => then.union(otherwise),
                }
            }
            StatementKind::Try(statement) => {
                let mut pending = self.block(&statement.body.statements, false, match_arm);
                for clause in &statement.catch_clauses {
                    pending = pending.union(self.block(&clause.body.statements, false, match_arm));
                }
                if let Some(finally) = &statement.finally_body {
                    if pending != Flow::REPEATS {
                        let exits = self.block(&finally.statements, false, match_arm);
                        let overridden = exits.without(Flow::NORMAL);
                        pending = if exits.intersects(Flow::NORMAL) {
                            pending.union(overridden)
                        } else if pending.intersects(Flow::REPEATS) {
                            overridden.union(Flow::REPEATS)
                        } else {
                            overridden
                        };
                    }
                }
                pending
            }
            StatementKind::While(statement) => self.loop_exits(
                &statement.body,
                expression_boolean_literal(&statement.condition),
                false,
                match_arm,
            ),
            StatementKind::DoWhile(statement) => self.loop_exits(
                &statement.body,
                expression_boolean_literal(&statement.condition),
                true,
                match_arm,
            ),
            StatementKind::For(statement) => {
                let condition = statement
                    .condition
                    .as_ref()
                    .map_or(Some(true), expression_boolean_literal);
                self.loop_exits(&statement.body, condition, false, match_arm)
            }
            StatementKind::ForOf(statement) => {
                self.loop_exits(&statement.body, None, false, match_arm)
            }
            StatementKind::ForIn(statement) => {
                self.loop_exits(&statement.body, None, false, match_arm)
            }
            StatementKind::Expression(statement) => {
                if (self.expression_is_never)(&statement.expression) {
                    return Flow::RETURN;
                }
                let flow = match &statement.expression.kind {
                    ExpressionKind::Yield(_) if match_arm => Flow::YIELD,
                    ExpressionKind::Match(m) if !m.arms.is_empty() => {
                        let mut exits = Flow::NONE;
                        for arm in &m.arms {
                            let branch = match &arm.body {
                                MatchArmBody::Block(b) => self.block(&b.statements, false, true),
                                MatchArmBody::Expression(x) if (self.expression_is_never)(x) => {
                                    Flow::RETURN
                                }
                                MatchArmBody::Expression(_) => Flow::NORMAL,
                            };
                            exits = exits.union(branch.replace(Flow::YIELD, Flow::NORMAL));
                        }
                        exits
                    }
                    _ => Flow::NORMAL,
                };
                if tail && !statement.has_semicolon {
                    flow.replace(Flow::NORMAL, Flow::RETURN)
                } else {
                    flow
                }
            }
            _ => Flow::NORMAL,
        }
    }

    fn loop_exits(
        &self,
        body: &Statement,
        condition: Option<bool>,
        first_iteration: bool,
        match_arm: bool,
    ) -> Flow {
        if !first_iteration && condition == Some(false) {
            return Flow::NORMAL;
        }
        let body = self.statement(body, false, match_arm);
        let mut exits = body.without(Flow::BREAK.union(Flow::LOOP_TAIL));
        if body.intersects(Flow::BREAK) || (!first_iteration && condition != Some(true)) {
            exits = exits.union(Flow::NORMAL);
        }
        if body.intersects(Flow::LOOP_TAIL) {
            if condition != Some(true) {
                exits = exits.union(Flow::NORMAL);
            }
            if condition != Some(false) {
                exits = exits.union(Flow::REPEATS);
            }
        }
        exits
    }
}
