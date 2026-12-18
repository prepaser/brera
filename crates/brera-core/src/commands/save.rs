#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SaveCommand {
    Data { operation: DataOperation },
    Global { save: bool },
    Character { save: bool },
    Variable { save: bool },
    Game { save: bool },
    SaveCount,
    PutForm,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DataOperation {
    Save,
    Delete,
    Load,
}

pub(crate) fn parse(command: &str) -> Option<SaveCommand> {
    Some(match command {
        "SAVEDATA" => SaveCommand::Data {
            operation: DataOperation::Save,
        },
        "DELDATA" => SaveCommand::Data {
            operation: DataOperation::Delete,
        },
        "LOADDATA" => SaveCommand::Data {
            operation: DataOperation::Load,
        },
        "LOADGLOBAL" => SaveCommand::Global { save: false },
        "SAVEGLOBAL" => SaveCommand::Global { save: true },
        "LOADCHARA" => SaveCommand::Character { save: false },
        "SAVECHARA" => SaveCommand::Character { save: true },
        "LOADVAR" => SaveCommand::Variable { save: false },
        "SAVEVAR" => SaveCommand::Variable { save: true },
        "LOADGAME" => SaveCommand::Game { save: false },
        "SAVEGAME" => SaveCommand::Game { save: true },
        "SAVENOS" => SaveCommand::SaveCount,
        "PUTFORM" => SaveCommand::PutForm,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{DataOperation, SaveCommand};

    #[test]
    fn classifies_save_domains_and_directions() {
        assert_eq!(
            super::parse("DELDATA"),
            Some(SaveCommand::Data {
                operation: DataOperation::Delete,
            })
        );
        assert_eq!(
            super::parse("LOADGLOBAL"),
            Some(SaveCommand::Global { save: false })
        );
        assert_eq!(
            super::parse("SAVEGAME"),
            Some(SaveCommand::Game { save: true })
        );
        assert_eq!(super::parse("SAVENOS"), Some(SaveCommand::SaveCount));
        assert_eq!(super::parse("PUTFORM"), Some(SaveCommand::PutForm));
        assert!(super::parse("SAVEUNKNOWN").is_none());
    }
}
