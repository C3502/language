//! Native codegen: MIR statement and try/catch lowering.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_statements(&mut self, statements: &[MirStatement]) {
        for statement in statements {
            if self.fn_ctx.terminated {
                if matches!(statement, MirStatement::GenLabel(_)) {
                    self.emit_statement(statement);
                    continue;
                }
                break;
            }
            self.emit_statement(statement);
        }
    }

    pub(in crate::emit) fn emit_statement(&mut self, statement: &MirStatement) {
        match statement {
            MirStatement::FunctionDecl(_) => {}
            MirStatement::Let {
                name, initializer, ..
            } => {
                let val = match initializer {
                    Some(expr) => self.emit_expression(*expr),
                    None => "0".to_owned(),
                };
                self.store_var(name, &val);
            }
            MirStatement::Assign { target, value } => match target {
                mir::MirTarget::Local { name } => {
                    let val = self.emit_expression(*value);
                    self.store_var(name, &val);
                }
                mir::MirTarget::Index { object, index } => {
                    let arr_word = self.load_var(object);
                    let idx_val = self.emit_expression(*index);
                    let val = self.emit_expression(*value);
                    self.emit_array_set(&arr_word, &idx_val, &val);
                }
            },
            MirStatement::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let cond_word = self.emit_expression(*condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                let then_lbl = self.fn_ctx.fresh_label("if_then");
                let end_lbl = self.fn_ctx.fresh_label("if_end");
                match else_branch {
                    Some(branch) => {
                        let else_lbl = self.fn_ctx.fresh_label("if_else");
                        self.fn_ctx.emit_cond_br(&cond_i1, &then_lbl, &else_lbl);
                        self.fn_ctx.emit_label(&then_lbl);
                        self.emit_statements(then_branch);
                        self.fn_ctx.emit_br(&end_lbl);
                        self.fn_ctx.emit_label(&else_lbl);
                        self.emit_statements(branch);
                        self.fn_ctx.emit_label(&end_lbl);
                    }
                    None => {
                        self.fn_ctx.emit_cond_br(&cond_i1, &then_lbl, &end_lbl);
                        self.fn_ctx.emit_label(&then_lbl);
                        self.emit_statements(then_branch);
                        self.fn_ctx.emit_label(&end_lbl);
                    }
                }
            }
            MirStatement::While { condition, body } => {
                let top = self.fn_ctx.fresh_label("while_top");
                let body_lbl = self.fn_ctx.fresh_label("while_body");
                let update = self.fn_ctx.fresh_label("while_update");
                let end = self.fn_ctx.fresh_label("while_end");
                self.fn_ctx.emit_label(&top);
                let cond_word = self.emit_expression(*condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                self.fn_ctx.emit_cond_br(&cond_i1, &body_lbl, &end);
                self.fn_ctx.emit_label(&body_lbl);
                self.loop_labels.push(LoopLabels {
                    continue_target: update.clone(),
                    break_target: end.clone(),
                });
                self.emit_statements(body);
                self.loop_labels.pop();
                self.fn_ctx.emit_label(&update);
                self.fn_ctx.emit_br(&top);
                self.fn_ctx.emit_label(&end);
            }
            MirStatement::DoWhile { condition, body } => {
                let top = self.fn_ctx.fresh_label("dowhile_top");
                let cond_lbl = self.fn_ctx.fresh_label("dowhile_condition");
                let end = self.fn_ctx.fresh_label("dowhile_end");
                self.fn_ctx.emit_label(&top);
                self.loop_labels.push(LoopLabels {
                    continue_target: cond_lbl.clone(),
                    break_target: end.clone(),
                });
                self.emit_statements(body);
                self.loop_labels.pop();
                self.fn_ctx.emit_label(&cond_lbl);
                let cond_word = self.emit_expression(*condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                self.fn_ctx.emit_cond_br(&cond_i1, &top, &end);
                self.fn_ctx.emit_label(&end);
            }
            MirStatement::For {
                initializer,
                condition,
                update,
                body,
            } => {
                if let Some(initializer) = initializer {
                    match &**initializer {
                        mir::MirForInitializer::Variable(statement) => {
                            self.emit_statement(statement);
                        }
                        mir::MirForInitializer::Expression(expression) => {
                            let _ = self.emit_expression(*expression);
                        }
                        mir::MirForInitializer::Multiple(statements) => {
                            for statement in statements {
                                self.emit_statement(statement);
                            }
                        }
                    }
                }
                let top = self.fn_ctx.fresh_label("for_top");
                let body_lbl = self.fn_ctx.fresh_label("for_body");
                let continue_lbl = self.fn_ctx.fresh_label("for_continue");
                let end = self.fn_ctx.fresh_label("for_end");
                self.fn_ctx.emit_label(&top);
                if let Some(condition) = condition {
                    let cond_word = self.emit_expression(*condition);
                    let cond_i1 = self.is_nonzero(&cond_word);
                    self.fn_ctx.emit_cond_br(&cond_i1, &body_lbl, &end);
                } else {
                    self.fn_ctx.emit_br(&body_lbl);
                }
                self.fn_ctx.emit_label(&body_lbl);
                self.loop_labels.push(LoopLabels {
                    continue_target: continue_lbl.clone(),
                    break_target: end.clone(),
                });
                self.emit_statements(body);
                self.loop_labels.pop();
                self.fn_ctx.emit_label(&continue_lbl);
                if let Some(update) = update {
                    let _ = self.emit_expression(*update);
                }
                self.fn_ctx.emit_br(&top);
                self.fn_ctx.emit_label(&end);
            }
            MirStatement::ForOf {
                item,
                iterable,
                body,
            } => {
                let iter_val = self.emit_expression(*iterable);
                let iter_slot = self.fn_ctx.alloc_slot();
                self.fn_ctx
                    .push_inst(&format!("store i64 {iter_val}, ptr {iter_slot}"));
                let idx_slot = self.fn_ctx.alloc_slot();
                self.fn_ctx
                    .push_inst(&format!("store i64 0, ptr {idx_slot}"));
                self.fn_ctx.ensure_local(item);

                let top = self.fn_ctx.fresh_label("forof_top");
                let body_lbl = self.fn_ctx.fresh_label("forof_body");
                let continue_lbl = self.fn_ctx.fresh_label("forof_continue");
                let end = self.fn_ctx.fresh_label("forof_end");

                self.fn_ctx.emit_label(&top);
                let arr_word = self.load_i64(&iter_slot);
                let arr_ptr = self.inttoptr(&arr_word);
                let len = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{len} = call i64 @tsp_array_length(ptr {arr_ptr})"
                ));
                let idx = self.load_i64(&idx_slot);
                let in_range = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{in_range} = icmp slt i64 {idx}, {len}"));
                self.fn_ctx.emit_cond_br(&in_range, &body_lbl, &end);

                self.fn_ctx.emit_label(&body_lbl);
                let arr_word_b = self.load_i64(&iter_slot);
                let arr_ptr_b = self.inttoptr(&arr_word_b);
                let idx_b = self.load_i64(&idx_slot);
                let elem = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{elem} = call i64 @tsp_array_index(ptr {arr_ptr_b}, i64 {idx_b})"
                ));
                self.store_var(item, &elem);
                self.loop_labels.push(LoopLabels {
                    continue_target: continue_lbl.clone(),
                    break_target: end.clone(),
                });
                self.emit_statements(body);
                self.loop_labels.pop();

                self.fn_ctx.emit_label(&continue_lbl);
                let cur_idx = self.load_i64(&idx_slot);
                let next_idx = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{next_idx} = add i64 {cur_idx}, 1"));
                self.fn_ctx
                    .push_inst(&format!("store i64 {next_idx}, ptr {idx_slot}"));
                self.fn_ctx.emit_br(&top);
                self.fn_ctx.emit_label(&end);
            }
            MirStatement::Break => match self.loop_labels.last() {
                Some(labels) => {
                    let target = labels.break_target.clone();
                    self.fn_ctx.emit_br(&target);
                }
                None => self.unsupported("循环外的 `break`"),
            },
            MirStatement::Continue => match self.loop_labels.last() {
                Some(labels) => {
                    let target = labels.continue_target.clone();
                    self.fn_ctx.emit_br(&target);
                }
                None => self.unsupported("循环外的 `continue`"),
            },
            MirStatement::Expression { expression } => {
                let _ = self.emit_expression(*expression);
            }
            MirStatement::Return { value } => {
                let val = match value {
                    Some(expr) => self.emit_expression(*expr),
                    None => "0".to_owned(),
                };
                let ret_val = if !self.finally_stack.is_empty() {
                    let slot = self.fn_ctx.alloc_slot();
                    self.fn_ctx
                        .push_inst(&format!("store i64 {val}, ptr {slot}"));
                    let saved_finally = std::mem::take(&mut self.finally_stack);
                    for fin_stmts in saved_finally.iter().rev() {
                        if self.fn_ctx.terminated {
                            break;
                        }
                        self.emit_statements(fin_stmts);
                    }
                    self.finally_stack = saved_finally;
                    self.load_i64(&slot)
                } else {
                    val
                };
                if !self.fn_ctx.terminated {
                    if self.in_async_fn {
                        let wrapped = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{wrapped} = call i64 @tsp_promise_resolve(i64 {ret_val})"
                        ));
                        self.fn_ctx.emit_ret(&wrapped);
                    } else {
                        self.fn_ctx.emit_ret(&ret_val);
                    }
                }
            }
            MirStatement::MatchYield { value } => {
                let val = self.emit_expression(*value);
                if let Some(ctx) = self.match_contexts.last().cloned() {
                    self.fn_ctx
                        .push_inst(&format!("store i64 {val}, ptr {}", ctx.result_slot));
                    self.fn_ctx.emit_br(&ctx.end_label);
                } else {
                    self.unsupported("`match` 外的 `yield`");
                }
            }
            MirStatement::Try {
                body,
                catches,
                finally_body,
            } => {
                self.emit_try_statement(body, catches, finally_body.as_deref());
            }
            MirStatement::GenLabel(id) => {
                let label = format!("gen_bb_{id}");
                self.fn_ctx.emit_label(&label);
            }
            MirStatement::GenGoto(id) => {
                let label = format!("gen_bb_{id}");
                self.fn_ctx.emit_br(&label);
            }
            MirStatement::GenBranch {
                condition,
                when_true,
                when_false,
            } => {
                let cond_word = self.emit_expression(*condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                let t = format!("gen_bb_{when_true}");
                let f = format!("gen_bb_{when_false}");
                self.fn_ctx.emit_cond_br(&cond_i1, &t, &f);
            }
            MirStatement::GenYield { value, resume } => {
                let val = self.emit_expression(*value);
                let resume_word = resume.to_string();
                self.store_var("$gen_state", &resume_word);
                let res = self.emit_tagged_enum_words(0, &[val]);
                let finished = if self.in_async_fn {
                    let wrapped = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{wrapped} = call i64 @tsp_promise_resolve(i64 {res})"
                    ));
                    wrapped
                } else {
                    res
                };
                self.fn_ctx.emit_ret(&finished);
            }
            MirStatement::GenReturn { value } => {
                let val = match value {
                    Some(expr) => self.emit_expression(*expr),
                    None => "0".to_owned(),
                };
                self.store_var("$gen_state", "-1");
                self.store_var("$gen_ret", &val);
                let res = self.emit_tagged_enum_words(1, &[val]);
                // Clear the stored return value after the first completion so
                // subsequent `.next()` calls yield Done(undefined).
                self.store_var("$gen_ret", "0");
                let finished = if self.in_async_fn {
                    let wrapped = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{wrapped} = call i64 @tsp_promise_resolve(i64 {res})"
                    ));
                    wrapped
                } else {
                    res
                };
                self.fn_ctx.emit_ret(&finished);
            }
        }
    }

    pub(in crate::emit) fn emit_try_statement(
        &mut self,
        body: &[MirStatement],
        catches: &[mir::MirCatchClause],
        finally_body: Option<&[MirStatement]>,
    ) {
        let end_lbl = self.fn_ctx.fresh_label("try_end");
        let finally_lbl = finally_body.map(|_| self.fn_ctx.fresh_label("try_finally"));
        let post_try_lbl = finally_lbl.clone().unwrap_or_else(|| end_lbl.clone());
        let catch_dispatch_lbl =
            (!catches.is_empty()).then(|| self.fn_ctx.fresh_label("catch_dispatch"));

        if let Some(fin) = finally_body {
            self.finally_stack.push(fin.to_vec());
        }

        let pushed_try_reject = if let Some(ref c_lbl) = catch_dispatch_lbl {
            self.reject_targets.push(c_lbl.clone());
            true
        } else if let Some(ref f_lbl) = finally_lbl {
            self.reject_targets.push(f_lbl.clone());
            true
        } else {
            false
        };

        self.emit_statements(body);
        if pushed_try_reject {
            self.reject_targets.pop();
        }
        self.fn_ctx.emit_br(&post_try_lbl);

        if let Some(c_lbl) = catch_dispatch_lbl {
            self.fn_ctx.emit_label(&c_lbl);
            let err_val = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{err_val} = load i64, ptr @.tsp_rejected_val"));

            let pushed_catch_reject = if let Some(ref f_lbl) = finally_lbl {
                self.reject_targets.push(f_lbl.clone());
                true
            } else {
                false
            };

            for clause in catches {
                let clause_body_lbl = self.fn_ctx.fresh_label("catch_body");
                let next_clause_lbl = self.fn_ctx.fresh_label("catch_next");

                if !clause.test_class_ids.is_empty() {
                    let mut matched_any: Option<String> = None;
                    for &cid in &clause.test_class_ids {
                        let inst = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{inst} = call i64 @tsp_instanceof(i64 {err_val}, i64 {cid})"
                        ));
                        let cond = self.is_nonzero(&inst);
                        matched_any = Some(match matched_any {
                            None => cond,
                            Some(prev) => {
                                let merged = self.fn_ctx.fresh_reg();
                                self.fn_ctx
                                    .push_inst(&format!("{merged} = or i1 {prev}, {cond}"));
                                merged
                            }
                        });
                    }
                    if let Some(cond) = matched_any {
                        let pass_lbl = self.fn_ctx.fresh_label("catch_type_ok");
                        self.fn_ctx.emit_cond_br(&cond, &pass_lbl, &next_clause_lbl);
                        self.fn_ctx.emit_label(&pass_lbl);
                    }
                }

                if let Some(ref binding) = clause.binding {
                    self.fn_ctx.ensure_local(binding);
                    self.store_var(binding, &err_val);
                }

                if let Some(guard) = clause.guard {
                    let guard_word = self.emit_expression(guard);
                    let guard_i1 = self.is_nonzero(&guard_word);
                    self.fn_ctx
                        .emit_cond_br(&guard_i1, &clause_body_lbl, &next_clause_lbl);
                } else {
                    self.fn_ctx.emit_br(&clause_body_lbl);
                }

                self.fn_ctx.emit_label(&clause_body_lbl);
                self.fn_ctx
                    .push_inst("store i64 0, ptr @.tsp_rejected_flag");
                self.emit_statements(&clause.body);
                self.fn_ctx.emit_br(&post_try_lbl);
                self.fn_ctx.emit_label(&next_clause_lbl);
            }

            if pushed_catch_reject {
                self.reject_targets.pop();
            }

            // No catch clause matched: propagate rejection to finally or outer handler.
            if let Some(ref f_lbl) = finally_lbl {
                self.fn_ctx.emit_br(f_lbl);
            } else if let Some(outer) = self.reject_targets.last().cloned() {
                self.fn_ctx.emit_br(&outer);
            } else {
                self.fn_ctx.emit_br(&end_lbl);
            }
        }

        if finally_body.is_some() {
            self.finally_stack.pop();
        }

        if let (Some(f_lbl), Some(fin_stmts)) = (finally_lbl, finally_body) {
            self.fn_ctx.emit_label(&f_lbl);
            let saved_flag_slot = self.fn_ctx.alloc_slot();
            let saved_val_slot = self.fn_ctx.alloc_slot();
            let cur_flag = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cur_flag} = load i64, ptr @.tsp_rejected_flag"));
            self.fn_ctx
                .push_inst(&format!("store i64 {cur_flag}, ptr {saved_flag_slot}"));
            let cur_val = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cur_val} = load i64, ptr @.tsp_rejected_val"));
            self.fn_ctx
                .push_inst(&format!("store i64 {cur_val}, ptr {saved_val_slot}"));
            self.fn_ctx
                .push_inst("store i64 0, ptr @.tsp_rejected_flag");

            self.emit_statements(fin_stmts);

            if !self.fn_ctx.terminated {
                let was_rej = self.load_i64(&saved_flag_slot);
                let had_rej = self.is_nonzero(&was_rej);
                let reprop_lbl = self.fn_ctx.fresh_label("finally_reprop");
                self.fn_ctx.emit_cond_br(&had_rej, &reprop_lbl, &end_lbl);
                self.fn_ctx.emit_label(&reprop_lbl);
                let saved_err = self.load_i64(&saved_val_slot);
                self.fn_ctx
                    .push_inst("store i64 1, ptr @.tsp_rejected_flag");
                self.fn_ctx
                    .push_inst(&format!("store i64 {saved_err}, ptr @.tsp_rejected_val"));
                if let Some(outer) = self.reject_targets.last().cloned() {
                    self.fn_ctx.emit_br(&outer);
                } else {
                    self.fn_ctx.emit_br(&end_lbl);
                }
            }
        }

        self.fn_ctx.emit_label(&end_lbl);
    }
}
