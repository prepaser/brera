use crate::{Compiler, Diagnostic, Instruction, Span, StatusOutputCommand, StatusPrint};

impl Compiler {
    pub(super) fn compile_status_output(
        &mut self,
        spec: StatusOutputCommand,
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
        let expected = usize::from(matches!(spec, StatusOutputCommand::Character(_)));
        if arguments.len() != expected {
            let message = if expected == 0 {
                format!("{command} does not accept arguments")
            } else {
                format!("{command} requires one character argument")
            };
            self.diagnostics
                .push(Diagnostic::error("E_PRINT_STATUS_ARGS", message, span));
            return;
        }
        let kind = match spec {
            StatusOutputCommand::Character(kind) | StatusOutputCommand::Global(kind) => kind,
        };
        self.intern_status_variables(kind);
        let character = if let Some(argument) = arguments.first() {
            let Some(value) = self.expr(argument, span) else {
                return;
            };
            Some(Box::new(value))
        } else {
            None
        };
        code.push(Instruction::PrintStatus {
            kind,
            character,
            span,
        });
    }

    fn intern_status_variables(&mut self, kind: StatusPrint) {
        let names: &[&str] = match kind {
            StatusPrint::Ability => &["ABL"],
            StatusPrint::Talent => &["TALENT"],
            StatusPrint::Mark => &["MARK"],
            StatusPrint::Experience => &["EXP"],
            StatusPrint::Parameter => &["PALAM", "PALAMLV"],
            StatusPrint::Item => &["ITEM"],
            StatusPrint::ShopItem => &["ITEM", "ITEMSALES", "ITEMPRICE"],
        };
        for name in names {
            self.variables.intern(name);
        }
    }
}
