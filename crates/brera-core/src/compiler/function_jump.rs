use crate::{Compiler, Diagnostic, Instruction, Span};

use super::{
    control_flow::{ControlFlowState, MissingLabelBehavior, PendingLabelJump, TryCallBlock},
    syntax::{split_formed_goto, split_static_goto},
};

impl Compiler {
    pub(super) fn compile_function_jump(
        &mut self,
        spec: crate::commands::flow::GotoSpec,
        argument: &str,
        command: &str,
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if spec.dynamic {
            self.compile_dynamic_function_jump(spec, argument, command, state, code, span);
            return;
        }

        let label = self.variable_name_key(split_static_goto(argument).trim_start_matches('$'));
        if label.is_empty() {
            self.diagnostics.push(Diagnostic::error(
                "E_GOTO_LABEL",
                "GOTO requires a local label",
                span,
            ));
            return;
        }
        let instruction = code.len();
        code.push(Instruction::Jump {
            target: u32::MAX,
            span,
        });
        state.label_jumps.push(PendingLabelJump {
            instruction,
            label,
            missing: match spec.missing {
                crate::commands::flow::MissingTarget::Fallthrough => {
                    MissingLabelBehavior::Fallthrough
                }
                crate::commands::flow::MissingTarget::Catch => MissingLabelBehavior::Catch,
                crate::commands::flow::MissingTarget::Error => MissingLabelBehavior::Error,
            },
            span,
        });
        if spec.missing == crate::commands::flow::MissingTarget::Catch {
            state.try_stack.push(TryCallBlock {
                missing_jump: Some(instruction),
                success_jump: None,
                span,
            });
        }
    }

    fn compile_dynamic_function_jump(
        &mut self,
        spec: crate::commands::flow::GotoSpec,
        argument: &str,
        command: &str,
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let label = split_formed_goto(argument);
        if label.is_empty() {
            self.diagnostics.push(Diagnostic::error(
                "E_GOTO_LABEL",
                format!("{command} requires a formed local label"),
                span,
            ));
        } else if let Some(name) = self.form(label, span) {
            code.push(Instruction::DynamicGoto {
                name: Box::new(name),
                optional: spec.missing != crate::commands::flow::MissingTarget::Error,
                missing_target: (spec.missing == crate::commands::flow::MissingTarget::Catch)
                    .then_some(u32::MAX),
                span,
            });
            if spec.missing == crate::commands::flow::MissingTarget::Catch {
                state.try_stack.push(TryCallBlock {
                    missing_jump: Some(code.len() - 1),
                    success_jump: None,
                    span,
                });
            }
        }
    }
}
