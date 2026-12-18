pub(crate) fn form_separator(text: &str, separators: &[char]) -> Option<usize> {
    crate::form::with_form_scan_budget(text, || form_separator_inner(text, separators))
        .ok()
        .flatten()
}

fn form_separator_inner(text: &str, separators: &[char]) -> Option<usize> {
    let mut cursor = 0;
    let mut quote = None;
    let mut escaped = false;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if quote.is_none()
            && (rest.starts_with("@\"") || rest.starts_with("@'"))
            && let Some(end) = form_string_end(text, cursor)
        {
            cursor = end;
            continue;
        }
        if quote.is_none()
            && rest.starts_with("\\@")
            && let Some(end) = crate::form::form_ternary_end(text, cursor)
        {
            cursor = end;
            continue;
        }
        let value = rest.chars().next().expect("form character");
        let index = cursor;
        cursor += value.len_utf8();
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if value == '\\' {
                escaped = true;
            } else if value == delimiter {
                quote = None;
            }
        } else if matches!(value, '"' | '\'') {
            quote = Some(value);
        } else if value == '\\' {
            if let Some(escaped) = text[cursor..].chars().next() {
                cursor += escaped.len_utf8();
            }
        } else if matches!(value, '%' | '{') {
            let close = if value == '%' { '%' } else { '}' };
            if let Some(end) = crate::form::form_expression_end(text, cursor, close) {
                cursor = end + close.len_utf8();
            }
        } else if separators.contains(&value) {
            return Some(index);
        }
    }
    None
}

pub(crate) fn split_forms(text: &str) -> Vec<&str> {
    crate::form::with_form_scan_budget(text, || split_forms_inner(text))
        .unwrap_or_else(|_| vec![text.trim()])
}

fn split_forms_inner(mut text: &str) -> Vec<&str> {
    let mut arguments = Vec::new();
    while let Some(index) = form_separator(text, &[',']) {
        arguments.push(text[..index].trim());
        text = &text[index + 1..];
    }
    arguments.push(text.trim());
    arguments
}

pub(crate) fn first_form_separator(text: &str) -> Option<usize> {
    if text.trim_start().starts_with('"') {
        first_separator(text)
    } else {
        form_separator(text, &[','])
    }
}

pub(crate) fn split_form_first(text: &str) -> Vec<&str> {
    let Some(index) = first_form_separator(text) else {
        return vec![text.trim()];
    };
    let mut arguments = vec![text[..index].trim()];
    arguments.extend(split(&text[index + 1..]));
    arguments
}

pub(crate) fn split_formed_call(text: &str) -> (&str, Vec<&str>) {
    let text = text.trim();
    let Some(index) = form_separator(text, &['(', ',']) else {
        return (text, Vec::new());
    };
    let tail = &text[index..];
    if tail.starts_with('(') && !tail.ends_with(')') {
        return (text, Vec::new());
    }
    let mut arguments = if tail.starts_with('(') && tail.ends_with(')') {
        let inner = &tail[1..tail.len() - 1];
        if inner.trim().is_empty() {
            Vec::new()
        } else {
            split(inner)
        }
    } else {
        split(&tail[1..])
    };
    if arguments.last().is_some_and(|argument| argument.is_empty()) {
        arguments.pop();
    }
    (text[..index].trim(), arguments)
}

pub(crate) fn split_formed_goto(text: &str) -> &str {
    let text = text.trim();
    form_separator(text, &['(', '[', ',']).map_or(text, |index| text[..index].trim())
}

pub(crate) fn split(text: &str) -> Vec<&str> {
    crate::form::with_form_scan_budget(text, || split_inner(text))
        .unwrap_or_else(|_| vec![text.trim()])
}

fn split_inner(text: &str) -> Vec<&str> {
    let mut arguments = Vec::new();
    let mut start = 0;
    for index in TopLevelSeparatorScanner::new(text, ',') {
        arguments.push(text[start..index].trim());
        start = index + 1;
    }
    arguments.push(text[start..].trim());
    arguments
}

pub(crate) fn form_string_end(text: &str, start: usize) -> Option<usize> {
    crate::form::with_form_scan_budget(text, || {
        scan_form_boundary(text, FormBoundaryKey::String(start))
    })
    .ok()
    .flatten()
}

pub(crate) fn form_expression_end(text: &str, start: usize, close: char) -> Option<usize> {
    crate::form::with_form_scan_budget(text, || {
        scan_form_boundary(text, FormBoundaryKey::Expression(start, close))
    })
    .ok()
    .flatten()
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum FormBoundaryKey {
    String(usize),
    Expression(usize, char),
}

enum FormBoundaryState {
    String(char),
    Expression {
        close: char,
        depth: u32,
        quote: Option<char>,
        escaped: bool,
    },
}

struct FormBoundary {
    key: FormBoundaryKey,
    cursor: usize,
    state: FormBoundaryState,
}

impl FormBoundary {
    fn new(text: &str, key: FormBoundaryKey) -> Option<Self> {
        let (cursor, state) = match key {
            FormBoundaryKey::String(start) => {
                let delimiter = text.get(start + 1..)?.chars().next()?;
                (
                    start + 1 + delimiter.len_utf8(),
                    FormBoundaryState::String(delimiter),
                )
            }
            FormBoundaryKey::Expression(start, close) => (
                start,
                FormBoundaryState::Expression {
                    close,
                    depth: 0,
                    quote: None,
                    escaped: false,
                },
            ),
        };
        Some(Self { key, cursor, state })
    }

    fn resume(&mut self, result: Option<usize>) {
        match self.state {
            FormBoundaryState::String(_) => {
                self.cursor = result.map_or(self.cursor + 1, |end| end + 1);
            }
            FormBoundaryState::Expression { .. } => {
                self.cursor = result.unwrap_or(self.cursor + 1);
            }
        }
    }
}

fn scan_form_boundary(text: &str, key: FormBoundaryKey) -> Option<usize> {
    use std::collections::HashSet;

    let mut frames: smallvec::SmallVec<[FormBoundary; 8]> =
        smallvec::smallvec![FormBoundary::new(text, key)?];
    let mut failed = HashSet::new();
    loop {
        if !crate::form::spend_form_scan_work(1) {
            return None;
        }
        let frame = frames.last_mut()?;
        let rest = &text[frame.cursor..];
        let mut child = None;
        let completed = if rest.is_empty() {
            Some(None)
        } else {
            let value = rest.chars().next()?;
            match &mut frame.state {
                FormBoundaryState::String(delimiter) if value == *delimiter => {
                    Some(Some(frame.cursor + value.len_utf8()))
                }
                FormBoundaryState::String(_) if value == '\\' => {
                    if rest.starts_with("\\@")
                        && let Some(end) = crate::form::form_ternary_end(text, frame.cursor)
                    {
                        frame.cursor = end;
                    } else {
                        frame.cursor += value.len_utf8();
                        if let Some(escaped) = text[frame.cursor..].chars().next() {
                            frame.cursor += escaped.len_utf8();
                        }
                    }
                    None
                }
                FormBoundaryState::String(_) if matches!(value, '%' | '{') => {
                    let close = if value == '%' { '%' } else { '}' };
                    child = Some(FormBoundaryKey::Expression(frame.cursor + 1, close));
                    None
                }
                FormBoundaryState::String(_) => {
                    frame.cursor += value.len_utf8();
                    None
                }
                FormBoundaryState::Expression {
                    close,
                    depth,
                    quote,
                    escaped,
                } => {
                    if quote.is_none() && rest.starts_with("\\@") {
                        if let Some(end) = crate::form::form_ternary_end(text, frame.cursor) {
                            frame.cursor = end;
                            None
                        } else {
                            Some(None)
                        }
                    } else if quote.is_none() && (rest.starts_with("@\"") || rest.starts_with("@'"))
                    {
                        child = Some(FormBoundaryKey::String(frame.cursor));
                        None
                    } else if quote.is_none() && value == *close && *depth == 0 {
                        Some(Some(frame.cursor))
                    } else {
                        if let Some(delimiter) = quote {
                            if *escaped {
                                *escaped = false;
                            } else if value == '\\' {
                                *escaped = true;
                            } else if value == *delimiter {
                                *quote = None;
                            }
                        } else {
                            match value {
                                '"' | '\'' => *quote = Some(value),
                                '(' | '[' => *depth += 1,
                                ')' | ']' => *depth = depth.saturating_sub(1),
                                _ => {}
                            }
                        }
                        frame.cursor += value.len_utf8();
                        None
                    }
                }
            }
        };
        if let Some(key) = child {
            if failed.contains(&key) {
                frame.resume(None);
            } else {
                frames.push(FormBoundary::new(text, key)?);
            }
        } else if let Some(result) = completed {
            let done = frames.pop()?;
            if let Some(parent) = frames.last_mut() {
                if result.is_none() {
                    failed.insert(done.key);
                }
                parent.resume(result);
            } else {
                return result;
            }
        }
    }
}

pub(crate) fn first_separator(text: &str) -> Option<usize> {
    crate::form::with_form_scan_budget(text, || TopLevelSeparatorScanner::new(text, ',').next())
        .ok()
        .flatten()
}

pub(crate) fn split_top_level_once(text: &str, separator: char) -> Option<(&str, &str)> {
    let index = TopLevelSeparatorScanner::new(text, separator).next()?;
    Some((&text[..index], &text[index + separator.len_utf8()..]))
}

struct TopLevelSeparatorScanner<'a> {
    text: &'a str,
    cursor: usize,
    depth: u32,
    separator: char,
    quote: Option<char>,
    escaped: bool,
}

impl<'a> TopLevelSeparatorScanner<'a> {
    fn new(text: &'a str, separator: char) -> Self {
        Self {
            text,
            cursor: 0,
            depth: 0,
            separator,
            quote: None,
            escaped: false,
        }
    }
}

impl Iterator for TopLevelSeparatorScanner<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        while self.cursor < self.text.len() {
            let rest = &self.text[self.cursor..];
            if self.quote.is_none()
                && (rest.starts_with("@\"") || rest.starts_with("@'"))
                && let Some(end) = form_string_end(self.text, self.cursor)
            {
                self.cursor = end;
                continue;
            }
            if self.quote.is_none()
                && rest.starts_with("\\@")
                && let Some(end) = crate::form::form_ternary_end(self.text, self.cursor)
            {
                self.cursor = end;
                continue;
            }
            let index = self.cursor;
            let ch = rest.chars().next().expect("character boundary");
            self.cursor += ch.len_utf8();
            if let Some(delimiter) = self.quote {
                if self.escaped {
                    self.escaped = false;
                } else if ch == '\\' {
                    self.escaped = true;
                } else if ch == delimiter {
                    self.quote = None;
                }
                continue;
            }
            match ch {
                '"' | '\'' => self.quote = Some(ch),
                '(' => self.depth += 1,
                ')' => self.depth = self.depth.saturating_sub(1),
                value if value == self.separator && self.depth == 0 => return Some(index),
                _ => {}
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scans_nested_form_boundaries_without_recursive_revisits() {
        let malformed = "@\"{@'{".repeat(1_024);
        assert_eq!(super::form_string_end(&malformed, 0), None);

        let mut nested = "0".to_owned();
        for index in 0..1_024 {
            nested = if index % 2 == 0 {
                format!("@\"{{{nested}}}\"")
            } else {
                format!("@'{{{nested}}}'")
            };
        }
        assert_eq!(super::form_string_end(&nested, 0), Some(nested.len()));

        let mut nested = "x".to_owned();
        for _ in 0..200 {
            nested = format!("@\"{{\\@ 1 ? {nested} # z \\@}}\"");
        }
        assert_eq!(super::form_string_end(&nested, 0), Some(nested.len()));
        for _ in 200..512 {
            nested = format!("@\"{{\\@ 1 ? {nested} # z \\@}}\"");
        }
        assert_eq!(super::form_string_end(&nested, 0), None);
    }

    #[test]
    fn splits_form_fields_outside_expressions_and_conditional_branches() {
        assert_eq!(
            super::split_forms("TOKEN{DEPTH,5}, %NAME,8%, \\@ 1 ? a,b # c,d\\@"),
            ["TOKEN{DEPTH,5}", "%NAME,8%", "\\@ 1 ? a,b # c,d\\@"]
        );
        assert_eq!(
            super::split_form_first("TOKEN{DEPTH,5}, FLAG, FN(1, 2)"),
            ["TOKEN{DEPTH,5}", "FLAG", "FN(1, 2)"]
        );
        assert_eq!(
            super::split_form_first("\"a,b\", FLAG"),
            ["\"a,b\"", "FLAG"]
        );
        assert_eq!(
            super::split_form_first("\"a,b\" + TOSTR(MAX(1,2)), FLAG"),
            ["\"a,b\" + TOSTR(MAX(1,2))", "FLAG"]
        );
        assert_eq!(
            super::split_formed_call("TOKEN{DEPTH,5}, FLAG"),
            ("TOKEN{DEPTH,5}", vec!["FLAG"])
        );
        for name in ["\"A,B\"", "'A,B'", "@\"A,B\"", "@'A,B'"] {
            let text = format!("{name}, 1, 255");
            assert_eq!(super::split_forms(&text), [name, "1", "255"]);
            assert_eq!(super::split_formed_call(&text), (name, vec!["1", "255"]));
            assert_eq!(super::split_form_first(&text), [name, "1", "255"]);
        }
    }

    #[test]
    fn splits_only_top_level_commas() {
        assert_eq!(
            super::split("A, FUNC(1, \"x,y\"), 'z,z',"),
            ["A", "FUNC(1, \"x,y\")", "'z,z'", ""]
        );
        assert_eq!(
            super::split(r#"A, \@ FLAG ? "yes, comma" # "no, comma"\@, B"#),
            ["A", r#"\@ FLAG ? "yes, comma" # "no, comma"\@"#, "B"]
        );
    }

    #[test]
    fn keeps_nested_quotes_inside_form_string_arguments() {
        assert_eq!(
            super::split("1, @\"「%TEXTR(\"line\")%」\", 2"),
            ["1", "@\"「%TEXTR(\"line\")%」\"", "2"]
        );
    }

    #[test]
    fn finds_printv_separator_after_nested_form_string() {
        let text = "@\"%STRFORM(\"x,y\")%\", 1";
        let separator = super::first_separator(text).expect("PRINTV separator");
        assert_eq!(&text[..separator], "@\"%STRFORM(\"x,y\")%\"");
    }

    #[test]
    fn finds_separator_after_form_ternary() {
        let text = r#"\@ FLAG ? "yes, comma" # "no, comma"\@, 1"#;
        let separator = super::first_separator(text).expect("form separator");
        assert_eq!(
            &text[..separator],
            r#"\@ FLAG ? "yes, comma" # "no, comma"\@"#
        );
    }
}
