use crate::{Compiler, Diagnostic, Instruction, Span, TrainingCommand};

impl Compiler {
    pub(super) fn compile_training_command(
        &mut self,
        spec: TrainingCommand,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let count = if argument.trim().is_empty() {
            0
        } else {
            arguments.len()
        };
        if count != spec.arity() || (count == 1 && arguments[0].is_empty()) {
            let (error, message) = match spec {
                TrainingCommand::ParameterUpdate { character: false } => {
                    ("E_UPCHECK_ARITY", "UPCHECK does not accept arguments")
                }
                TrainingCommand::ParameterUpdate { character: true } => {
                    ("E_CUPCHECK_ARITY", "CUPCHECK requires one character index")
                }
                TrainingCommand::Call => (
                    "E_CALLTRAIN_ARGS",
                    "CALLTRAIN requires one integer expression",
                ),
                TrainingCommand::Stop => (
                    "E_STOPCALLTRAIN_ARGS",
                    "STOPCALLTRAIN does not accept arguments",
                ),
                TrainingCommand::Execute => {
                    ("E_DOTRAIN_ARGS", "DOTRAIN requires one integer expression")
                }
            };
            self.diagnostics
                .push(Diagnostic::error(error, message, span));
            return;
        }
        match spec {
            TrainingCommand::ParameterUpdate { character } => {
                if character {
                    if let Some(character) = self.expr(&arguments[0], span) {
                        code.push(Instruction::ParameterUpdate {
                            character: Some(Box::new(character)),
                            span,
                        });
                    }
                } else {
                    code.push(Instruction::ParameterUpdate {
                        character: None,
                        span,
                    });
                }
            }
            TrainingCommand::Call => {
                if let Some(count) = self.expr(&arguments[0], span) {
                    self.variables.intern("SELECTCOM");
                    code.push(Instruction::CallTrain { count, span });
                }
            }
            TrainingCommand::Stop => code.push(Instruction::StopCallTrain { span }),
            TrainingCommand::Execute => {
                if let Some(command) = self.expr(&arguments[0], span) {
                    for variable in ["RESULT", "SELECTCOM", "TRAINNAME"] {
                        self.variables.intern_upper(variable);
                    }
                    code.push(Instruction::DoTrain { command, span });
                }
            }
        }
    }
}
