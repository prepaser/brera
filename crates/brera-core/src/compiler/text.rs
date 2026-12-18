use crate::{Compiler, Diagnostic, ExprOp, Instruction, Span, TextCommand};

impl Compiler {
    pub(super) fn compile_text_command(
        &mut self,
        spec: TextCommand,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        match spec {
            TextCommand::Length { formed, unicode } => {
                let value = if argument.is_empty() {
                    Some(smallvec::smallvec![ExprOp::String(self.strings.intern(""))])
                } else if formed {
                    self.form(argument, span)
                } else {
                    self.expr(argument, span)
                };
                if let Some(value) = value {
                    code.push(Instruction::StringLength {
                        value,
                        unicode,
                        span,
                    });
                }
            }
            TextCommand::EncodeUnicode => {
                let value = if argument.is_empty() {
                    Some(smallvec::smallvec![ExprOp::String(self.strings.intern(""))])
                } else {
                    self.form(argument, span)
                };
                if let Some(value) = value {
                    code.push(Instruction::EncodeUnicode { value, span });
                }
            }
            TextCommand::HtmlTagSplit => {
                self.compile_html_tag_split(arguments, code, span);
            }
        }
    }

    fn compile_html_tag_split(
        &mut self,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if !(1..=3).contains(&arguments.len()) {
            self.diagnostics.push(Diagnostic::error(
                "E_HTML_TAGSPLIT_ARGS",
                "HTML_TAGSPLIT requires HTML and optional output and count variables",
                span,
            ));
            return;
        }
        let Some(value) = self.expr(&arguments[0], span) else {
            return;
        };
        let output = if let Some(output) = arguments.get(1).filter(|value| !value.trim().is_empty())
        {
            let Some(target) = self.target(output, span) else {
                return;
            };
            if !target.indices.is_empty() {
                self.diagnostics.push(Diagnostic::error(
                    "E_HTML_TAGSPLIT_OUTPUT",
                    "HTML_TAGSPLIT output must be a whole one-dimensional string array",
                    span,
                ));
                return;
            }
            target.variable
        } else {
            self.variables.intern_upper("RESULTS")
        };
        let count_text = arguments
            .get(2)
            .map(String::as_str)
            .filter(|count| !count.trim().is_empty())
            .unwrap_or("RESULT:0");
        let Some(count) = self.target(count_text, span) else {
            return;
        };
        code.push(Instruction::HtmlTagSplit(Box::new(
            crate::HtmlTagSplitInstruction {
                value,
                output,
                count,
                span,
            },
        )));
    }
}
