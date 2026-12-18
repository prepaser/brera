#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PrintArgument {
    Literal,
    Expression(Option<crate::ValueType>),
    Expressions(Option<crate::ValueType>),
    Form,
    DynamicForm,
}

impl PrintArgument {
    pub(crate) const fn value_type(self) -> Option<crate::ValueType> {
        match self {
            Self::Expression(value_type) | Self::Expressions(value_type) => value_type,
            Self::Literal | Self::Form | Self::DynamicForm => Some(crate::ValueType::String),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PrintSpec {
    pub argument: PrintArgument,
    pub debug: bool,
    pub plain: bool,
    pub newline: bool,
    pub column: Option<bool>,
    pub wait: bool,
    pub single: bool,
    pub kana: bool,
    pub default_color: bool,
}

pub(crate) fn standard(command: &str) -> Option<PrintSpec> {
    let debug = command.starts_with("DEBUGPRINT");
    let plain = command.starts_with("PRINTPLAIN");
    if debug
        && !matches!(
            command,
            "DEBUGPRINT" | "DEBUGPRINTL" | "DEBUGPRINTFORM" | "DEBUGPRINTFORML"
        )
    {
        return None;
    }
    let (argument, mut suffix, single) = if matches!(
        command,
        "PRINTSINGLEFORMS" | "PRINTSINGLEFORMSK" | "PRINTSINGLEFORMSD"
    ) {
        (
            PrintArgument::DynamicForm,
            command.strip_prefix("PRINTSINGLEFORMS")?,
            true,
        )
    } else if let Some(suffix) = command.strip_prefix("PRINTSINGLEFORM") {
        (PrintArgument::Form, suffix, true)
    } else if let Some(suffix) = command.strip_prefix("PRINTSINGLEV") {
        (PrintArgument::Expressions(None), suffix, true)
    } else if let Some(suffix) = command.strip_prefix("PRINTSINGLES") {
        (
            PrintArgument::Expression(Some(crate::ValueType::String)),
            suffix,
            true,
        )
    } else if let Some(suffix) = command.strip_prefix("PRINTSINGLE") {
        (PrintArgument::Literal, suffix, true)
    } else if let Some(suffix) = command.strip_prefix("PRINTFORMS") {
        (PrintArgument::DynamicForm, suffix, false)
    } else if let Some(suffix) = command.strip_prefix("DEBUGPRINTFORM") {
        (PrintArgument::Form, suffix, false)
    } else if let Some(suffix) = command.strip_prefix("PRINTPLAINFORM") {
        (PrintArgument::Form, suffix, false)
    } else if let Some(suffix) = command.strip_prefix("DEBUGPRINT") {
        (PrintArgument::Literal, suffix, false)
    } else if let Some(suffix) = command.strip_prefix("PRINTPLAIN") {
        (PrintArgument::Literal, suffix, false)
    } else if let Some(suffix) = command.strip_prefix("PRINTFORM") {
        (PrintArgument::Form, suffix, false)
    } else if let Some(suffix) = command.strip_prefix("PRINTV") {
        (PrintArgument::Expressions(None), suffix, false)
    } else if let Some(suffix) = command.strip_prefix("PRINTS") {
        (
            PrintArgument::Expression(Some(crate::ValueType::String)),
            suffix,
            false,
        )
    } else if let Some(suffix) = command.strip_prefix("PRINT") {
        (PrintArgument::Literal, suffix, false)
    } else {
        return None;
    };
    if suffix.contains('K') && suffix.contains('D') {
        return None;
    }
    let kana = suffix.contains('K');
    let default_color = suffix.contains('D');
    let modifiers = suffix
        .chars()
        .filter(|modifier| !matches!(modifier, 'K' | 'D'))
        .collect::<String>();
    suffix = &modifiers;
    if (single || plain) && !suffix.is_empty() {
        return None;
    }
    let (newline, column, wait) = match suffix {
        "" => (false, None, false),
        "L" => (true, None, false),
        "W" => (true, None, true),
        "N" => (false, None, true),
        "C" => (false, Some(true), false),
        "LC" => (false, Some(false), false),
        _ => return None,
    };
    Some(PrintSpec {
        argument,
        debug,
        plain,
        newline,
        column,
        wait,
        single,
        kana,
        default_color,
    })
}

pub(crate) fn data(command: &str) -> Option<PrintSpec> {
    let mut suffix = command.strip_prefix("PRINTDATA")?;
    if suffix.contains('K') && suffix.contains('D') {
        return None;
    }
    let kana = suffix.contains('K');
    let default_color = suffix.contains('D');
    let modifiers = suffix
        .chars()
        .filter(|modifier| !matches!(modifier, 'K' | 'D'))
        .collect::<String>();
    suffix = &modifiers;
    let (newline, wait) = match suffix {
        "" => (false, false),
        "L" => (true, false),
        "W" => (true, true),
        _ => return None,
    };
    Some(PrintSpec {
        argument: PrintArgument::Form,
        debug: false,
        plain: false,
        newline,
        column: None,
        wait,
        single: false,
        kana,
        default_color,
    })
}

#[cfg(test)]
mod tests {
    use super::{PrintArgument, data, standard};

    #[test]
    fn decodes_modifiers_without_accepting_invalid_combinations() {
        let spec = standard("PRINTFORMCD").expect("PRINTFORMCD");
        assert_eq!(spec.argument, PrintArgument::Form);
        assert_eq!(spec.column, Some(true));
        assert!(!spec.newline);
        assert!(spec.default_color);

        let spec = data("PRINTDATAWK").expect("PRINTDATAWK");
        assert!(spec.newline);
        assert!(spec.wait);
        assert!(spec.kana);

        assert!(standard("PRINTKD").is_none());
        assert!(standard("PRINTSINGLEL").is_none());
        assert!(data("PRINTDATAC").is_none());
    }
}
