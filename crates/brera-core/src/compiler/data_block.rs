use crate::{Compiler, Diagnostic, ExprCode, ExprOp, Instruction, Span};

#[derive(Clone, Copy)]
pub(super) enum DataBlockOwner {
    Print,
    String,
}

impl DataBlockOwner {
    fn end_list_error(self) -> &'static str {
        match self {
            Self::Print => "E_PRINTDATA_ENDLIST",
            Self::String => "E_STRDATA_ENDLIST",
        }
    }

    fn body_error(self) -> &'static str {
        match self {
            Self::Print => "E_PRINTDATA_BODY",
            Self::String => "E_STRDATA_BODY",
        }
    }

    fn unclosed_error(self) -> &'static str {
        match self {
            Self::Print => "E_PRINTDATA_UNCLOSED",
            Self::String => "E_STRDATA_UNCLOSED",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Print => "PRINTDATA",
            Self::String => "STRDATA",
        }
    }
}

pub(super) struct CompiledDataBlock {
    pub(super) choices: Vec<Vec<ExprCode>>,
    pub(super) end: Option<usize>,
}

impl Compiler {
    pub(super) fn compile_string_data(
        &mut self,
        lines: &[crate::hir::HirLine],
        start: usize,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) -> Result<Option<usize>, ()> {
        let target = self
            .target(
                if argument.trim().is_empty() {
                    "RESULTS:0"
                } else {
                    argument
                },
                span,
            )
            .ok_or(())?;
        let block = self.compile_data_block(lines, start, DataBlockOwner::String);
        if block.end.is_none() {
            self.diagnose_unclosed_data_block(DataBlockOwner::String, span);
        }
        code.push(Instruction::StringData(Box::new(
            crate::StringDataInstruction {
                target,
                choices: block.choices,
                span,
            },
        )));
        Ok(block.end)
    }

    pub(super) fn compile_data_block(
        &mut self,
        lines: &[crate::hir::HirLine],
        start: usize,
        owner: DataBlockOwner,
    ) -> CompiledDataBlock {
        let mut choices = Vec::<Vec<ExprCode>>::new();
        let mut list = None::<Vec<ExprCode>>;
        for (offset, line) in lines[start..].iter().enumerate() {
            let argument = line.argument.as_str();
            self.record_builtin(line.builtin);
            match line.command_kind {
                crate::hir::HirCommand::DataBlock(
                    crate::commands::data_block::DataBlockCommand::Literal
                    | crate::commands::data_block::DataBlockCommand::Form,
                ) => {
                    let value = if matches!(
                        line.command_kind,
                        crate::hir::HirCommand::DataBlock(
                            crate::commands::data_block::DataBlockCommand::Literal
                        )
                    ) {
                        Some(smallvec::smallvec![ExprOp::String(
                            self.strings.intern(argument)
                        )])
                    } else {
                        self.form(argument, line.span)
                    };
                    if let Some(value) = value {
                        if let Some(list) = &mut list {
                            list.push(value);
                        } else {
                            choices.push(vec![value]);
                        }
                    }
                }
                crate::hir::HirCommand::DataBlock(
                    crate::commands::data_block::DataBlockCommand::ListStart,
                ) if list.is_none() => {
                    list = Some(Vec::new());
                }
                crate::hir::HirCommand::DataBlock(
                    crate::commands::data_block::DataBlockCommand::ListEnd,
                ) => {
                    if let Some(list) = list.take() {
                        choices.push(list);
                    } else {
                        self.diagnostics.push(Diagnostic::error(
                            owner.end_list_error(),
                            "ENDLIST without DATALIST",
                            line.span,
                        ));
                    }
                }
                crate::hir::HirCommand::DataBlock(
                    crate::commands::data_block::DataBlockCommand::BlockEnd,
                ) => {
                    if let Some(list) = list.take() {
                        self.diagnostics.push(Diagnostic::error(
                            "E_DATALIST_UNCLOSED",
                            "DATALIST must be closed before ENDDATA",
                            line.span,
                        ));
                        choices.push(list);
                    }
                    return CompiledDataBlock {
                        choices,
                        end: Some(start + offset + 1),
                    };
                }
                _ => self.diagnostics.push(Diagnostic::error(
                    owner.body_error(),
                    format!("{} is not valid inside {}", line.command, owner.name()),
                    line.span,
                )),
            }
        }
        CompiledDataBlock { choices, end: None }
    }

    pub(super) fn diagnose_unclosed_data_block(
        &mut self,
        owner: DataBlockOwner,
        span: crate::Span,
    ) {
        self.diagnostics.push(Diagnostic::error(
            owner.unclosed_error(),
            format!("{} block is not closed", owner.name()),
            span,
        ));
    }
}
