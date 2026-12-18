#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VariableCommand {
    Times,
    Set { character: bool },
    Size,
    Dynamic { value_type: crate::ValueType },
}

pub(crate) fn parse(command: &str) -> Option<VariableCommand> {
    Some(match command {
        "TIMES" => VariableCommand::Times,
        "VARSET" => VariableCommand::Set { character: false },
        "CVARSET" => VariableCommand::Set { character: true },
        "VARSIZE" => VariableCommand::Size,
        "VARI" => VariableCommand::Dynamic {
            value_type: crate::ValueType::Integer,
        },
        "VARS" => VariableCommand::Dynamic {
            value_type: crate::ValueType::String,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::VariableCommand;

    #[test]
    fn classifies_variable_commands() {
        assert_eq!(super::parse("TIMES"), Some(VariableCommand::Times));
        assert_eq!(
            super::parse("CVARSET"),
            Some(VariableCommand::Set { character: true })
        );
        assert_eq!(
            super::parse("VARS"),
            Some(VariableCommand::Dynamic {
                value_type: crate::ValueType::String,
            })
        );
        assert!(super::parse("VARUNKNOWN").is_none());
    }
}
