use crate::{Compiler, Diagnostic, ExprCode, Instruction, Span, ValueType};

impl Compiler {
    pub(super) fn compile_function_return(
        &mut self,
        kind: crate::commands::flow::ReturnKind,
        return_type: Option<ValueType>,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) -> bool {
        match kind {
            crate::commands::flow::ReturnKind::Procedure => {
                if return_type.is_some() {
                    self.diagnostics.push(Diagnostic::error(
                        "E_RETURN_KIND",
                        "expression functions must use RETURNF",
                        span,
                    ));
                    return false;
                }
                let end = arguments.len().saturating_sub(usize::from(
                    arguments.last().is_some_and(|argument| argument.is_empty()),
                ));
                if arguments[..end].iter().any(String::is_empty) {
                    self.diagnostics.push(Diagnostic::error(
                        "E_RETURN_ARGS",
                        "RETURN arguments cannot be empty except for a trailing comma",
                        span,
                    ));
                    return false;
                }
                let values: Vec<ExprCode> = arguments
                    .iter()
                    .filter(|argument| !argument.is_empty())
                    .filter_map(|argument| self.expr(argument, span))
                    .collect();
                code.push(Instruction::Return {
                    values: values.into(),
                    function_value: false,
                    span,
                });
            }
            crate::commands::flow::ReturnKind::Function => {
                if return_type.is_none() {
                    self.diagnostics.push(Diagnostic::error(
                        "E_RETURNF_KIND",
                        "RETURNF requires #FUNCTION or #FUNCTIONS",
                        span,
                    ));
                    return false;
                }
                let values = if argument.trim().is_empty() {
                    Vec::new()
                } else {
                    self.expr(argument, span).into_iter().collect()
                };
                code.push(Instruction::Return {
                    values: values.into(),
                    function_value: true,
                    span,
                });
            }
            crate::commands::flow::ReturnKind::Form => {
                if return_type.is_some() {
                    self.diagnostics.push(Diagnostic::error(
                        "E_RETURNFORM_KIND",
                        "expression functions cannot use RETURNFORM",
                        span,
                    ));
                    return false;
                }
                if let Some(value) = self.form(argument, span) {
                    code.push(Instruction::ReturnForm { value, span });
                }
            }
        }
        true
    }
}
