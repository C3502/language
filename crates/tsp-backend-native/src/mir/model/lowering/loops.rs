//! Loop, iterable, and assignment-target lowering.

use super::*;

impl MirBuilder {
    /// Lowers a classic `for` loop. The initializer may be a `let`/`const`
    /// declaration or a bare expression; the condition and update are optional.
    /// `break` and `continue` inside the body are lowered as [`MirStatement::Break`]
    /// and [`MirStatement::Continue`], which the emitter resolves against the
    /// innermost enclosing loop.
    pub(in crate::mir::model::lowering) fn lower_for(
        &mut self,
        statement: &ast::ForStatement,
    ) -> Vec<MirStatement> {
        let initializer = match &statement.initializer {
            Some(ast::ForInitializer::Variable(variable)) => {
                let mut statements = Vec::new();
                self.lower_variable_statement(variable, &statement.span, &mut statements);
                if statements.len() == 1 {
                    Some(Box::new(MirForInitializer::Variable(statements.remove(0))))
                } else {
                    Some(Box::new(MirForInitializer::Multiple(statements)))
                }
            }
            Some(ast::ForInitializer::Expression(expression)) => Some(Box::new(
                MirForInitializer::Expression(self.lower_expression(expression)),
            )),
            None => None,
        };
        let condition = statement
            .condition
            .as_ref()
            .map(|condition| self.lower_expression(condition));
        let update = statement
            .update
            .as_ref()
            .map(|update| self.lower_expression(update));
        let body = self.lower_statements(std::slice::from_ref(&statement.body));
        vec![MirStatement::For {
            initializer,
            condition,
            update,
            body,
        }]
    }

    pub(in crate::mir::model::lowering) fn lower_for_of(
        &mut self,
        statement: &ast::ForOfStatement,
    ) -> Vec<MirStatement> {
        let mut destructure_pattern: Option<ast::ArrayBindingPattern> = None;
        let item = match &statement.binding {
            ast::ForEachBinding::Variable(variable) => {
                if variable.declarations.len() != 1 {
                    self.diagnose(&statement.span, "for-of 的多变量声明");
                    return Vec::new();
                }
                let declarator = &variable.declarations[0];
                match &declarator.pattern {
                    ast::BindingPattern::Identifier(identifier) => identifier.name.clone(),
                    ast::BindingPattern::Array(arr_pat) => {
                        let synth = format!("$forof_item_{}", self.destructure_counter);
                        self.destructure_counter += 1;
                        destructure_pattern = Some(arr_pat.clone());
                        synth
                    }
                }
            }
            ast::ForEachBinding::Expression(expression) => match &expression.kind {
                ast::ExpressionKind::Identifier(identifier) => identifier.name.clone(),
                _ => {
                    self.diagnose(&statement.span, "for-of 的非标识符绑定");
                    return Vec::new();
                }
            },
        };
        let mut iterable = self.lower_expression(&statement.expression);
        if self.expr_class_name(iterable).is_none() {
            let iterator_op = match self.stdlib_expr_kinds.get(&iterable.0).copied() {
                Some(StdKind::Map) => Some(("Map_iterator", "$MapIterator")),
                Some(StdKind::Set) => Some(("Set_iterator", "$SetIterator")),
                _ => None,
            };
            if let Some((op, class_name)) = iterator_op {
                let call = self.stdlib_make_call(
                    op.to_owned(),
                    vec![iterable],
                    MirValueKind::Unknown,
                    None,
                );
                self.expression_class_names[call.0] = Some(class_name.to_owned());
                iterable = call;
            }
        }
        let iterable_class = self.expr_class_name(iterable);
        let mut iterator_expr: Option<MirExprId> = None;
        let mut iterator_class: Option<String> = None;
        let mut next_slot: Option<usize> = None;
        let mut async_iterator = false;
        if let Some(cls_name) = iterable_class {
            if let Some(layout) = self.classes.get(&cls_name).cloned() {
                if let Some(&(islot, _, ret_kind, ref ret_cls)) = layout.methods.get("iterator") {
                    let ret_cls = ret_cls.clone().or_else(|| {
                        layout
                            .methods
                            .contains_key("next")
                            .then(|| cls_name.clone())
                    });
                    if let Some(icls) = ret_cls {
                        if let Some(ilayout) = self.classes.get(&icls).cloned() {
                            if let Some(&(nslot, _, _, _)) = ilayout.methods.get("next") {
                                let call = self.expression_id_with_meta(
                                    MirExpression::VirtualCall {
                                        object: iterable,
                                        vtable_slot: islot,
                                        args: Vec::new(),
                                    },
                                    ret_kind,
                                    Some(icls.clone()),
                                );
                                iterator_expr = Some(call);
                                async_iterator = self.async_generator_classes.contains(&icls);
                                iterator_class = Some(icls);
                                next_slot = Some(nslot);
                            }
                        }
                    }
                } else if let Some(&(nslot, _, _, _)) = layout.methods.get("next") {
                    iterator_expr = Some(iterable);
                    iterator_class = Some(cls_name.clone());
                    async_iterator = self.async_generator_classes.contains(&cls_name);
                    next_slot = Some(nslot);
                }
            }
        }

        let item_kind = if self.infer_expr_value_kind(iterable) == MirValueKind::String
            || iterator_class.as_deref() == Some("$StringIterator")
        {
            MirValueKind::String
        } else {
            MirValueKind::Unknown
        };
        self.declare_local_with_kind(item.clone(), LocalKind::Mutable, item_kind);
        let mut tail_body = Vec::new();
        if let Some(arr_pat) = destructure_pattern {
            let item_ref = self.expression_id(MirExpression::Local { name: item.clone() });
            self.lower_array_destructuring(&arr_pat, item_ref, true, &mut tail_body);
        }
        tail_body.extend(self.lower_statements(std::slice::from_ref(&statement.body)));

        if let (Some(next_slot), Some(iterator_expr)) = (next_slot, iterator_expr) {
            let suffix = self.destructure_counter;
            self.destructure_counter += 1;
            let it_temp = format!("$forof_it_{suffix}");
            let done_temp = format!("$forof_done_{suffix}");
            let res_temp = format!("$forof_res_{suffix}");
            self.declare_local(it_temp.clone(), LocalKind::Mutable);
            let timer_interval = iterator_class.as_deref() == Some("$TimerInterval");
            if let Some(icls) = iterator_class {
                self.update_local_class_name(&it_temp, Some(icls));
            }
            self.declare_local_with_kind(done_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
            self.declare_local(res_temp.clone(), LocalKind::Mutable);
            let mut out = vec![
                MirStatement::Let {
                    name: it_temp.clone(),
                    initializer: Some(iterator_expr),
                    mutable: true,
                },
                MirStatement::Let {
                    name: done_temp.clone(),
                    initializer: Some(
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(0))),
                    ),
                    mutable: true,
                },
            ];
            let done_ref = self.expression_id(MirExpression::Local {
                name: done_temp.clone(),
            });
            let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let loop_cond = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: done_ref,
                right: zero,
            });
            let it_ref = self.expression_id(MirExpression::Local {
                name: it_temp.clone(),
            });
            let next_call = self.expression_id(MirExpression::VirtualCall {
                object: it_ref,
                vtable_slot: next_slot,
                args: Vec::new(),
            });
            let next_expr = if async_iterator {
                self.expression_id(MirExpression::Await { operand: next_call })
            } else {
                next_call
            };
            let res_ref = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let tag_load = self.expression_id(MirExpression::HeapLoad {
                object: res_ref,
                offset: 0,
            });
            let zero_tag = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let is_yield = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: tag_load,
                right: zero_tag,
            });
            let res_ref_val = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let mut value_expr = self.expression_id(MirExpression::HeapLoad {
                object: res_ref_val,
                offset: 1,
            });
            if statement.is_await && !async_iterator {
                // Synchronous custom iterator under `for await`: await the yielded value.
                value_expr = self.expression_id(MirExpression::Await {
                    operand: value_expr,
                });
            }
            let item_assign = MirStatement::Assign {
                target: MirTarget::Local { name: item.clone() },
                value: value_expr,
            };
            let mut then_branch = vec![item_assign];
            then_branch.extend(tail_body);
            let done_assign = MirStatement::Assign {
                target: MirTarget::Local {
                    name: done_temp.clone(),
                },
                value: self.expression_id(MirExpression::Literal(MirLiteral::Int(1))),
            };
            let loop_body = vec![
                MirStatement::Let {
                    name: res_temp,
                    initializer: Some(next_expr),
                    mutable: true,
                },
                MirStatement::If {
                    condition: is_yield,
                    then_branch,
                    else_branch: Some(vec![done_assign]),
                },
            ];
            out.push(MirStatement::While {
                condition: loop_cond,
                body: loop_body,
            });
            if timer_interval {
                let dispose_call = self.expression_id(MirExpression::VirtualCall {
                    object: it_ref,
                    vtable_slot: 2,
                    args: Vec::new(),
                });
                return vec![MirStatement::Try {
                    body: out,
                    catches: Vec::new(),
                    finally_body: Some(vec![MirStatement::Expression {
                        expression: dispose_call,
                    }]),
                }];
            }
            return out;
        }

        // Array (or unknown iterable) path: guarded index loop.
        let suffix = self.destructure_counter;
        self.destructure_counter += 1;
        let arr_temp = format!("$forof_arr_{suffix}");
        let idx_temp = format!("$forof_idx_{suffix}");
        let element_kinds = self.local_array_element_kinds(iterable).cloned();
        let iter_kind = self.infer_expr_value_kind(iterable);
        self.declare_local_with_kind(
            arr_temp.clone(),
            LocalKind::Mutable,
            if iter_kind == MirValueKind::Unknown {
                MirValueKind::Array
            } else {
                iter_kind
            },
        );
        self.update_local_array_element_kinds(&arr_temp, element_kinds);
        self.declare_local_with_kind(idx_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
        let arr_ref_cond = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let len_expr = self.expression_id(MirExpression::Member {
            object: arr_ref_cond,
            property: "length".to_owned(),
        });
        let idx_ref_cond = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let cond = self.expression_id(MirExpression::Binary {
            op: "<".to_owned(),
            left: idx_ref_cond,
            right: len_expr,
        });
        let idx_ref_upd = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let update = if iter_kind == MirValueKind::String {
            let arr_ref_update = self.expression_id(MirExpression::Local {
                name: arr_temp.clone(),
            });
            let step = self.expression_id(MirExpression::StringCodePointStep {
                object: arr_ref_update,
                index: idx_ref_upd,
            });
            self.expression_id(MirExpression::Assign {
                target: idx_temp.clone(),
                op: Some("+".to_owned()),
                value: step,
            })
        } else {
            self.expression_id(MirExpression::Update {
                op: "++".to_owned(),
                prefix: true,
                operand: idx_ref_upd,
            })
        };
        let arr_ref_body = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let idx_ref_body = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let read = if iter_kind == MirValueKind::String {
            self.expression_id(MirExpression::StringCodePointAt {
                object: arr_ref_body,
                index: idx_ref_body,
            })
        } else {
            self.expression_id(MirExpression::Index {
                object: arr_ref_body,
                index: idx_ref_body,
            })
        };
        let read_kind = self.infer_expr_value_kind(read);
        let value_expr = if statement.is_await
            && !matches!(
                read_kind,
                MirValueKind::Int
                    | MirValueKind::Float
                    | MirValueKind::String
                    | MirValueKind::Boolean
                    | MirValueKind::Array
            ) {
            self.expression_id(MirExpression::Await { operand: read })
        } else {
            read
        };
        let mut loop_body = vec![MirStatement::Assign {
            target: MirTarget::Local { name: item },
            value: value_expr,
        }];
        loop_body.extend(tail_body);
        let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
        let init = vec![
            MirStatement::Let {
                name: arr_temp,
                initializer: Some(iterable),
                mutable: false,
            },
            MirStatement::Let {
                name: idx_temp,
                initializer: Some(zero),
                mutable: true,
            },
        ];
        vec![MirStatement::For {
            initializer: Some(Box::new(MirForInitializer::Multiple(init))),
            condition: Some(cond),
            update: Some(update),
            body: loop_body,
        }]
    }

    pub(in crate::mir::model::lowering) fn iterable_plan(
        &self,
        iterable: MirExprId,
    ) -> Option<MirIterablePlan> {
        let class_name = self.expr_class_name(iterable)?;
        let layout = self.classes.get(&class_name)?;

        if let Some(&(iterator_slot, _, _, ref return_class)) = layout.methods.get("iterator") {
            let iterator_class = return_class.clone().or_else(|| {
                layout
                    .methods
                    .contains_key("next")
                    .then(|| class_name.clone())
            })?;
            let iterator_layout = self.classes.get(&iterator_class)?;
            let &(next_slot, _, _, _) = iterator_layout.methods.get("next")?;
            return Some(MirIterablePlan {
                iterator_slot: Some(iterator_slot),
                next_slot,
            });
        }

        let &(next_slot, _, _, _) = layout.methods.get("next")?;
        Some(MirIterablePlan {
            iterator_slot: None,
            next_slot,
        })
    }

    /// Lowers `for (let k in arr)` by walking indices `0..arr.length` as strings
    /// (matching JS/TSP `for...in` key semantics over arrays).
    pub(in crate::mir::model::lowering) fn lower_for_in(
        &mut self,
        statement: &ast::ForInStatement,
    ) -> Vec<MirStatement> {
        let key_name = match &statement.binding {
            ast::ForEachBinding::Variable(variable) => {
                if variable.declarations.len() != 1 {
                    self.diagnose(&statement.span, "for-in 的多变量声明");
                    return Vec::new();
                }
                match &variable.declarations[0].pattern {
                    ast::BindingPattern::Identifier(id) => id.name.clone(),
                    _ => {
                        self.diagnose(&statement.span, "for-in 的解构绑定");
                        return Vec::new();
                    }
                }
            }
            ast::ForEachBinding::Expression(expr) => match &expr.kind {
                ast::ExpressionKind::Identifier(id) => id.name.clone(),
                _ => {
                    self.diagnose(&statement.span, "for-in 的非标识符绑定");
                    return Vec::new();
                }
            },
        };
        let arr_temp = format!("$forin_arr_{}", self.destructure_counter);
        let idx_temp = format!("$forin_idx_{}", self.destructure_counter);
        self.destructure_counter += 1;

        let iterable = self.lower_expression(&statement.expression);
        self.declare_local_with_kind(arr_temp.clone(), LocalKind::Mutable, MirValueKind::Array);
        self.declare_local_with_kind(idx_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
        self.declare_local_with_kind(key_name.clone(), LocalKind::Mutable, MirValueKind::String);

        let arr_ref = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let len_expr = self.expression_id(MirExpression::Member {
            object: arr_ref,
            property: "length".to_owned(),
        });
        let idx_ref_cond = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let cond = self.expression_id(MirExpression::Binary {
            op: "<".to_owned(),
            left: idx_ref_cond,
            right: len_expr,
        });
        let idx_ref_upd = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let update = self.expression_id(MirExpression::Update {
            op: "++".to_owned(),
            prefix: true,
            operand: idx_ref_upd,
        });
        let idx_ref_body = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let to_str_callee = self.expression_id(MirExpression::Member {
            object: idx_ref_body,
            property: "toString".to_owned(),
        });
        let key_str = self.expression_id(MirExpression::Call {
            callee: to_str_callee,
            args: Vec::new(),
        });
        let mut body = vec![MirStatement::Let {
            name: key_name,
            initializer: Some(key_str),
            mutable: true,
        }];
        body.extend(self.lower_statements(std::slice::from_ref(&statement.body)));
        let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
        vec![
            MirStatement::Let {
                name: arr_temp,
                initializer: Some(iterable),
                mutable: false,
            },
            MirStatement::For {
                initializer: Some(Box::new(MirForInitializer::Variable(MirStatement::Let {
                    name: idx_temp,
                    initializer: Some(zero),
                    mutable: true,
                }))),
                condition: Some(cond),
                update: Some(update),
                body,
            },
        ]
    }
}
