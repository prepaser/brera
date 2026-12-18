use crate::{BinaryOp, Compiler, Diagnostic, ExprOp, Instruction, Span, ValueType};

impl Compiler {
    pub(super) fn compile_save_command(
        &mut self,
        spec: crate::commands::save::SaveCommand,
        command: &str,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        match spec {
            crate::commands::save::SaveCommand::Data { operation } => {
                self.compile_data_save(operation, arguments, code, span)
            }
            crate::commands::save::SaveCommand::Global { save } => {
                self.compile_global_save(save, command, argument, code, span)
            }
            crate::commands::save::SaveCommand::Character { save } => {
                self.compile_character_save(save, argument, arguments, code, span)
            }
            crate::commands::save::SaveCommand::Variable { save } => {
                self.compile_variable_save(save, argument, arguments, code, span)
            }
            crate::commands::save::SaveCommand::Game { save } => {
                self.compile_game_save(save, command, argument, code, span)
            }
            crate::commands::save::SaveCommand::SaveCount => {
                if arguments.len() != 1 || arguments[0].is_empty() {
                    self.diagnostics.push(Diagnostic::error(
                        "E_SAVENOS_ARGS",
                        "SAVENOS requires one integer variable destination",
                        span,
                    ));
                } else if let Some(target) = self.target(&arguments[0], span) {
                    code.push(Instruction::Set(std::sync::Arc::new(
                        crate::SetInstruction {
                            target,
                            value: smallvec::smallvec![ExprOp::Int(
                                self.project_config.save_data_count
                            )],
                            span,
                        },
                    )));
                }
            }
            crate::commands::save::SaveCommand::PutForm => {
                if let Some(value) = self.form(argument, span) {
                    code.push(Instruction::Update(Box::new(crate::UpdateInstruction {
                        target: super::scalar_target(self.variables.intern("SAVEDATA_TEXT")),
                        value,
                        operation: BinaryOp::Add,
                        span,
                    })));
                }
            }
        }
    }

    fn compile_data_save(
        &mut self,
        operation: crate::commands::save::DataOperation,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let required = if operation == crate::commands::save::DataOperation::Save {
            2
        } else {
            1
        };
        if arguments.len() != required || arguments.iter().any(|value| value.is_empty()) {
            let (code, message) = match operation {
                crate::commands::save::DataOperation::Save => (
                    "E_SAVEDATA_ARGS",
                    "SAVEDATA requires a slot and description",
                ),
                crate::commands::save::DataOperation::Delete => {
                    ("E_DELDATA_ARGS", "DELDATA requires one slot")
                }
                crate::commands::save::DataOperation::Load => {
                    ("E_LOADDATA_ARGS", "LOADDATA requires one slot")
                }
            };
            self.diagnostics
                .push(Diagnostic::error(code, message, span));
            return;
        }
        let Some(values) = arguments
            .iter()
            .map(|value| self.expr(value, span))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let mut values = values.into_iter();
        let slot = values.next().expect("validated save slot");
        match operation {
            crate::commands::save::DataOperation::Save => code.push(Instruction::SaveData(
                Box::new(crate::SaveDataInstruction {
                    slot,
                    description: values.next().expect("validated save description"),
                    span,
                }),
            )),
            crate::commands::save::DataOperation::Delete => {
                code.push(Instruction::DeleteData { slot, span })
            }
            crate::commands::save::DataOperation::Load => {
                code.push(Instruction::LoadData { slot, span })
            }
        }
    }

    fn compile_global_save(
        &mut self,
        save: bool,
        command: &str,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if !argument.trim().is_empty() {
            self.diagnostics.push(Diagnostic::error(
                if save {
                    "E_SAVEGLOBAL_ARGS"
                } else {
                    "E_LOADGLOBAL_ARGS"
                },
                format!("{command} does not accept arguments"),
                span,
            ));
            return;
        }
        code.push(if save {
            Instruction::SaveGlobal { span }
        } else {
            Instruction::LoadGlobal { span }
        });
    }

    fn compile_character_save(
        &mut self,
        save: bool,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if !save {
            if argument.trim().is_empty() || arguments.len() != 1 {
                self.diagnostics.push(Diagnostic::error(
                    "E_LOADCHARA_ARGS",
                    "LOADCHARA requires one filename",
                    span,
                ));
                return;
            }
            if let Some(name) = self.expr(&arguments[0], span) {
                code.push(Instruction::LoadChara { name, span });
            }
            return;
        }
        if arguments.len() < 3 {
            self.diagnostics.push(Diagnostic::error(
                "E_SAVECHARA_ARGS",
                "SAVECHARA requires a filename, description, and character slot",
                span,
            ));
            return;
        }
        let Some(values) = arguments
            .iter()
            .map(|value| self.expr(value, span))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let mut values = values.into_iter();
        code.push(Instruction::SaveChara(Box::new(
            crate::SaveCharaInstruction {
                name: values.next().expect("validated character save name"),
                description: values.next().expect("validated character save description"),
                characters: values.collect(),
                span,
            },
        )));
    }

    fn compile_variable_save(
        &mut self,
        save: bool,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if !save {
            if argument.trim().is_empty() || arguments.len() != 1 {
                self.diagnostics.push(Diagnostic::error(
                    "E_LOADVAR_ARGS",
                    "LOADVAR requires one filename",
                    span,
                ));
                return;
            }
            if let Some(filename) = self.expr(&arguments[0], span) {
                code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
                    code: "E_EMUEE_NOT_IMPLEMENTED".into(),
                    message: "LOADVAR is registered but not implemented by EmuEE".into(),
                    checks: vec![(filename, ValueType::String)],
                    span,
                })));
            }
            return;
        }
        if arguments.len() < 3 {
            self.diagnostics.push(Diagnostic::error(
                "E_SAVEVAR_ARGS",
                "SAVEVAR requires a filename, description, and variable",
                span,
            ));
            return;
        }
        let Some(expressions) = arguments[..2]
            .iter()
            .map(|argument| self.expr(argument, span))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let mut variables = Vec::with_capacity(arguments.len() - 2);
        for argument in &arguments[2..] {
            let Some(variable) = self.savevar_variable(argument, span) else {
                continue;
            };
            if variables.contains(&variable) {
                self.diagnostics.push(Diagnostic::error(
                    "E_SAVEVAR_DUPLICATE",
                    "SAVEVAR cannot save the same variable more than once",
                    span,
                ));
            } else {
                variables.push(variable);
            }
        }
        if variables.len() != arguments.len() - 2 {
            return;
        }
        code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
            code: "E_EMUEE_NOT_IMPLEMENTED".into(),
            message: "SAVEVAR is registered but not implemented by EmuEE".into(),
            checks: expressions
                .into_iter()
                .map(|expression| (expression, ValueType::String))
                .collect(),
            span,
        })));
    }

    fn compile_game_save(
        &mut self,
        save: bool,
        command: &str,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        if !argument.trim().is_empty() {
            self.diagnostics.push(Diagnostic::error(
                "E_SAVEGAME_ARGS",
                format!("{command} does not accept arguments"),
                span,
            ));
            return;
        }
        if save {
            self.variables.intern("SAVEDATA_TEXT");
        }
        code.push(Instruction::SaveGame { save, span });
    }
}
