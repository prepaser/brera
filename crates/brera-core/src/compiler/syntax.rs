use crate::{BinaryOp, split_arguments};

pub(super) use crate::argument::{split_formed_call, split_formed_goto};
pub(super) use crate::syntax::split_unquoted_once;

pub(super) fn strip_outer_parentheses(text: &str) -> &str {
    let mut text = text.trim();
    loop {
        let bytes = text.as_bytes();
        if bytes.first() != Some(&b'(') || bytes.last() != Some(&b')') {
            return text;
        }
        let mut depth = 0_i32;
        let mut quote = None;
        let mut escaped = false;
        let mut closes_at_end = false;
        for (index, value) in text.char_indices() {
            if let Some(delimiter) = quote {
                if escaped {
                    escaped = false;
                } else if value == '\\' {
                    escaped = true;
                } else if value == delimiter {
                    quote = None;
                }
                continue;
            }
            match value {
                '"' | '\'' => quote = Some(value),
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        closes_at_end = index + value.len_utf8() == text.len();
                        break;
                    }
                }
                _ => {}
            }
        }
        if !closes_at_end {
            return text;
        }
        text = text[1..text.len() - 1].trim();
    }
}

pub(super) fn mixed_argument(text: &str) -> (&str, bool) {
    let text = text.trim();
    let bytes = text.as_bytes();
    if bytes.len() >= 2
        && bytes[bytes.len() - 2].eq_ignore_ascii_case(&b'p')
        && bytes[bytes.len() - 1].eq_ignore_ascii_case(&b'x')
    {
        let value = text[..text.len() - 2].trim_end();
        if !value.is_empty() {
            return (value, true);
        }
    }
    (text, false)
}

pub(super) fn split_static_call(text: &str) -> (String, Vec<&str>) {
    let text = text.trim();
    if let Some(open) = text.find('(')
        && text.ends_with(')')
        && !text[..open].contains(',')
    {
        let name = text[..open].trim().to_owned();
        let inner = &text[open + 1..text.len() - 1];
        let mut arguments = if inner.trim().is_empty() {
            Vec::new()
        } else {
            split_arguments(inner)
        };
        if arguments.last().is_some_and(|argument| argument.is_empty()) {
            arguments.pop();
        }
        return (name, arguments);
    }
    let mut arguments = split_arguments(text);
    let name = arguments.first().copied().unwrap_or_default().to_owned();
    if !arguments.is_empty() {
        arguments.remove(0);
    }
    if arguments.last().is_some_and(|argument| argument.is_empty()) {
        arguments.pop();
    }
    (name, arguments)
}

pub(super) fn split_static_goto(text: &str) -> &str {
    text.trim()
        .split_once([',', '(', '['])
        .map_or_else(|| text.trim(), |(name, _)| name.trim())
}

pub(super) fn static_factor(text: &str) -> Option<f64> {
    let value = text.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

pub(super) fn split_assignment(text: &str) -> Option<(&str, &str, Option<BinaryOp>)> {
    let index = top_level_position(text, |rest, _| rest.starts_with('='))?;
    if text.as_bytes().get(index + 1) == Some(&b'=') {
        return Some((&text[..index], &text[index + 2..], None));
    }
    let before = &text[..index];
    let value = &text[index + 1..];
    for (suffix, operation) in [
        ("<<", BinaryOp::ShiftLeft),
        (">>", BinaryOp::ShiftRight),
        ("+", BinaryOp::Add),
        ("-", BinaryOp::Sub),
        ("*", BinaryOp::Mul),
        ("/", BinaryOp::Div),
        ("%", BinaryOp::Rem),
        ("&", BinaryOp::BitAnd),
        ("|", BinaryOp::BitOr),
        ("^", BinaryOp::BitXor),
    ] {
        if let Some(target) = before.trim_end().strip_suffix(suffix) {
            return Some((
                target.trim_end().strip_suffix(',').unwrap_or(target),
                value,
                Some(operation),
            ));
        }
    }
    Some((before, value, None))
}

pub(super) fn split_case_range(text: &str) -> Option<(&str, &str)> {
    let index = top_level_position(text, |rest, index| {
        rest.get(..2)
            .is_some_and(|token| token.eq_ignore_ascii_case("TO"))
            && text[..index]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace)
            && rest[2..].chars().next().is_some_and(char::is_whitespace)
    })?;
    Some((text[..index].trim(), text[index + 2..].trim()))
}

fn top_level_position(text: &str, matches: impl Fn(&str, usize) -> bool) -> Option<usize> {
    crate::form::with_form_scan_budget(text, || top_level_position_inner(text, matches))
        .ok()
        .flatten()
}

fn top_level_position_inner(text: &str, matches: impl Fn(&str, usize) -> bool) -> Option<usize> {
    let mut depth = 0_u32;
    let mut quote = None;
    let mut escaped = false;
    let mut cursor = 0;
    while cursor < text.len() {
        if quote.is_none()
            && (text[cursor..].starts_with("@\"") || text[cursor..].starts_with("@'"))
            && let Some(end) = crate::argument::form_string_end(text, cursor)
        {
            cursor = end;
            continue;
        }
        if quote.is_none() && depth == 0 && matches(&text[cursor..], cursor) {
            return Some(cursor);
        }
        let value = text[cursor..].chars().next().expect("character boundary");
        cursor += value.len_utf8();
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if value == '\\' {
                escaped = true;
            } else if value == delimiter {
                quote = None;
            }
            continue;
        }
        match value {
            '\"' | '\'' => quote = Some(value),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

pub(super) fn split_case_comparison(text: &str) -> Option<(BinaryOp, &str)> {
    let rest = text
        .strip_prefix("IS ")
        .or_else(|| text.strip_prefix("is "))
        .or_else(|| text.strip_prefix("Is "))
        .or_else(|| text.strip_prefix("iS "))?
        .trim_start();
    for (token, operator) in [
        ("<=", BinaryOp::LessEqual),
        (">=", BinaryOp::GreaterEqual),
        ("==", BinaryOp::Equal),
        ("!=", BinaryOp::NotEqual),
        ("<", BinaryOp::Less),
        (">", BinaryOp::Greater),
        ("=", BinaryOp::Equal),
    ] {
        if let Some(value) = rest.strip_prefix(token) {
            return Some((operator, value.trim()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_nested_form_scans_during_operator_search() {
        let text = format!("({})", "@\"{@'{".repeat(500));
        assert_eq!(
            top_level_position(&text, |rest, _| rest.starts_with(';')),
            None
        );
        assert_eq!(
            split_assignment("VALUE = 1").map(|(name, _, _)| name),
            Some("VALUE ")
        );
    }

    #[test]
    fn splits_calls_without_breaking_forms_or_quoted_commas() {
        assert_eq!(
            split_static_call("WORK(1, \"a,b\")"),
            ("WORK".into(), vec!["1", "\"a,b\""])
        );
        assert_eq!(
            split_static_call("WORK(1, ,)"),
            ("WORK".into(), vec!["1", ""])
        );
        assert_eq!(
            split_static_call("WORK, 1, 2,"),
            ("WORK".into(), vec!["1", "2"])
        );
        assert_eq!(
            split_static_call("WORK (1, 2)"),
            ("WORK".into(), vec!["1", "2"])
        );
        assert_eq!(
            split_formed_call("TARGET_{1}, 2, 3,"),
            ("TARGET_{1}", vec!["2", "3"])
        );
        assert_eq!(
            split_formed_call("TARGET_{1}(2, 3)"),
            ("TARGET_{1}", vec!["2", "3"])
        );
        assert_eq!(split_formed_goto("TARGET_{1, 2}, 3"), "TARGET_{1, 2}");
        assert_eq!(
            split_unquoted_once("\"a,b\", c", ','),
            Some(("\"a,b\"", " c"))
        );
        assert_eq!(
            split_formed_call(
                "%NAME%, SUBSTRINGU(PAIRS:CNT, 0, OPEN), SUBSTRINGU(PAIRS:CNT, OPEN + 1, STRLENSU(PAIRS:CNT) - (OPEN + 1) - 1)"
            ),
            (
                "%NAME%",
                vec![
                    "SUBSTRINGU(PAIRS:CNT, 0, OPEN)",
                    "SUBSTRINGU(PAIRS:CNT, OPEN + 1, STRLENSU(PAIRS:CNT) - (OPEN + 1) - 1)"
                ]
            )
        );
    }

    #[test]
    fn parses_static_times_factors_as_finite_doubles() {
        assert_eq!(static_factor("-1.25e2"), Some(-125.0));
        assert_eq!(static_factor(".125"), Some(0.125));
        assert_eq!(static_factor("0.29999999999999999"), Some(0.3));
        assert_eq!(static_factor("1.2.3"), None);
        assert_eq!(static_factor("NaN"), None);
        assert_eq!(static_factor("1e999"), None);
    }

    #[test]
    fn splits_only_top_level_assignment_and_case_range_operators() {
        assert_eq!(
            split_assignment(r#"VALUES:(STRFIND("=", "=")) = 5"#),
            Some((r#"VALUES:(STRFIND("=", "=")) "#, " 5", None))
        );
        assert_eq!(
            split_assignment("VALUE += 1"),
            Some(("VALUE ", " 1", Some(BinaryOp::Add)))
        );
        assert_eq!(split_case_range("1 TO 2"), Some(("1", "2")));
        assert_eq!(split_case_range(r#""A TO B""#), None);
        assert_eq!(
            split_case_range(r#"MATCH("A TO B") TO 2"#),
            Some((r#"MATCH("A TO B")"#, "2"))
        );
    }
}
