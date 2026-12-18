use crate::{Compiler, CsvCommand, Diagnostic, ExprOp, Instruction, Span};

use super::scalar_target;

impl Compiler {
    pub(super) fn compile_csv_command(
        &mut self,
        spec: CsvCommand,
        command: &str,
        builtin: u32,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let (minimum, maximum) = spec.arity();
        if !(minimum..=maximum).contains(&arguments.len()) {
            let range = if minimum == 1 {
                "one or two"
            } else {
                "two or three"
            };
            self.diagnostics.push(Diagnostic::error(
                "E_BUILTIN_ARITY",
                format!("{command} requires {range} arguments"),
                span,
            ));
            return;
        }
        let values = arguments
            .iter()
            .filter_map(|argument| self.expr(argument, span))
            .collect::<Vec<_>>();
        if !(minimum..=maximum).contains(&values.len()) {
            return;
        }
        let result = self.variables.intern_upper(spec.result_variable());
        code.push(Instruction::Set(std::sync::Arc::new(
            crate::SetInstruction {
                target: scalar_target(result),
                value: smallvec::smallvec![ExprOp::Builtin(Box::new(crate::BuiltinExpr {
                    builtin,
                    arguments: values,
                }))],
                span,
            },
        )));
    }
}
