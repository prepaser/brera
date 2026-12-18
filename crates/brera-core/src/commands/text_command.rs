#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TextCommand {
    Length { formed: bool, unicode: bool },
    EncodeUnicode,
    HtmlTagSplit,
}

pub(crate) fn parse(command: &str) -> Option<TextCommand> {
    Some(match command {
        "STRLEN" => TextCommand::Length {
            formed: false,
            unicode: false,
        },
        "STRLENFORM" => TextCommand::Length {
            formed: true,
            unicode: false,
        },
        "STRLENU" => TextCommand::Length {
            formed: false,
            unicode: true,
        },
        "STRLENFORMU" => TextCommand::Length {
            formed: true,
            unicode: true,
        },
        "ENCODETOUNI" => TextCommand::EncodeUnicode,
        "HTML_TAGSPLIT" => TextCommand::HtmlTagSplit,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::TextCommand;

    #[test]
    fn classifies_text_statement_adapters() {
        assert_eq!(
            super::parse("STRLENFORMU"),
            Some(TextCommand::Length {
                formed: true,
                unicode: true,
            })
        );
        assert_eq!(
            super::parse("ENCODETOUNI"),
            Some(TextCommand::EncodeUnicode)
        );
        assert_eq!(
            super::parse("HTML_TAGSPLIT"),
            Some(TextCommand::HtmlTagSplit)
        );
    }
}
