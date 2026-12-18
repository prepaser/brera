#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RuntimeControlCommand {
    ResetGlobal,
    ResetData,
    Throw,
    Assert,
    DebugClear,
    Restart,
    Quit { restart: bool, confirm: bool },
    Await,
    UpdateCheck,
}

pub(crate) fn parse(command: &str) -> Option<RuntimeControlCommand> {
    Some(match command {
        "RESETGLOBAL" => RuntimeControlCommand::ResetGlobal,
        "RESETDATA" => RuntimeControlCommand::ResetData,
        "THROW" => RuntimeControlCommand::Throw,
        "ASSERT" => RuntimeControlCommand::Assert,
        "DEBUGCLEAR" => RuntimeControlCommand::DebugClear,
        "RESTART" => RuntimeControlCommand::Restart,
        "QUIT" => RuntimeControlCommand::Quit {
            restart: false,
            confirm: true,
        },
        "QUIT_AND_RESTART" => RuntimeControlCommand::Quit {
            restart: true,
            confirm: true,
        },
        "FORCE_QUIT" => RuntimeControlCommand::Quit {
            restart: false,
            confirm: false,
        },
        "FORCE_QUIT_AND_RESTART" => RuntimeControlCommand::Quit {
            restart: true,
            confirm: false,
        },
        "AWAIT" => RuntimeControlCommand::Await,
        "UPDATECHECK" => RuntimeControlCommand::UpdateCheck,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::RuntimeControlCommand;

    #[test]
    fn classifies_runtime_control_commands() {
        assert_eq!(
            super::parse("RESETGLOBAL"),
            Some(RuntimeControlCommand::ResetGlobal)
        );
        assert_eq!(
            super::parse("UPDATECHECK"),
            Some(RuntimeControlCommand::UpdateCheck)
        );
        assert_eq!(super::parse("RETURN"), None);
    }

    #[test]
    fn classifies_quit_variants() {
        assert_eq!(
            super::parse("QUIT"),
            Some(RuntimeControlCommand::Quit {
                restart: false,
                confirm: true,
            })
        );
        assert_eq!(
            super::parse("QUIT_AND_RESTART"),
            Some(RuntimeControlCommand::Quit {
                restart: true,
                confirm: true,
            })
        );
        assert_eq!(
            super::parse("FORCE_QUIT"),
            Some(RuntimeControlCommand::Quit {
                restart: false,
                confirm: false,
            })
        );
        assert_eq!(
            super::parse("FORCE_QUIT_AND_RESTART"),
            Some(RuntimeControlCommand::Quit {
                restart: true,
                confirm: false,
            })
        );
    }
}
