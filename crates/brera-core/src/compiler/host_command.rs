use crate::{Compiler, Diagnostic, HostCommand, Instruction, Span, TextBoxCommand};

impl Compiler {
    pub(super) fn compile_host_command(
        &mut self,
        spec: HostCommand,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        match spec {
            HostCommand::AsyncStart => {
                let expression = format!("ASYNC({argument})");
                if let Some(value) = self.expr(&expression, span) {
                    code.push(Instruction::Set(std::sync::Arc::new(
                        crate::SetInstruction {
                            target: super::scalar_target(self.variables.intern("RESULT")),
                            value,
                            span,
                        },
                    )));
                }
            }
            HostCommand::ClearTextBox => {
                if argument.trim().is_empty() {
                    code.push(Instruction::TextBox {
                        command: TextBoxCommand::Clear,
                        span,
                    });
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_CLEARTEXTBOX_ARGS",
                        "CLEARTEXTBOX does not accept arguments",
                        span,
                    ));
                }
            }
            HostCommand::SetTextBox => {
                let expression = format!("SETTEXTBOX({argument})");
                if let Some(value) = self.expr(&expression, span) {
                    code.push(Instruction::Set(std::sync::Arc::new(
                        crate::SetInstruction {
                            target: super::scalar_target(self.variables.intern("RESULT")),
                            value,
                            span,
                        },
                    )));
                }
            }
            HostCommand::GetTime => {
                if argument.trim().is_empty() {
                    code.push(Instruction::GetTime { span });
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_GETTIME_ARGS",
                        "GETTIME does not accept arguments",
                        span,
                    ));
                }
            }
        }
    }
}
