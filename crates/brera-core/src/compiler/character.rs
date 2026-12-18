use crate::{Compiler, Diagnostic, Instruction, Span};

impl Compiler {
    pub(super) fn compile_character_command(
        &mut self,
        spec: crate::commands::character::CharacterCommand,
        command: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let arguments: &[String] = if arguments == [""] && spec.accepts(0) {
            &[]
        } else {
            arguments
        };
        if !spec.accepts(arguments.len()) || arguments.iter().any(|value| value.is_empty()) {
            self.diagnose_character_arity(spec, command, span);
            return;
        }
        match spec {
            crate::commands::character::CharacterCommand::Add { default, special } => {
                let Some(values) = arguments
                    .iter()
                    .map(|value| self.expr(value, span))
                    .collect::<Option<Vec<_>>>()
                else {
                    return;
                };
                code.push(Instruction::AddCharacters {
                    values,
                    default,
                    special,
                    span,
                });
            }
            crate::commands::character::CharacterCommand::Operation { operation, .. } => {
                let Some(values) = arguments
                    .iter()
                    .map(|value| self.expr(value, span))
                    .collect::<Option<Vec<_>>>()
                else {
                    return;
                };
                code.push(Instruction::CharacterOperation {
                    operation,
                    values,
                    span,
                });
            }
            crate::commands::character::CharacterCommand::Pickup => {
                let Some(values) = arguments
                    .iter()
                    .map(|value| self.expr(value, span))
                    .collect::<Option<Vec<_>>>()
                else {
                    return;
                };
                let allow_negative = values
                    .iter()
                    .map(|value| {
                        let variable = match value.as_slice() {
                            [crate::ExprOp::Load(variable)] => Some(*variable),
                            [crate::ExprOp::LoadIndexed(indexed)] => Some(indexed.variable),
                            _ => None,
                        };
                        matches!(
                            variable.and_then(|id| self.variables.get(id)),
                            Some("MASTER" | "ASSI" | "TARGET")
                        )
                    })
                    .collect();
                code.push(Instruction::PickupCharacters(Box::new(
                    crate::PickupCharactersInstruction {
                        values,
                        allow_negative,
                        span,
                    },
                )));
            }
            crate::commands::character::CharacterCommand::ResetStain => {
                if let Some(character) = self.expr(&arguments[0], span) {
                    code.push(Instruction::ResetStain { character, span });
                }
            }
            crate::commands::character::CharacterCommand::Sort => {
                self.compile_character_sort(arguments, code, span)
            }
        }
    }

    fn compile_character_sort(
        &mut self,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let options = arguments
            .iter()
            .map(|value| self.variable_name_key(value))
            .collect::<Vec<_>>();
        let (key, descending) = match arguments {
            [] => ("NO:0", false),
            [_] if options[0] == "FORWARD" => ("NO:0", false),
            [_] if options[0] == "BACK" => ("NO:0", true),
            [key] => (key.as_str(), false),
            [key, _] if options[1] == "FORWARD" => (key.as_str(), false),
            [key, _] if options[1] == "BACK" => (key.as_str(), true),
            _ => {
                self.diagnostics.push(Diagnostic::error(
                    "E_SORTCHARA_ORDER",
                    "SORTCHARA order must be FORWARD or BACK",
                    span,
                ));
                return;
            }
        };
        if let Some(key) = self.target(key, span) {
            code.push(Instruction::SortCharacters {
                key: Box::new(key),
                descending,
                span,
            });
        }
    }

    fn diagnose_character_arity(
        &mut self,
        spec: crate::commands::character::CharacterCommand,
        command: &str,
        span: Span,
    ) {
        let (code, message) = match spec {
            crate::commands::character::CharacterCommand::Add { default: true, .. } => (
                "E_ADDDEFCHARA_ARGS",
                "ADDDEFCHARA takes no arguments".into(),
            ),
            crate::commands::character::CharacterCommand::Add { special: true, .. } => (
                "E_ADDSPCHARA_ARGS",
                "ADDSPCHARA requires at least one CSV number".into(),
            ),
            crate::commands::character::CharacterCommand::Add { .. } => (
                "E_ADDCHARA_ARGS",
                "ADDCHARA requires at least one CSV number".into(),
            ),
            crate::commands::character::CharacterCommand::Pickup => (
                "E_PICKUPCHARA_ARGS",
                "PICKUPCHARA requires one or more character slots".into(),
            ),
            crate::commands::character::CharacterCommand::Sort => (
                "E_SORTCHARA_ARGS",
                "SORTCHARA accepts a character variable and optional FORWARD or BACK".into(),
            ),
            crate::commands::character::CharacterCommand::ResetStain => (
                "E_RESET_STAIN_ARGS",
                "RESET_STAIN requires one character slot".into(),
            ),
            crate::commands::character::CharacterCommand::Operation {
                minimum: 0,
                maximum: Some(0),
                ..
            } => ("E_CHARACTER_ARGS", format!("{command} takes no arguments")),
            crate::commands::character::CharacterCommand::Operation { .. } => (
                "E_CHARACTER_ARGS",
                format!("{command} received an invalid number of arguments"),
            ),
        };
        self.diagnostics
            .push(Diagnostic::error(code, message, span));
    }
}
