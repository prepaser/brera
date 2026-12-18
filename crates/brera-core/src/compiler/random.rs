use crate::{Compiler, Diagnostic, Instruction, RandomCommand, Span};

impl Compiler {
    pub(super) fn compile_random_command(
        &mut self,
        spec: RandomCommand,
        command: &str,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        match spec {
            RandomCommand::Seed => {
                if arguments.len() != 1 {
                    self.diagnostics.push(Diagnostic::error(
                        "E_RANDOMIZE_ARGS",
                        "RANDOMIZE requires exactly one seed",
                        span,
                    ));
                } else if let Some(seed) = self.expr(&arguments[0], span) {
                    code.push(Instruction::Randomize { seed, span });
                }
            }
            RandomCommand::Dump | RandomCommand::Init => {
                if !argument.trim().is_empty() {
                    self.diagnostics.push(Diagnostic::error(
                        "E_RAND_STATE_ARGS",
                        format!("{command} does not accept arguments"),
                        span,
                    ));
                    return;
                }
                let target = self.variable_id("RANDDATA");
                code.push(match spec {
                    RandomCommand::Dump => Instruction::DumpRandom { target, span },
                    RandomCommand::Init => Instruction::InitRandom { target, span },
                    RandomCommand::Seed => unreachable!(),
                });
            }
        }
    }
}
