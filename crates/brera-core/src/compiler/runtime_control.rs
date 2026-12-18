use crate::{Compiler, Diagnostic, Instruction, RuntimeControlCommand, Span};

impl Compiler {
    pub(super) fn compile_runtime_control(
        &mut self,
        spec: RuntimeControlCommand,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        match spec {
            RuntimeControlCommand::ResetGlobal => {
                self.compile_empty_runtime_command(
                    argument,
                    "E_RESETGLOBAL_ARGS",
                    "RESETGLOBAL takes no arguments",
                    Instruction::ResetGlobal { span },
                    code,
                    span,
                );
            }
            RuntimeControlCommand::ResetData => {
                self.compile_empty_runtime_command(
                    argument,
                    "E_RESETDATA_ARGS",
                    "RESETDATA takes no arguments",
                    Instruction::ResetData { span },
                    code,
                    span,
                );
            }
            RuntimeControlCommand::Throw => {
                if let Some(value) = self.form(argument, span) {
                    code.push(Instruction::Throw { value, span });
                }
            }
            RuntimeControlCommand::Assert => {
                if self.debug_mode
                    && let Some(condition) = self.expr(argument, span)
                {
                    code.push(Instruction::Assert { condition, span });
                }
            }
            RuntimeControlCommand::DebugClear => {
                if self.debug_mode {
                    self.compile_empty_runtime_command(
                        argument,
                        "E_DEBUGCLEAR_ARGS",
                        "DEBUGCLEAR does not accept arguments",
                        Instruction::DebugClear { span },
                        code,
                        span,
                    );
                }
            }
            RuntimeControlCommand::Restart => {
                self.compile_empty_runtime_command(
                    argument,
                    "E_RESTART_ARGS",
                    "RESTART does not accept arguments",
                    Instruction::Restart { span },
                    code,
                    span,
                );
            }
            RuntimeControlCommand::Quit { restart, confirm } => {
                self.compile_empty_runtime_command(
                    argument,
                    "E_QUIT_ARGS",
                    "QUIT commands do not accept arguments",
                    Instruction::Quit {
                        restart,
                        confirm,
                        span,
                    },
                    code,
                    span,
                );
            }
            RuntimeControlCommand::Await => {
                let timeout = if argument.trim().is_empty() {
                    None
                } else {
                    self.expr(argument, span)
                };
                code.push(Instruction::Await {
                    timeout: timeout.map(Box::new),
                    span,
                });
            }
            RuntimeControlCommand::UpdateCheck => {
                self.compile_empty_runtime_command(
                    argument,
                    "E_UPDATECHECK_ARGS",
                    "UPDATECHECK does not accept arguments",
                    Instruction::UpdateCheck { span },
                    code,
                    span,
                );
            }
        }
    }

    fn compile_empty_runtime_command(
        &mut self,
        argument: &str,
        error: &'static str,
        message: &'static str,
        instruction: Instruction,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if argument.trim().is_empty() {
            code.push(instruction);
        } else {
            self.diagnostics
                .push(Diagnostic::error(error, message, span));
        }
    }
}
