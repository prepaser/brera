use crate::{
    Compiler, Diagnostic, ExprOp, Instruction, MixedExpression, OutputCommand, PrintShape, Span,
    ValueType, builtin_id,
};

use super::mixed_argument;

impl Compiler {
    pub(super) fn compile_output_command(
        &mut self,
        spec: OutputCommand,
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
            let (error, message) = match spec {
                OutputCommand::Bar { .. } => {
                    ("E_BAR_ARGS", "BAR requires value, maximum, and length")
                }
                OutputCommand::Button { .. } => (
                    "E_PRINTBUTTON_ARGS",
                    "PRINTBUTTON requires label and input value",
                ),
                OutputCommand::Html => (
                    "E_HTML_PRINT_ARGS",
                    "HTML_PRINT requires HTML and an optional print-buffer flag",
                ),
                OutputCommand::HtmlIsland => (
                    "E_HTML_PRINT_ISLAND_ARGS",
                    "HTML_PRINT_ISLAND requires one HTML string",
                ),
                OutputCommand::ClearHtmlIsland => (
                    "E_HTML_PRINT_ISLAND_CLEAR_ARGS",
                    "HTML_PRINT_ISLAND_CLEAR does not accept arguments",
                ),
                OutputCommand::Image => (
                    "E_PRINT_IMG_ARGS",
                    "PRINT_IMG requires one to six arguments",
                ),
                OutputCommand::PrintCPerLine => (
                    "E_PRINTCPERLINE_ARGS",
                    "PRINTCPERLINE accepts at most one variable target",
                ),
                OutputCommand::Shape(PrintShape::Rectangle) => (
                    "E_PRINT_RECT_ARGS",
                    "PRINT_RECT requires one or four arguments",
                ),
                OutputCommand::Shape(PrintShape::Space) => {
                    ("E_PRINT_SPACE_ARGS", "PRINT_SPACE requires one argument")
                }
            };
            self.diagnostics
                .push(Diagnostic::error(error, message, span));
            return;
        }
        match spec {
            OutputCommand::Bar { newline } => {
                let arguments = arguments
                    .iter()
                    .filter_map(|value| self.expr(value, span))
                    .collect::<Vec<_>>();
                if arguments.len() == 3 {
                    code.push(Instruction::Print {
                        value: smallvec::smallvec![ExprOp::Builtin(Box::new(crate::BuiltinExpr {
                            builtin: builtin_id::BARSTR,
                            arguments,
                        }))],
                        value_type: Some(ValueType::String),
                        plain: false,
                        newline,
                        column: None,
                        kana: false,
                        default_color: false,
                        span,
                    });
                }
            }
            OutputCommand::Button { column } => {
                let label = self.expr(&arguments[0], span);
                let value = self.expr(&arguments[1], span);
                if let (Some(label), Some(value)) = (label, value) {
                    code.push(Instruction::PrintButton(Box::new(
                        crate::PrintButtonInstruction {
                            label,
                            value,
                            column,
                            span,
                        },
                    )));
                }
            }
            OutputCommand::Html => self.compile_html_print(argument, arguments, code, span),
            OutputCommand::HtmlIsland => {
                if let Some(value) = self.expr(&arguments[0], span) {
                    code.push(Instruction::HtmlPrintIsland { value, span });
                }
            }
            OutputCommand::ClearHtmlIsland => {
                code.push(Instruction::HtmlPrintIslandClear { span });
            }
            OutputCommand::Image => self.compile_print_image(arguments, code, span),
            OutputCommand::PrintCPerLine => {
                let destination = arguments.first().map_or("RESULT", String::as_str);
                if let Some(target) = self.target(destination, span) {
                    code.push(Instruction::Set(std::sync::Arc::new(
                        crate::SetInstruction {
                            target,
                            value: smallvec::smallvec![ExprOp::Builtin(Box::new(
                                crate::BuiltinExpr {
                                    builtin: builtin_id::PRINTCPERLINE,
                                    arguments: Vec::new(),
                                }
                            ))],
                            span,
                        },
                    )));
                }
            }
            OutputCommand::Shape(kind) => self.compile_print_shape(kind, arguments, code, span),
        }
    }

    fn compile_html_print(
        &mut self,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let (value, buffer) = if let Some((literal, tail)) = crate::comma_literal_argument(argument)
        {
            let value = smallvec::smallvec![ExprOp::String(self.strings.intern(&literal))];
            let buffer = (!tail.trim().is_empty()).then(|| tail.trim());
            (Some(value), buffer)
        } else {
            let value = self.expr(&arguments[0], span);
            (value, arguments.get(1).map(String::as_str))
        };
        let Some(value) = value else {
            return;
        };
        let to_buffer = if let Some(argument) = buffer {
            let Some(value) = self.expr(argument, span) else {
                return;
            };
            Some(value)
        } else {
            None
        };
        code.push(Instruction::HtmlPrint(Box::new(
            crate::HtmlPrintInstruction {
                value,
                to_buffer,
                span,
            },
        )));
    }

    fn compile_print_image(
        &mut self,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let mut values = Vec::with_capacity(arguments.len());
        let mut pixels = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let (argument, is_pixels) = mixed_argument(argument);
            let Some(value) = self.expr(argument, span) else {
                return;
            };
            values.push(value);
            pixels.push(is_pixels);
        }
        code.push(Instruction::PrintImage(Box::new(
            crate::PrintImageInstruction {
                values,
                pixels,
                span,
            },
        )));
    }

    fn compile_print_shape(
        &mut self,
        kind: PrintShape,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let (argument, pixels) = mixed_argument(argument);
            let Some(value) = self.expr(argument, span) else {
                return;
            };
            values.push(MixedExpression { value, pixels });
        }
        code.push(Instruction::PrintShape { kind, values, span });
    }
}
