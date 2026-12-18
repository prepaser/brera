use crate::{Compiler, DataTableCommand, Diagnostic, Instruction, Span};

use super::scalar_target;

impl Compiler {
    pub(super) fn compile_data_table_command(
        &mut self,
        spec: DataTableCommand,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if spec == DataTableCommand::ColumnOptions {
            self.compile_data_table_column_options(arguments, code, span);
            return;
        }
        let name = spec
            .expression_name()
            .expect("non-column DataTable command has an expression name");
        let expression = format!("{name}({argument})");
        let Some(value) = self.expr(&expression, span) else {
            return;
        };
        let result = spec
            .result_variable()
            .expect("DataTable expression command has a result variable");
        code.push(Instruction::Set(std::sync::Arc::new(
            crate::SetInstruction {
                target: scalar_target(self.variables.intern(result)),
                value,
                span,
            },
        )));
    }

    fn compile_data_table_column_options(
        &mut self,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if arguments.len() < 4 || !arguments.len().is_multiple_of(2) {
            self.diagnostics.push(Diagnostic::error(
                "E_DT_OPTIONS_ARGS",
                "DT_COLUMN_OPTIONS requires a table, column, and option/value pairs",
                span,
            ));
            return;
        }
        let Some(table) = self.expr(&arguments[0], span) else {
            return;
        };
        let Some(column) = self.expr(&arguments[1], span) else {
            return;
        };
        let mut defaults = Vec::new();
        for pair in arguments[2..].chunks_exact(2) {
            if !pair[0].trim().eq_ignore_ascii_case("DEFAULT") {
                self.diagnostics.push(Diagnostic::error(
                    "E_DT_OPTION",
                    format!("unknown DT_COLUMN_OPTIONS option {}", pair[0].trim()),
                    span,
                ));
                continue;
            }
            if let Some(value) = self.expr(&pair[1], span) {
                defaults.push(value);
            }
        }
        if defaults.len() == (arguments.len() - 2) / 2 {
            code.push(Instruction::DataTableColumnOptions(Box::new(
                crate::DataTableColumnOptionsInstruction {
                    table,
                    column,
                    defaults,
                    span,
                },
            )));
        }
    }
}
