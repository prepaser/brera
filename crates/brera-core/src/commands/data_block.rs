#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DataBlockCommand {
    BlockEnd,
    Form,
    ListEnd,
    ListStart,
    Literal,
    StringData,
}

pub(crate) fn parse(command: &str) -> Option<DataBlockCommand> {
    Some(match command {
        "STRDATA" => DataBlockCommand::StringData,
        "DATA" => DataBlockCommand::Literal,
        "DATAFORM" => DataBlockCommand::Form,
        "DATALIST" => DataBlockCommand::ListStart,
        "ENDLIST" => DataBlockCommand::ListEnd,
        "ENDDATA" => DataBlockCommand::BlockEnd,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::DataBlockCommand;

    #[test]
    fn classifies_data_block_tokens() {
        assert_eq!(super::parse("STRDATA"), Some(DataBlockCommand::StringData));
        assert_eq!(super::parse("DATAFORM"), Some(DataBlockCommand::Form));
        assert_eq!(super::parse("ENDDATA"), Some(DataBlockCommand::BlockEnd));
        assert!(super::parse("PRINTDATA").is_none());
    }
}
