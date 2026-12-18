use crate::{Compiler, Diagnostic, ExprOp, Instruction, Span, commands::input::InputSpec};

impl Compiler {
    pub(super) fn compile_input_command(
        &mut self,
        spec: InputSpec,
        command: &str,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let form_arguments = matches!(spec, InputSpec::Input { string: true, .. }).then(|| {
            crate::argument::split_form_first(argument)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
        let arguments = if argument.trim().is_empty() {
            &[][..]
        } else {
            form_arguments.as_deref().unwrap_or(arguments)
        };
        match spec {
            InputSpec::Input {
                string,
                one,
                buttons_only,
            } => {
                if arguments.len() > 3 {
                    self.diagnostics.push(Diagnostic::error(
                        "E_INPUT_ARGS",
                        format!("{command} accepts at most 3 arguments"),
                        span,
                    ));
                    return;
                }
                let no_arguments = arguments.is_empty();
                let mut values = Vec::with_capacity(arguments.len());
                for (index, argument) in arguments.iter().enumerate() {
                    let value = if string && index == 0 {
                        self.input_string_default(argument, span)
                    } else {
                        self.expr(argument, span)
                    };
                    let Some(value) = value else {
                        values.clear();
                        break;
                    };
                    values.push(value);
                }
                if no_arguments || !values.is_empty() {
                    code.push(Instruction::Input {
                        string,
                        one,
                        buttons_only,
                        arguments: values,
                        span,
                    });
                }
            }
            InputSpec::InputAny => {
                if argument.trim().is_empty() {
                    code.push(Instruction::InputAny { span });
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_INPUTANY_ARGS",
                        "INPUTANY does not accept arguments",
                        span,
                    ));
                }
            }
            InputSpec::Primitive => {
                if arguments.len() > 1 {
                    self.diagnostics.push(Diagnostic::error(
                        "E_INPUTMOUSEKEY_ARGS",
                        "INPUTMOUSEKEY accepts at most one argument",
                        span,
                    ));
                    return;
                }
                let timeout = arguments
                    .first()
                    .and_then(|argument| self.expr(argument, span))
                    .unwrap_or_else(|| smallvec::smallvec![ExprOp::Int(0)]);
                code.push(Instruction::PrimitiveInput { timeout, span });
            }
            InputSpec::TimedInput { string, one } => {
                if !(2..=6).contains(&arguments.len()) {
                    self.diagnostics.push(Diagnostic::error(
                        "E_TINPUT_ARGS",
                        format!("{command} requires between 2 and 6 arguments"),
                        span,
                    ));
                    return;
                }
                let mut values = Vec::with_capacity(arguments.len());
                for (index, argument) in arguments.iter().enumerate() {
                    let value = if string && index == 1 {
                        self.input_string_default(argument, span)
                    } else {
                        self.expr(argument, span)
                    };
                    let Some(value) = value else {
                        values.clear();
                        break;
                    };
                    values.push(value);
                }
                if !values.is_empty() {
                    code.push(Instruction::TimedInput {
                        string,
                        one,
                        arguments: values,
                        span,
                    });
                }
            }
            InputSpec::Wait { any_key, force } => {
                if !argument.trim().is_empty() {
                    self.diagnostics.push(Diagnostic::warning(
                        "W_IGNORED_ARGUMENT",
                        format!("{command} ignores its arguments"),
                        span,
                    ));
                }
                code.push(Instruction::Wait {
                    any_key,
                    force,
                    span,
                });
            }
            InputSpec::TimedWait => {
                if arguments.len() != 2 {
                    self.diagnostics.push(Diagnostic::error(
                        "E_TWAIT_ARGS",
                        "TWAIT requires timeout and forceWait",
                        span,
                    ));
                } else if let (Some(timeout), Some(force)) = (
                    self.expr(&arguments[0], span),
                    self.expr(&arguments[1], span),
                ) {
                    code.push(Instruction::TimedWait(Box::new(
                        crate::TimedWaitInstruction {
                            timeout,
                            force,
                            span,
                        },
                    )));
                }
            }
        }
    }

    fn input_string_default(&mut self, argument: &str, span: Span) -> Option<crate::ExprCode> {
        if argument.trim_start().starts_with('"') {
            self.expr(argument, span)
        } else {
            self.form(argument, span)
        }
    }
}
