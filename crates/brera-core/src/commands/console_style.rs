use crate::TooltipCommand;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ConsoleStyleCommand {
    Alignment,
    SetFont,
    Tooltip(TooltipCommand),
    FontStyle { value: Option<i64>, add: bool },
    ForceKana,
    SetColor { background: bool },
    SetNamedColor { background: bool },
    ResetColor { background: bool },
}

impl ConsoleStyleCommand {
    pub(crate) const fn ignores_arguments(self) -> bool {
        matches!(
            self,
            Self::FontStyle { value: Some(_), .. } | Self::ResetColor { .. }
        )
    }

    pub(crate) fn accepts(self, count: usize) -> bool {
        match self {
            Self::Alignment | Self::ForceKana | Self::SetNamedColor { .. } => count == 1,
            Self::SetFont | Self::FontStyle { value: None, .. } => count <= 1,
            Self::Tooltip(TooltipCommand::SetColor) => count == 2,
            Self::Tooltip(_) => count == 1,
            Self::FontStyle { value: Some(_), .. } | Self::ResetColor { .. } => count == 0,
            Self::SetColor { .. } => matches!(count, 1 | 3),
        }
    }
}

pub(crate) fn parse(command: &str) -> Option<ConsoleStyleCommand> {
    Some(match command {
        "ALIGNMENT" => ConsoleStyleCommand::Alignment,
        "SETFONT" => ConsoleStyleCommand::SetFont,
        "TOOLTIP_CUSTOM" => ConsoleStyleCommand::Tooltip(TooltipCommand::Custom),
        "TOOLTIP_FORMAT" => ConsoleStyleCommand::Tooltip(TooltipCommand::Format),
        "TOOLTIP_IMG" => ConsoleStyleCommand::Tooltip(TooltipCommand::Image),
        "TOOLTIP_SETCOLOR" => ConsoleStyleCommand::Tooltip(TooltipCommand::SetColor),
        "TOOLTIP_SETDELAY" => ConsoleStyleCommand::Tooltip(TooltipCommand::SetDelay),
        "TOOLTIP_SETDURATION" => ConsoleStyleCommand::Tooltip(TooltipCommand::SetDuration),
        "TOOLTIP_SETFONT" => ConsoleStyleCommand::Tooltip(TooltipCommand::SetFont),
        "TOOLTIP_SETFONTSIZE" => ConsoleStyleCommand::Tooltip(TooltipCommand::SetFontSize),
        "FONTREGULAR" => ConsoleStyleCommand::FontStyle {
            value: Some(0),
            add: false,
        },
        "FONTBOLD" => ConsoleStyleCommand::FontStyle {
            value: Some(1),
            add: true,
        },
        "FONTITALIC" => ConsoleStyleCommand::FontStyle {
            value: Some(2),
            add: true,
        },
        "FONTSTYLE" => ConsoleStyleCommand::FontStyle {
            value: None,
            add: false,
        },
        "FORCEKANA" => ConsoleStyleCommand::ForceKana,
        "SETCOLOR" => ConsoleStyleCommand::SetColor { background: false },
        "SETBGCOLOR" => ConsoleStyleCommand::SetColor { background: true },
        "SETCOLORBYNAME" => ConsoleStyleCommand::SetNamedColor { background: false },
        "SETBGCOLORBYNAME" => ConsoleStyleCommand::SetNamedColor { background: true },
        "RESETCOLOR" => ConsoleStyleCommand::ResetColor { background: false },
        "RESETBGCOLOR" => ConsoleStyleCommand::ResetColor { background: true },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::TooltipCommand;

    use super::ConsoleStyleCommand;

    #[test]
    fn classifies_style_commands_and_arities() {
        assert_eq!(
            super::parse("TOOLTIP_SETCOLOR"),
            Some(ConsoleStyleCommand::Tooltip(TooltipCommand::SetColor))
        );
        assert!(super::parse("SETFONT").expect("SETFONT").accepts(0));
        assert!(super::parse("SETCOLOR").expect("SETCOLOR").accepts(3));
        assert!(!super::parse("FONTBOLD").expect("FONTBOLD").accepts(1));
    }
}
