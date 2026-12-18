use crate::{
    Compiler, Diagnostic, GraphicsCommand, Instruction, Span, commands::graphics::GraphicsSpec,
};

impl Compiler {
    pub(super) fn compile_graphics_command(
        &mut self,
        spec: GraphicsSpec,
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
        if !spec.accepts(arguments.len()) {
            let message = if matches!(spec.command, GraphicsCommand::Clear) {
                format!("{command} requires either 2 or 6 arguments")
            } else if spec.minimum == spec.maximum {
                format!("{command} requires {} arguments", spec.minimum)
            } else {
                format!(
                    "{command} requires between {} and {} arguments",
                    spec.minimum, spec.maximum
                )
            };
            self.diagnostics
                .push(Diagnostic::error("E_GRAPHICS_ARGS", message, span));
            return;
        }

        let matrix_arity = match spec.command {
            GraphicsCommand::DrawGraphics => 11,
            GraphicsCommand::DrawSprite => 7,
            _ => usize::MAX,
        };
        let matrix = (arguments.len() == matrix_arity)
            .then(|| self.array_reference_target(&arguments[matrix_arity - 1], span))
            .flatten();
        let expression_arguments = if matrix.is_some() {
            &arguments[..matrix_arity - 1]
        } else {
            arguments
        };
        let values = expression_arguments
            .iter()
            .filter_map(|argument| self.expr(argument, span))
            .collect::<Vec<_>>();
        if values.len() >= spec.minimum {
            code.push(Instruction::Graphics(Box::new(
                crate::GraphicsInstruction {
                    command: spec.command,
                    arguments: values,
                    matrix,
                    span,
                },
            )));
        }
    }
}
