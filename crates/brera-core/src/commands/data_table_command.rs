#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DataTableCommand {
    ColumnOptions,
    Select,
    ToXml,
    FromXml,
}

impl DataTableCommand {
    pub(crate) const fn expression_name(self) -> Option<&'static str> {
        match self {
            Self::ColumnOptions => None,
            Self::Select => Some("DT_SELECT"),
            Self::ToXml => Some("DT_TOXML"),
            Self::FromXml => Some("DT_FROMXML"),
        }
    }

    pub(crate) const fn result_variable(self) -> Option<&'static str> {
        match self {
            Self::ColumnOptions => None,
            Self::Select | Self::FromXml => Some("RESULT"),
            Self::ToXml => Some("RESULTS"),
        }
    }
}

pub(crate) fn parse(command: &str) -> Option<DataTableCommand> {
    Some(match command {
        "DT_COLUMN_OPTIONS" => DataTableCommand::ColumnOptions,
        "DT_SELECT" => DataTableCommand::Select,
        "DT_TOXML" => DataTableCommand::ToXml,
        "DT_FROMXML" => DataTableCommand::FromXml,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::DataTableCommand;

    #[test]
    fn classifies_data_table_statement_adapters() {
        assert_eq!(
            super::parse("DT_COLUMN_OPTIONS"),
            Some(DataTableCommand::ColumnOptions)
        );
        assert_eq!(super::parse("DT_SELECT"), Some(DataTableCommand::Select));
        assert_eq!(DataTableCommand::ToXml.result_variable(), Some("RESULTS"));
        assert_eq!(DataTableCommand::FromXml.result_variable(), Some("RESULT"));
    }
}
