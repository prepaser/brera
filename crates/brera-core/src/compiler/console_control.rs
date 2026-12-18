use crate::{
    Compiler, ConsoleControlCommand, Diagnostic, DrawLineCommand, ExprOp, Instruction, Span,
};

impl Compiler {
    pub(super) fn compile_console_control(
        &mut self,
        spec: ConsoleControlCommand,
        command: &str,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        match spec {
            ConsoleControlCommand::BreakButton => {
                if argument.trim().is_empty() {
                    code.push(Instruction::BreakButton { span });
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_BREAKBUTTON_ARGS",
                        "BREAKBUTTON does not accept arguments",
                        span,
                    ));
                }
            }
            ConsoleControlCommand::ReuseLastLine => {
                if let Some(value) = self.form(argument, span) {
                    code.push(Instruction::ReuseLine { value, span });
                }
            }
            ConsoleControlCommand::ClearLine => {
                if let Some(lines) = self.expr(argument, span) {
                    code.push(Instruction::ClearLine { lines, span });
                }
            }
            ConsoleControlCommand::Redraw => {
                if let Some(mode) = self.expr(argument, span) {
                    code.push(Instruction::Redraw { mode, span });
                }
            }
            ConsoleControlCommand::DrawLine(kind) => {
                self.compile_console_draw_line(kind, argument, code, span);
            }
            ConsoleControlCommand::SkipDisplay => {
                if let Some(value) = self.expr(argument, span) {
                    code.push(Instruction::SkipDisplay { value, span });
                }
            }
            ConsoleControlCommand::SkipLog => {
                if let Some(value) = self.expr(argument, span) {
                    code.push(Instruction::MessageSkip { value, span });
                }
            }
            ConsoleControlCommand::NoSkip { enter } => {
                if argument.trim().is_empty() {
                    code.push(Instruction::NoSkip { enter, span });
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_NOSKIP_ARGS",
                        format!("{command} does not accept arguments"),
                        span,
                    ));
                }
            }
        }
    }

    fn compile_console_draw_line(
        &mut self,
        kind: DrawLineCommand,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let (value, approximation) = match kind {
            DrawLineCommand::Default if argument.is_empty() => (None, false),
            DrawLineCommand::Default if matches!(argument, "-" | "=") => (
                Some(smallvec::smallvec![ExprOp::String(
                    self.strings.intern(argument)
                )]),
                true,
            ),
            DrawLineCommand::Default => {
                self.diagnostics.push(Diagnostic::error(
                    "E_DRAWLINE_ARGS",
                    "DRAWLINE does not accept arguments",
                    span,
                ));
                return;
            }
            DrawLineCommand::Custom if argument.is_empty() => {
                self.diagnostics.push(Diagnostic::error(
                    "E_DRAWLINE_EMPTY",
                    "CUSTOMDRAWLINE pattern must not be empty",
                    span,
                ));
                return;
            }
            DrawLineCommand::Custom => (
                Some(smallvec::smallvec![ExprOp::String(
                    self.strings.intern(argument)
                )]),
                false,
            ),
            DrawLineCommand::Form => {
                let Some(value) = self.form(argument, span) else {
                    return;
                };
                (Some(value), false)
            }
        };
        code.push(Instruction::DrawLine {
            value: value.map(Box::new),
            approximation,
            span,
        });
    }
}
