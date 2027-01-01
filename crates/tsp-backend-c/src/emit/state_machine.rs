//! Shared skeleton for stackless state-machine emitters.
//!
//! Generators, async functions, and async generators all lower to the same
//! two-function shape:
//!
//! 1. a resumable step function that switches on the heap frame's `state`
//!    field and jumps to a per-suspension label inside the body;
//! 2. a callable entry wrapper that evaluates captures and parameters eagerly,
//!    allocates the heap frame, and copies those values (plus any capability
//!    prologue bindings) into the frame's persistent slot vector.
//!
//! [`FrameKind`] describes the differences between the three flavours (frame
//! type, status out-parameter, label prefix) so the wrapper bindings, slot
//! seeding, step-function head/tail, and dispose unwinding live in one place.

use tsp_ir::{CoreCapability, CoreFunction, LocalId};

use super::CEmitter;

/// Which flavour of heap frame a state machine runs on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameKind {
    Generator,
    /// A function whose body is a resumable algebraic-effect computation.
    /// It shares the generator ABI shape but is created with an effect marker.
    Effect,
    /// An effectful async function. It is driven synchronously by the effect
    /// protocol (awaiting values at suspension points), while its top-level
    /// boundary returns a Promise.
    AsyncEffect,
    /// A `function*` whose body performs algebraic effects. Its value is a
    /// user-visible iterator, but an effect operation suspends it as a pending
    /// request to the enclosing handler instead of producing a user yield.
    EffectGenerator,
    Async,
    AsyncGen,
}

impl FrameKind {
    fn frame_type(self) -> &'static str {
        match self {
            FrameKind::Generator => "TspGenerator",
            FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator => {
                "TspGenerator"
            }
            FrameKind::Async => "TspAsyncFrame",
            FrameKind::AsyncGen => "TspAsyncGenFrame",
        }
    }

    fn frame_name(self) -> &'static str {
        match self {
            FrameKind::Generator => "generator",
            FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator => "generator",
            FrameKind::Async => "async_frame",
            FrameKind::AsyncGen => "async_gen",
        }
    }

    /// The status out-parameter declaration of the step function.
    fn status_param(self) -> &'static str {
        match self {
            FrameKind::Generator => "bool *done",
            FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator => "bool *done",
            FrameKind::Async => "bool *suspended",
            FrameKind::AsyncGen => "uint8_t *status",
        }
    }

    fn status_name(self) -> &'static str {
        match self {
            FrameKind::Generator => "done",
            FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator => "done",
            FrameKind::Async => "suspended",
            FrameKind::AsyncGen => "status",
        }
    }

    /// Label prefix of the per-state resume points.
    fn label_prefix(self) -> &'static str {
        match self {
            FrameKind::Generator => "tsp_gen_state_",
            FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator => {
                "tsp_effect_state_"
            }
            FrameKind::Async => "tsp_async_state_",
            FrameKind::AsyncGen => "tsp_async_gen_state_",
        }
    }

    /// The resume label of `state`.
    pub(crate) fn label(self, state: usize) -> String {
        format!("{}{state}", self.label_prefix())
    }

    /// The expression naming the frame's suspended-state field.
    pub(crate) fn state_field(self) -> String {
        format!("{}->state", self.frame_name())
    }

    /// The expression naming the frame's unwind-control field.
    pub(crate) fn ctrl_field(self) -> String {
        format!("{}->ctrl", self.frame_name())
    }

    /// Statement storing `value` into the step function's status out-parameter.
    pub(crate) fn status_assign(self, value: &str) -> String {
        format!("*{} = {value};", self.status_name())
    }

    /// Statement reporting that the state machine has finished.
    pub(crate) fn status_done(self) -> String {
        self.status_assign(match self {
            FrameKind::Generator => "true",
            FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator => "true",
            FrameKind::Async => "false",
            FrameKind::AsyncGen => "TSP_ASYNC_GEN_DONE",
        })
    }

    fn new_frame_call(self, step_name: &str, step_slots: usize, self_expr: &str) -> String {
        let constructor = match self {
            FrameKind::Generator => "tsp_generator_new",
            FrameKind::Effect => "tsp_effect_new",
            FrameKind::AsyncEffect => "tsp_effect_async_new",
            FrameKind::EffectGenerator => "tsp_effect_generator_new",
            FrameKind::Async => "tsp_async_new",
            FrameKind::AsyncGen => "tsp_async_gen_new",
        };
        format!("{constructor}({step_name}, {step_slots}u, {self_expr})")
    }

    fn set_slot_call(self, frame_slot: usize, index: u32) -> String {
        let setter = match self {
            FrameKind::Generator => "tsp_generator_set_slot",
            FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator => {
                "tsp_generator_set_slot"
            }
            FrameKind::Async => "tsp_async_set_slot",
            FrameKind::AsyncGen => "tsp_async_gen_set_slot",
        };
        format!("{setter}(slots[{frame_slot}], {index}u, slots[{index}]);")
    }
}

impl CEmitter<'_> {
    /// Builds the step function: prologue, `switch (state)` dispatch to the
    /// suspension labels, the emitted body, and the completion epilogue.
    pub(crate) fn build_step_function(
        kind: FrameKind,
        step_name: &str,
        state_count: usize,
        step_body: &str,
    ) -> String {
        let frame = kind.frame_name();
        let mut code = String::new();
        code.push_str(&format!(
            "static TspValue {step_name}({} *{frame}, {}) {{\n",
            kind.frame_type(),
            kind.status_param()
        ));
        code.push_str(&format!("  TspValue *slots = {frame}->slots;\n"));
        code.push_str("  (void)slots;\n");
        code.push_str(&format!("  (void){};\n", kind.status_name()));
        code.push_str("  TspResult tsp_try_res;\n");
        code.push_str("  (void)tsp_try_res;\n");
        code.push_str(&format!("  switch ({}->state) {{\n", frame));
        for state in 0..state_count {
            code.push_str(&format!("    case {state}: goto {};\n", kind.label(state)));
        }
        code.push_str("    default:\n");
        code.push_str(&format!("      {}\n", kind.status_done()));
        code.push_str("      return tsp_undefined();\n");
        code.push_str("  }\n");
        code.push_str(&format!("{}: ;\n", kind.label(0)));
        code.push_str(step_body);
        code.push_str(&format!("  {frame}->state = -1;\n"));
        code.push_str(&format!("  {}\n", kind.status_done()));
        code.push_str("  return tsp_undefined();\n");
        code.push_str("}\n\n");
        code
    }

    /// Emits the capture-copy prologue shared by every function entry.
    pub(crate) fn emit_capture_bindings(&mut self, func: &CoreFunction) {
        for (index, capture) in func.captures.iter().enumerate() {
            let slot = capture.local.0;
            let value = format!("tsp_closure_capture(closure, {index})");
            if self.boxed_locals.contains(&capture.local) && !capture.mutable {
                // Effect frames box every local so handler drivers can copy
                // slot cells. An immutable capture carries its value, not an
                // outer cell, so give it a private cell of its own.
                self.line(&format!(
                    "if (closure.tag == TSP_VAL_OBJ) {{ slots[{slot}] = tsp_box_new({value}); }}"
                ));
            } else {
                self.line(&format!(
                    "if (closure.tag == TSP_VAL_OBJ) {{ slots[{slot}] = {value}; }}"
                ));
            }
        }
    }

    /// Emits parameter binding: positional arguments, rest arrays, default
    /// expressions, and boxing of captured parameters.
    pub(crate) fn emit_parameter_bindings(&mut self, func: &CoreFunction) {
        for (index, param) in func.params.iter().enumerate() {
            let local = param.local.0;
            let index = index as u32;
            if param.is_rest {
                self.line(&format!("if (argc > {index}u) {{"));
                self.indent += 1;
                self.line(&format!(
                    "slots[{local}] = tsp_array_new(argc - {index}u, args + {index});"
                ));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                self.line(&format!("slots[{local}] = tsp_array_new(0, NULL);"));
                self.indent -= 1;
                self.line("}");
            } else if let Some(default) = &param.default {
                self.line(&format!("if (argc > {index}u) {{"));
                self.indent += 1;
                self.line(&format!("slots[{local}] = args[{index}];"));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                let temp = self.alloc_temp();
                self.emit_expr(default, temp);
                self.line(&format!("slots[{local}] = slots[{temp}];"));
                self.indent -= 1;
                self.line("}");
            } else {
                self.line(&format!(
                    "slots[{local}] = argc > {index}u ? args[{index}] : tsp_undefined();"
                ));
            }
            if self.boxed_locals.contains(&param.local) {
                self.line(&format!("slots[{local}] = tsp_box_new(slots[{local}]);"));
            }
        }
    }

    /// Binds the lexical receiver of a method closure to a temp slot and
    /// installs it as the emitter's `self` override. Returns the `self`
    /// expression to seed into a heap frame.
    pub(crate) fn emit_lexical_receiver(&mut self, func: &CoreFunction) -> String {
        if let Some(receiver) = func.lexical_receiver {
            let slot = self.alloc_temp();
            self.line(&format!(
                "slots[{slot}] = tsp_closure_capture(closure, {});",
                func.captures.len()
            ));
            self.self_override = Some(format!("slots[{slot}]"));
            self.current_class = Some(receiver.class);
            self.current_is_static = receiver.is_static;
            format!("slots[{slot}]")
        } else {
            "self".to_string()
        }
    }

    /// Allocates the heap frame and copies captures, parameters, and capability
    /// prologue bindings into its persistent slots. Returns the frame's slot.
    pub(crate) fn emit_frame_setup(
        &mut self,
        kind: FrameKind,
        func: &CoreFunction,
        step_name: &str,
        step_slots: usize,
        self_expr: &str,
        capability_bindings: &[(LocalId, CoreCapability)],
    ) -> usize {
        let frame_slot = self.alloc_temp();
        let new_call = kind.new_frame_call(step_name, step_slots, self_expr);
        self.line(&format!("slots[{frame_slot}] = {new_call};"));
        self.line("{");
        self.indent += 1;
        let mut copy_indices: Vec<u32> = Vec::new();
        copy_indices.extend(func.captures.iter().map(|capture| capture.local.0));
        copy_indices.extend(func.params.iter().map(|param| param.local.0));
        for index in &copy_indices {
            self.line(&kind.set_slot_call(frame_slot, *index));
        }
        for (local, key) in capability_bindings {
            self.line(&format!(
                "slots[{}] = tsp_cap_get({});",
                local.0,
                super::c_string_literal(&key.runtime_key())
            ));
            if self.boxed_locals.contains(local) {
                self.line(&format!(
                    "slots[{}] = tsp_box_new(slots[{}]);",
                    local.0, local.0
                ));
            }
            self.emit_pending_jump();
            self.line(&kind.set_slot_call(frame_slot, local.0));
        }
        if matches!(
            kind,
            FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator
        ) {
            // Effect frames box every local so handler drivers can share
            // lexical cells. Locals not populated above still need their cell
            // before a handler or continuation can address them.
            let initialized: std::collections::HashSet<u32> = copy_indices
                .into_iter()
                .chain(capability_bindings.iter().map(|(local, _)| local.0))
                .collect();
            for index in 0..self.locals as u32 {
                let local = LocalId(index);
                if self.boxed_locals.contains(&local) && !initialized.contains(&index) {
                    self.line(&format!(
                        "tsp_generator_set_slot(slots[{frame_slot}], {index}u, tsp_box_new(tsp_undefined()));"
                    ));
                }
            }
        }
        self.indent -= 1;
        self.line("}");
        frame_slot
    }

    /// Unwinds active `try ... finally` blocks with `ctrl = 4` (DISPOSE) when a
    /// suspended frame is disposed early, or completes immediately if there is
    /// no enclosing `try`.
    pub(crate) fn emit_dispose_jump(&mut self, kind: FrameKind) {
        let try_index =
            self.frames
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, frame)| match frame {
                    super::ControlFrame::Try { .. } => Some(index),
                    _ => None,
                });
        let finally_label = try_index.and_then(|try_index| match &mut self.frames[try_index] {
            super::ControlFrame::Try {
                finally_label,
                ctrl_used,
                ..
            } => {
                *ctrl_used = true;
                Some(finally_label.clone())
            }
            _ => None,
        });
        if let Some(finally_label) = finally_label {
            self.line(&format!("{} = 4;", kind.ctrl_field()));
            self.line(&format!("goto {finally_label};"));
        } else {
            self.line(&format!("{} = -1;", kind.state_field()));
            self.line(&kind.status_done());
            self.line("return tsp_undefined();");
        }
    }
}
