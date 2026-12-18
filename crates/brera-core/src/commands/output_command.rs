use crate::PrintShape;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutputCommand {
    Bar { newline: bool },
    Button { column: Option<bool> },
    Html,
    HtmlIsland,
    ClearHtmlIsland,
    Image,
    PrintCPerLine,
    Shape(PrintShape),
}

impl OutputCommand {
    pub(crate) fn accepts(self, count: usize) -> bool {
        match self {
            Self::Bar { .. } => count == 3,
            Self::Button { .. } => count == 2,
            Self::Html => matches!(count, 1 | 2),
            Self::HtmlIsland => count == 1,
            Self::ClearHtmlIsland => count == 0,
            Self::Image => (1..=6).contains(&count),
            Self::PrintCPerLine => count <= 1,
            Self::Shape(PrintShape::Rectangle) => matches!(count, 1 | 4),
            Self::Shape(PrintShape::Space) => count == 1,
        }
    }
}

pub(crate) fn parse(command: &str) -> Option<OutputCommand> {
    Some(match command {
        "BAR" => OutputCommand::Bar { newline: false },
        "BARL" => OutputCommand::Bar { newline: true },
        "PRINTBUTTON" => OutputCommand::Button { column: None },
        "PRINTBUTTONC" => OutputCommand::Button { column: Some(true) },
        "PRINTBUTTONLC" => OutputCommand::Button {
            column: Some(false),
        },
        "HTML_PRINT" => OutputCommand::Html,
        "HTML_PRINT_ISLAND" => OutputCommand::HtmlIsland,
        "HTML_PRINT_ISLAND_CLEAR" => OutputCommand::ClearHtmlIsland,
        "PRINT_IMG" => OutputCommand::Image,
        "PRINTCPERLINE" => OutputCommand::PrintCPerLine,
        "PRINT_RECT" => OutputCommand::Shape(PrintShape::Rectangle),
        "PRINT_SPACE" => OutputCommand::Shape(PrintShape::Space),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::PrintShape;

    use super::OutputCommand;

    #[test]
    fn classifies_output_commands_and_arities() {
        assert_eq!(
            super::parse("PRINTBUTTONLC"),
            Some(OutputCommand::Button {
                column: Some(false)
            })
        );
        assert_eq!(
            super::parse("BARL"),
            Some(OutputCommand::Bar { newline: true })
        );
        assert_eq!(
            super::parse("PRINTCPERLINE"),
            Some(OutputCommand::PrintCPerLine)
        );
        assert!(OutputCommand::PrintCPerLine.accepts(0));
        assert!(OutputCommand::PrintCPerLine.accepts(1));
        let image = super::parse("PRINT_IMG").expect("PRINT_IMG");
        assert!(image.accepts(1));
        assert!(image.accepts(6));
        assert!(!image.accepts(7));
        assert!(OutputCommand::Shape(PrintShape::Rectangle).accepts(4));
    }
}
