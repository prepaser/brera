use crate::{Compiler, Diagnostic, Instruction, ReferenceCommand, ReferenceSource, Span};

impl Compiler {
    pub(super) fn compile_reference_command(
        &mut self,
        spec: ReferenceCommand,
        command: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if arguments.len() != 2 {
            self.diagnostics.push(Diagnostic::error(
                "E_REFERENCE_ARGS",
                format!("{command} requires a reference alias and source"),
                span,
            ));
            return;
        }
        let target = match self.target(&arguments[0], span) {
            Some(target) if target.indices.is_empty() => target.variable,
            Some(_) => {
                self.diagnostics.push(Diagnostic::error(
                    "E_REFERENCE_TARGET",
                    "reference destination must be an unindexed alias",
                    span,
                ));
                return;
            }
            None => return,
        };
        let source = match spec {
            ReferenceCommand::Direct => match self.target(&arguments[1], span) {
                Some(source) if source.indices.is_empty() => {
                    Some(ReferenceSource::Variable(source.variable))
                }
                Some(_) => {
                    self.diagnostics.push(Diagnostic::error(
                        "E_REFERENCE_SOURCE",
                        "REF source must be an unindexed variable",
                        span,
                    ));
                    None
                }
                None => None,
            },
            ReferenceCommand::ByName => self.expr(&arguments[1], span).map(ReferenceSource::Name),
        };
        if let Some(source) = source {
            code.push(Instruction::BindReference {
                target,
                source: Box::new(source),
                span,
            });
        }
    }
}
