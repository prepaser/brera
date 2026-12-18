use crate::{Compiler, ConsoleStyleCommand, Diagnostic, ExprOp, Instruction, Span};

impl Compiler {
    pub(super) fn compile_console_style(
        &mut self,
        spec: ConsoleStyleCommand,
        command: &str,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let arguments = if argument.trim().is_empty() {
            &[][..]
        } else {
            arguments
        };
        if spec.ignores_arguments() {
            if !arguments.is_empty() {
                self.diagnostics.push(Diagnostic::warning(
                    "W_IGNORED_ARGUMENT",
                    format!("{command} ignores its arguments"),
                    span,
                ));
            }
        } else if !spec.accepts(arguments.len()) {
            self.console_style_arity_error(spec, command, arguments.len(), span);
            return;
        }
        match spec {
            ConsoleStyleCommand::Alignment => self.compile_alignment(argument, code, span),
            ConsoleStyleCommand::SetFont => {
                let value = arguments
                    .first()
                    .and_then(|argument| self.expr(argument, span));
                if arguments.is_empty() || value.is_some() {
                    code.push(Instruction::SetFont {
                        value: value.map(Box::new),
                        span,
                    });
                }
            }
            ConsoleStyleCommand::Tooltip(command) => {
                let Some(arguments) = arguments
                    .iter()
                    .map(|argument| self.expr(argument, span))
                    .collect::<Option<Vec<_>>>()
                else {
                    return;
                };
                code.push(Instruction::Tooltip {
                    command,
                    arguments,
                    span,
                });
            }
            ConsoleStyleCommand::FontStyle { value, add } => {
                let value = if let Some(value) = value {
                    smallvec::smallvec![ExprOp::Int(value)]
                } else if let Some(argument) = arguments.first() {
                    let Some(value) = self.expr(argument, span) else {
                        return;
                    };
                    value
                } else {
                    smallvec::smallvec![ExprOp::Int(0)]
                };
                code.push(Instruction::FontStyle { value, add, span });
            }
            ConsoleStyleCommand::ForceKana => {
                if let Some(mode) = self.expr(&arguments[0], span) {
                    code.push(Instruction::ForceKana { mode, span });
                }
            }
            ConsoleStyleCommand::SetColor { background } => {
                let Some(components) = arguments
                    .iter()
                    .map(|argument| self.color_expression(argument, span))
                    .collect::<Option<Vec<_>>>()
                else {
                    return;
                };
                code.push(Instruction::SetColor {
                    components,
                    background,
                    span,
                });
            }
            ConsoleStyleCommand::SetNamedColor { background } => {
                self.compile_named_color(command, argument, background, code, span);
            }
            ConsoleStyleCommand::ResetColor { background } => {
                code.push(Instruction::ResetColor { background, span });
            }
        }
    }

    fn color_expression(&mut self, argument: &str, span: Span) -> Option<crate::ExprCode> {
        let value = argument.trim();
        if let Some(hex) = value.strip_prefix('#')
            && hex.len() == 6
            && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return i64::from_str_radix(hex, 16)
                .ok()
                .map(|value| smallvec::smallvec![ExprOp::Int(value)]);
        }
        self.expr(value, span)
    }

    fn console_style_arity_error(
        &mut self,
        spec: ConsoleStyleCommand,
        command: &str,
        received: usize,
        span: Span,
    ) {
        let (error, message) = match spec {
            ConsoleStyleCommand::Alignment => (
                "E_ALIGNMENT",
                "ALIGNMENT requires LEFT, CENTER, or RIGHT".into(),
            ),
            ConsoleStyleCommand::SetFont => (
                "E_SETFONT_ARGS",
                "SETFONT accepts at most one argument".into(),
            ),
            ConsoleStyleCommand::Tooltip(crate::TooltipCommand::SetColor) => (
                "E_BUILTIN_ARITY",
                format!("{command} expects 2..=2 arguments, received {received}"),
            ),
            ConsoleStyleCommand::Tooltip(_) => (
                "E_BUILTIN_ARITY",
                format!("{command} expects 1..=1 arguments, received {received}"),
            ),
            ConsoleStyleCommand::FontStyle { value: Some(_), .. } => {
                ("E_FONTSTYLE_ARGS", format!("{command} takes no arguments"))
            }
            ConsoleStyleCommand::FontStyle { value: None, .. } => (
                "E_FONTSTYLE_ARGS",
                "FONTSTYLE accepts at most one argument".into(),
            ),
            ConsoleStyleCommand::ForceKana => {
                ("E_FORCEKANA_ARGS", "FORCEKANA requires one argument".into())
            }
            ConsoleStyleCommand::SetColor { .. } => (
                "E_SETCOLOR_ARGS",
                format!("{command} requires packed RGB or three components"),
            ),
            ConsoleStyleCommand::SetNamedColor { .. } => {
                ("E_COLOR_NAME", format!("{command} requires one color name"))
            }
            ConsoleStyleCommand::ResetColor { .. } => {
                ("E_RESETCOLOR_ARGS", format!("{command} takes no arguments"))
            }
        };
        self.diagnostics
            .push(Diagnostic::error(error, message, span));
    }

    fn compile_alignment(&mut self, argument: &str, code: &mut super::CodeBuffer, span: Span) {
        let value = argument.trim().to_ascii_uppercase();
        if matches!(value.as_str(), "LEFT" | "CENTER" | "RIGHT") {
            code.push(Instruction::Alignment { value, span });
        } else {
            self.diagnostics.push(Diagnostic::error(
                "E_ALIGNMENT",
                "ALIGNMENT requires LEFT, CENTER, or RIGHT",
                span,
            ));
        }
    }

    fn compile_named_color(
        &mut self,
        command: &str,
        argument: &str,
        background: bool,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let name = argument.trim();
        if name.eq_ignore_ascii_case("transparent") {
            self.diagnostics.push(Diagnostic::error(
                "E_COLOR_TRANSPARENT",
                format!("{command} cannot use Transparent"),
                span,
            ));
        } else if let Some(rgb) = crate::color_from_name(name) {
            code.push(Instruction::SetNamedColor {
                rgb,
                background,
                span,
            });
        } else {
            self.diagnostics.push(Diagnostic::error(
                "E_COLOR_NAME",
                format!("{command} does not recognize color name {name:?}"),
                span,
            ));
        }
    }
}
