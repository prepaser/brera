pub fn strip_comment(line: &str) -> &str {
    let Some(first_semicolon) = line.find(';') else {
        return line;
    };
    if !line[..first_semicolon].contains(['"', '\'']) {
        return &line[..first_semicolon];
    }
    crate::form::with_form_scan_budget(line, || strip_comment_inner(line)).unwrap_or(line)
}

fn strip_comment_inner(line: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;
    let mut cursor = 0;
    let mut no_closing_single_quote = false;
    while cursor < line.len() {
        if quote.is_none()
            && (line[cursor..].starts_with("@\"") || line[cursor..].starts_with("@'"))
            && let Some(end) = crate::argument::form_string_end(line, cursor)
        {
            cursor = end;
            continue;
        }
        let ch = line[cursor..].chars().next().expect("character boundary");
        let index = cursor;
        cursor += ch.len_utf8();
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        if ch == '\''
            && quote.is_none()
            && let Some(end) = crate::comma_literal_at(line, index)
        {
            cursor = end;
            continue;
        }
        if ch == '"' {
            if quote == Some('"') {
                quote = None;
            } else if quote.is_none() {
                quote = Some('"');
            }
            continue;
        }
        if ch == '\'' {
            if quote.is_none() && line[cursor..].starts_with('=') && !is_literal_print(line, index)
            {
                continue;
            }
            if quote == Some('\'') {
                quote = None;
            } else if quote.is_none() && !no_closing_single_quote {
                if has_closing_single_quote(&line[index + 1..]) {
                    quote = Some('\'');
                } else {
                    no_closing_single_quote = true;
                }
            }
            continue;
        }
        if ch == ';' && quote.is_none() {
            return &line[..index];
        }
    }
    line
}

fn is_literal_print(line: &str, marker: usize) -> bool {
    let trimmed = line[..marker].trim_start();
    let command = trimmed
        .char_indices()
        .find(|(_, value)| value.is_whitespace() || *value == '　')
        .map_or(trimmed, |(index, _)| &trimmed[..index]);
    crate::commands::print::standard(&command.to_uppercase()).is_some()
}

pub(crate) fn has_closing_single_quote(text: &str) -> bool {
    let mut escaped = false;
    for ch in text.chars() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '\'' {
            return true;
        }
    }
    false
}

pub(crate) fn first_unquoted_fullwidth_space(text: &str) -> Option<usize> {
    if !text.contains('　') {
        return None;
    }
    crate::form::with_form_scan_budget(text, || first_unquoted_fullwidth_space_inner(text))
        .unwrap_or_else(|_| text.find('　'))
}

fn first_unquoted_fullwidth_space_inner(text: &str) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    let mut cursor = 0;
    let mut no_closing_single_quote = false;
    while cursor < text.len() {
        if quote.is_none()
            && (text[cursor..].starts_with("@\"") || text[cursor..].starts_with("@'"))
            && let Some(end) = crate::argument::form_string_end(text, cursor)
        {
            cursor = end;
            continue;
        }
        let ch = text[cursor..].chars().next().expect("character boundary");
        let index = cursor;
        cursor += ch.len_utf8();
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' => quote = Some(ch),
            '\'' if !no_closing_single_quote => {
                if has_closing_single_quote(&text[cursor..]) {
                    quote = Some(ch);
                } else {
                    no_closing_single_quote = true;
                }
            }
            '　' => return Some(index),
            _ => {}
        }
    }
    None
}

pub(crate) fn contains_unquoted_fullwidth_space(text: &str) -> bool {
    first_unquoted_fullwidth_space(text).is_some()
}

#[cfg(test)]
mod tests {
    use super::{first_unquoted_fullwidth_space, strip_comment};

    #[test]
    fn finds_only_unquoted_fullwidth_spaces() {
        assert_eq!(first_unquoted_fullwidth_space("RESULTS = a　b"), Some(11));
        assert_eq!(first_unquoted_fullwidth_space("RESULTS = \"a　b\""), None);
        assert_eq!(
            first_unquoted_fullwidth_space("RESULTS = @\"%F(\"a　b\")%\""),
            None
        );
    }

    #[test]
    fn preserves_semicolon_in_strings() {
        assert_eq!(strip_comment(r#"PRINTL "a;b"; comment"#), r#"PRINTL "a;b""#);
    }

    #[test]
    fn skips_repeated_unclosed_single_quote_lookahead() {
        let line = format!("PRINTL {};comment", "\\'".repeat(16_000));
        assert_eq!(strip_comment(&line), &line[..line.len() - 8]);
    }

    #[test]
    fn strips_comments_after_string_expression_assignments() {
        assert_eq!(
            strip_comment("VALUE '= SUBSTRING(TEXT, 1); comment"),
            "VALUE '= SUBSTRING(TEXT, 1)"
        );
        assert_eq!(
            strip_comment("VALUE '= @\"umbrella's health\" ;Description"),
            "VALUE '= @\"umbrella's health\" "
        );
        assert_eq!(strip_comment("PRINTS 'a;b'=1; comment"), "PRINTS 'a;b'=1");
        assert_eq!(strip_comment("PRINTS '=;' ; comment"), "PRINTS '=;' ");
    }

    #[test]
    fn preserves_terminal_print_literals_through_end_of_line() {
        assert_eq!(
            strip_comment("PRINTV 'literal; comment"),
            "PRINTV 'literal; comment"
        );
        assert_eq!(
            strip_comment("PRINTL don't print this; comment"),
            "PRINTL don't print this"
        );
    }

    #[test]
    fn malformed_printv_command_does_not_panic_during_comment_stripping() {
        assert_eq!(strip_comment("PRINTV' ;"), "PRINTV' ");
    }

    #[test]
    fn preserves_semicolons_in_closed_single_quoted_strings() {
        assert_eq!(strip_comment("PRINTS 'a;b'; comment"), "PRINTS 'a;b'");
    }

    #[test]
    fn preserves_semicolons_inside_nested_form_strings() {
        assert_eq!(
            strip_comment(r#"CALL F, @"%STRFORM("a;b")%"; comment"#),
            r#"CALL F, @"%STRFORM("a;b")%""#
        );
    }

    #[test]
    fn bounds_malformed_nested_form_comment_scans() {
        let line = format!("PRINTV {}; comment", "@\"{@'{".repeat(13));
        assert_eq!(strip_comment(&line), line);
        let repeated = format!("PRINTV {}; comment", "@\"{@'{".repeat(24));
        assert_eq!(strip_comment(&repeated), &repeated[..repeated.len() - 9]);
        let large = format!("PRINTV {}; comment", "@\"{@'{".repeat(1_024));
        assert!(large.starts_with(strip_comment(&large)));
        let valid = r#"CALL F, @"%STRFORM("a;b")%"; comment"#;
        assert_eq!(strip_comment(valid), r#"CALL F, @"%STRFORM("a;b")%""#);
    }

    #[test]
    fn preserves_semicolons_until_comma_terminated_print_literals_end() {
        assert_eq!(strip_comment("PRINTVL 'a;b, 7; comment"), "PRINTVL 'a;b, 7");
        assert_eq!(
            strip_comment("HTML_PRINT 'It's red; blue"),
            "HTML_PRINT 'It's red; blue"
        );
    }
}
