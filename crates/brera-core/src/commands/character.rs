#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CharacterCommand {
    Add {
        default: bool,
        special: bool,
    },
    Operation {
        operation: crate::CharacterOperation,
        minimum: usize,
        maximum: Option<usize>,
    },
    Pickup,
    ResetStain,
    Sort,
}

impl CharacterCommand {
    pub const fn accepts(self, count: usize) -> bool {
        match self {
            Self::Add { default: true, .. } => count == 0,
            Self::Add { default: false, .. } | Self::Pickup => count > 0,
            Self::ResetStain => count == 1,
            Self::Operation {
                minimum, maximum, ..
            } => {
                count >= minimum
                    && match maximum {
                        Some(maximum) => count <= maximum,
                        None => true,
                    }
            }
            Self::Sort => count <= 2,
        }
    }
}

pub(crate) fn parse(command: &str) -> Option<CharacterCommand> {
    Some(match command {
        "ADDCHARA" => CharacterCommand::Add {
            default: false,
            special: false,
        },
        "ADDSPCHARA" => CharacterCommand::Add {
            default: false,
            special: true,
        },
        "ADDDEFCHARA" => CharacterCommand::Add {
            default: true,
            special: false,
        },
        "ADDVOIDCHARA" => CharacterCommand::Operation {
            operation: crate::CharacterOperation::AddVoid,
            minimum: 0,
            maximum: Some(0),
        },
        "ADDCOPYCHARA" => CharacterCommand::Operation {
            operation: crate::CharacterOperation::AddCopy,
            minimum: 1,
            maximum: None,
        },
        "COPYCHARA" => CharacterCommand::Operation {
            operation: crate::CharacterOperation::Copy,
            minimum: 2,
            maximum: Some(2),
        },
        "DELCHARA" => CharacterCommand::Operation {
            operation: crate::CharacterOperation::Delete,
            minimum: 1,
            maximum: None,
        },
        "DELALLCHARA" => CharacterCommand::Operation {
            operation: crate::CharacterOperation::DeleteAll,
            minimum: 0,
            maximum: Some(0),
        },
        "SWAPCHARA" => CharacterCommand::Operation {
            operation: crate::CharacterOperation::Swap,
            minimum: 2,
            maximum: Some(2),
        },
        "PICKUPCHARA" => CharacterCommand::Pickup,
        "RESET_STAIN" => CharacterCommand::ResetStain,
        "SORTCHARA" => CharacterCommand::Sort,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::CharacterCommand;

    #[test]
    fn classifies_character_commands_and_arities() {
        assert_eq!(
            super::parse("ADDSPCHARA"),
            Some(CharacterCommand::Add {
                default: false,
                special: true,
            })
        );
        assert!(super::parse("ADDCHARA").unwrap().accepts(2));
        assert!(!super::parse("ADDCHARA").unwrap().accepts(0));
        assert!(super::parse("DELALLCHARA").unwrap().accepts(0));
        assert!(!super::parse("DELALLCHARA").unwrap().accepts(1));
        assert!(super::parse("COPYCHARA").unwrap().accepts(2));
        assert!(!super::parse("COPYCHARA").unwrap().accepts(1));
        assert!(super::parse("SORTCHARA").unwrap().accepts(0));
        assert!(super::parse("RESET_STAIN").unwrap().accepts(1));
        assert!(!super::parse("SORTCHARA").unwrap().accepts(3));
        assert!(super::parse("ADDUNKNOWN").is_none());
    }
}
