use crate::{ArrayCommand, Compiler, Diagnostic, Instruction, Span};

impl Compiler {
    pub(super) fn compile_array_command(
        &mut self,
        spec: ArrayCommand,
        command: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let trailing_separator = arguments.last().is_some_and(|value| value.is_empty());
        let arguments = if trailing_separator {
            &arguments[..arguments.len() - 1]
        } else {
            arguments
        };
        if trailing_separator {
            self.record_compile_approximation(
                command,
                "translator-trailing-expression-separator",
                span,
            );
            self.diagnostics.push(Diagnostic::warning(
                "W_COMPAT_TRAILING_EXPRESSION_SEPARATOR",
                "discarded a trailing array-command separator",
                span,
            ));
        }
        if !spec.accepts(arguments.len()) {
            let (error, message) = match spec {
                ArrayCommand::Split => (
                    "E_SPLIT_ARGS",
                    "SPLIT requires value, separator, target, and optional count target".into(),
                ),
                ArrayCommand::Swap => ("E_SWAP_ARGS", "SWAP requires two variable targets".into()),
                ArrayCommand::Copy => (
                    "E_ARRAYCOPY_ARGS",
                    "ARRAYCOPY requires source and destination variable names".into(),
                ),
                ArrayCommand::Remove => (
                    "E_ARRAYREMOVE_ARGS",
                    "ARRAYREMOVE requires variable, start, and count".into(),
                ),
                ArrayCommand::Sort => (
                    "E_ARRAYSORT_ARGS",
                    "ARRAYSORT requires variable and up to three options".into(),
                ),
                ArrayCommand::Shift => (
                    "E_ARRAYSHIFT_ARGS",
                    "ARRAYSHIFT requires variable, shift, fill, and optional range".into(),
                ),
                ArrayCommand::Bit(_) => (
                    "E_BIT_ARGS",
                    format!("{command} requires a variable and one or more bit indices"),
                ),
            };
            self.diagnostics
                .push(Diagnostic::error(error, message, span));
            return;
        }
        match spec {
            ArrayCommand::Split => self.compile_split(arguments, code, span),
            ArrayCommand::Swap => self.compile_swap(arguments, code, span),
            ArrayCommand::Copy => self.compile_array_copy(arguments, code, span),
            ArrayCommand::Remove => self.compile_array_remove(arguments, code, span),
            ArrayCommand::Sort => self.compile_array_sort(arguments, code, span),
            ArrayCommand::Shift => self.compile_array_shift(arguments, code, span),
            ArrayCommand::Bit(operation) => {
                self.compile_bit_update(operation, arguments, code, span)
            }
        }
    }

    fn compile_split(&mut self, arguments: &[String], code: &mut super::CodeBuffer, span: Span) {
        let Some(value) = self.expr(&arguments[0], span) else {
            return;
        };
        let Some(separator) = self.expr(&arguments[1], span) else {
            return;
        };
        let Some(mut target) = self.target(&arguments[2], span) else {
            return;
        };
        target.indices.clear();
        let count = arguments.get(3).map(String::as_str).unwrap_or("RESULT:0");
        let Some(count) = self.target(count, span) else {
            return;
        };
        code.push(Instruction::Split(Box::new(crate::SplitInstruction {
            value,
            separator,
            target,
            count,
            span,
        })));
    }

    fn compile_swap(&mut self, arguments: &[String], code: &mut super::CodeBuffer, span: Span) {
        let left = self.target(&arguments[0], span);
        let right = self.target(&arguments[1], span);
        if let (Some(left), Some(right)) = (left, right) {
            code.push(Instruction::Swap(Box::new(crate::SwapInstruction {
                left,
                right,
                span,
            })));
        }
    }

    fn compile_array_copy(
        &mut self,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let source = self.expr(&arguments[0], span);
        let destination = self.expr(&arguments[1], span);
        if let (Some(source), Some(destination)) = (source, destination) {
            code.push(Instruction::ArrayCopy(Box::new(
                crate::ArrayCopyInstruction {
                    source,
                    destination,
                    span,
                },
            )));
        }
    }

    fn compile_array_remove(
        &mut self,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let target = self.target(&arguments[0], span);
        if let (Some(target), Some(start), Some(count)) = (
            target,
            self.expr(&arguments[1], span),
            self.expr(&arguments[2], span),
        ) {
            code.push(Instruction::ArrayRemove(Box::new(
                crate::ArrayRemoveInstruction {
                    target,
                    start,
                    count,
                    span,
                },
            )));
        }
    }

    fn compile_array_sort(
        &mut self,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let target = self.target(&arguments[0], span);
        let order = arguments.get(1).map_or("FORWARD", |value| value.trim());
        let quoted = order.starts_with('"') && order.ends_with('"') && order.len() >= 2;
        let order = if quoted {
            "FORWARD".into()
        } else {
            self.variable_name_key(order)
        };
        let descending = order == "BACK";
        if !order.is_empty() && order != "FORWARD" && !descending {
            self.diagnostics.push(Diagnostic::error(
                "E_ARRAYSORT_ORDER",
                "ARRAYSORT order must be FORWARD or BACK",
                span,
            ));
            return;
        }
        if let Some(target) = target {
            code.push(Instruction::ArraySort(Box::new(
                crate::ArraySortInstruction {
                    target,
                    descending,
                    start: (!quoted)
                        .then(|| self.optional_expr(arguments.get(2), span))
                        .flatten(),
                    count: (!quoted)
                        .then(|| self.optional_expr(arguments.get(3), span))
                        .flatten(),
                    span,
                },
            )));
        }
    }

    fn compile_array_shift(
        &mut self,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let target = self.target(&arguments[0], span);
        if let (Some(target), Some(shift), Some(fill)) = (
            target,
            self.expr(&arguments[1], span),
            self.expr(&arguments[2], span),
        ) {
            code.push(Instruction::ArrayShift(Box::new(
                crate::ArrayShiftInstruction {
                    target,
                    shift,
                    fill,
                    start: self.optional_expr(arguments.get(3), span),
                    count: self.optional_expr(arguments.get(4), span),
                    span,
                },
            )));
        }
    }

    fn compile_bit_update(
        &mut self,
        operation: crate::BitOperation,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let Some(target) = self.target(&arguments[0], span) else {
            return;
        };
        let Some(bits) = arguments[1..]
            .iter()
            .map(|value| self.expr(value, span))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        code.push(Instruction::BitUpdate(Box::new(
            crate::BitUpdateInstruction {
                target,
                bits,
                operation,
                span,
            },
        )));
    }

    fn optional_expr(&mut self, argument: Option<&String>, span: Span) -> Option<crate::ExprCode> {
        argument
            .filter(|value| !value.trim().is_empty())
            .and_then(|value| self.expr(value, span))
    }
}
