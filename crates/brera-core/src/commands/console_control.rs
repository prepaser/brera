#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DrawLineCommand {
    Default,
    Custom,
    Form,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ConsoleControlCommand {
    BreakButton,
    ReuseLastLine,
    ClearLine,
    Redraw,
    DrawLine(DrawLineCommand),
    SkipDisplay,
    SkipLog,
    NoSkip { enter: bool },
}

pub(crate) fn parse(command: &str) -> Option<ConsoleControlCommand> {
    Some(match command {
        "BREAKBUTTON" => ConsoleControlCommand::BreakButton,
        "REUSELASTLINE" => ConsoleControlCommand::ReuseLastLine,
        "CLEARLINE" => ConsoleControlCommand::ClearLine,
        "REDRAW" => ConsoleControlCommand::Redraw,
        "DRAWLINE" => ConsoleControlCommand::DrawLine(DrawLineCommand::Default),
        "CUSTOMDRAWLINE" => ConsoleControlCommand::DrawLine(DrawLineCommand::Custom),
        "DRAWLINEFORM" => ConsoleControlCommand::DrawLine(DrawLineCommand::Form),
        "SKIPDISP" => ConsoleControlCommand::SkipDisplay,
        "SKIPLOG" => ConsoleControlCommand::SkipLog,
        "NOSKIP" => ConsoleControlCommand::NoSkip { enter: true },
        "ENDNOSKIP" => ConsoleControlCommand::NoSkip { enter: false },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{ConsoleControlCommand, DrawLineCommand};

    #[test]
    fn classifies_console_control_commands() {
        assert_eq!(
            super::parse("CUSTOMDRAWLINE"),
            Some(ConsoleControlCommand::DrawLine(DrawLineCommand::Custom))
        );
        assert_eq!(
            super::parse("ENDNOSKIP"),
            Some(ConsoleControlCommand::NoSkip { enter: false })
        );
        assert_eq!(super::parse("PRINTL"), None);
    }
}
