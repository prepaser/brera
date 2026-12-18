use crate::StatusPrint;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StatusOutputCommand {
    Character(StatusPrint),
    Global(StatusPrint),
}

pub(crate) fn parse(command: &str) -> Option<StatusOutputCommand> {
    Some(match command {
        "PRINT_ABL" => StatusOutputCommand::Character(StatusPrint::Ability),
        "PRINT_TALENT" => StatusOutputCommand::Character(StatusPrint::Talent),
        "PRINT_MARK" => StatusOutputCommand::Character(StatusPrint::Mark),
        "PRINT_EXP" => StatusOutputCommand::Character(StatusPrint::Experience),
        "PRINT_PALAM" => StatusOutputCommand::Character(StatusPrint::Parameter),
        "PRINT_ITEM" => StatusOutputCommand::Global(StatusPrint::Item),
        "PRINT_SHOPITEM" => StatusOutputCommand::Global(StatusPrint::ShopItem),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::StatusPrint;

    use super::StatusOutputCommand;

    #[test]
    fn classifies_status_output_scope() {
        assert_eq!(
            super::parse("PRINT_PALAM"),
            Some(StatusOutputCommand::Character(StatusPrint::Parameter))
        );
        assert_eq!(
            super::parse("PRINT_ITEM"),
            Some(StatusOutputCommand::Global(StatusPrint::Item))
        );
    }
}
