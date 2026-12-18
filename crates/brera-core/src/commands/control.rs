#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ControlCommand {
    Break,
    Case,
    CaseElse,
    Continue,
    Do,
    Else,
    ElseIf,
    EndIf,
    EndSelect,
    For,
    If,
    Loop,
    Next,
    Rend,
    Repeat,
    SelectCase,
    Sif,
    Wend,
    While,
}

impl ControlCommand {
    pub(crate) const fn ignores_arguments(self) -> bool {
        matches!(
            self,
            Self::Break
                | Self::CaseElse
                | Self::Continue
                | Self::Do
                | Self::Else
                | Self::EndIf
                | Self::EndSelect
                | Self::Next
                | Self::Rend
                | Self::Wend
        )
    }
}

pub(crate) fn parse(command: &str) -> Option<ControlCommand> {
    Some(match command {
        "BREAK" => ControlCommand::Break,
        "CASE" => ControlCommand::Case,
        "CASEELSE" => ControlCommand::CaseElse,
        "CONTINUE" => ControlCommand::Continue,
        "DO" => ControlCommand::Do,
        "ELSE" => ControlCommand::Else,
        "ELSEIF" => ControlCommand::ElseIf,
        "ENDIF" => ControlCommand::EndIf,
        "ENDSELECT" => ControlCommand::EndSelect,
        "FOR" => ControlCommand::For,
        "IF" => ControlCommand::If,
        "LOOP" => ControlCommand::Loop,
        "NEXT" => ControlCommand::Next,
        "REND" => ControlCommand::Rend,
        "REPEAT" => ControlCommand::Repeat,
        "SELECTCASE" => ControlCommand::SelectCase,
        "SIF" => ControlCommand::Sif,
        "WEND" => ControlCommand::Wend,
        "WHILE" => ControlCommand::While,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::ControlCommand;

    #[test]
    fn classifies_structural_commands() {
        assert_eq!(super::parse("IF"), Some(ControlCommand::If));
        assert_eq!(super::parse("ENDSELECT"), Some(ControlCommand::EndSelect));
        assert_eq!(super::parse("CONTINUE"), Some(ControlCommand::Continue));
        assert!(super::parse("IF_UNKNOWN").is_none());
    }
}
