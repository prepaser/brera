use crate::{ProgramSource, SourceId, Span, strip_comment};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LexedLine {
    pub text: String,
    pub span: Span,
}

#[derive(Default)]
pub(crate) struct Lexer;

impl Lexer {
    pub fn lex(&self, source: SourceId, file: &ProgramSource) -> Vec<LexedLine> {
        let mut lines = Vec::new();
        let bytes = file.text.as_bytes();
        let mut start = 0;
        let mut index = 0;
        let mut line = 0_u32;
        while index <= bytes.len() {
            let end = index == bytes.len() || bytes[index] == b'\r' || bytes[index] == b'\n';
            if !end {
                index += 1;
                continue;
            }
            let raw = &file.text[start..index];
            let cleaned = strip_line_comment(raw);
            let text = if preserves_print_whitespace(raw) {
                trim_ascii_start(cleaned)
            } else {
                trim_ascii_start(cleaned).trim_end_matches([' ', '\t'])
            };
            if !text.is_empty() {
                lines.push(LexedLine {
                    text: text.to_owned(),
                    span: Span::line(source, line + 1, raw.len()),
                });
            }
            line += 1;
            if index < bytes.len() && bytes[index] == b'\r' && bytes.get(index + 1) == Some(&b'\n')
            {
                index += 1;
            }
            index += 1;
            start = index;
        }
        lines
    }
}

fn trim_ascii_start(line: &str) -> &str {
    line.trim_start_matches([' ', '\t'])
}

fn preserves_print_whitespace(line: &str) -> bool {
    let trimmed = line.trim_start();
    let split = trimmed
        .char_indices()
        .find(|(_, value)| value.is_whitespace() || *value == '　')
        .map(|(index, _)| index)
        .unwrap_or(trimmed.len());
    let command = trimmed[..split].to_uppercase();
    let payload = trimmed[split..].trim_start();
    crate::commands::print::standard(&command).is_some_and(|spec| {
        matches!(
            spec.argument,
            crate::commands::print::PrintArgument::Literal
                | crate::commands::print::PrintArgument::Form
        ) && !payload.starts_with(['"', '\''])
            && !payload.starts_with("@\"")
            && !payload.starts_with("@'")
    })
}

pub(crate) fn strip_line_comment(line: &str) -> &str {
    let trimmed = line.trim_start();
    let split = trimmed
        .char_indices()
        .find(|(_, value)| value.is_whitespace() || *value == '　')
        .map(|(index, _)| index)
        .unwrap_or(trimmed.len());
    let command = trimmed[..split].to_uppercase();
    let literal_print = crate::commands::print::standard(&command).is_some_and(|spec| {
        matches!(
            spec.argument,
            crate::commands::print::PrintArgument::Literal
                | crate::commands::print::PrintArgument::Form
        )
    });
    let payload = trimmed[split..].trim_start();
    let quoted_payload = payload.starts_with('"')
        || payload.starts_with('\'')
        || payload.starts_with("@\"")
        || payload.starts_with("@'");
    if literal_print && !quoted_payload {
        line
    } else {
        strip_comment(line)
    }
}

#[cfg(test)]
mod tests {
    use crate::ProgramSource;

    #[test]
    fn preserves_non_ascii_whitespace_in_assignment_payloads() {
        let source = ProgramSource {
            path: "ERB/MAP.ERB".into(),
            text: "\t@TEST\n\tMAP = \u{3000}\u{200b}■\u{3000} \t\n".into(),
            layer: 0,
        };
        let lines = super::Lexer.lex(0, &source);
        assert_eq!(lines[1].text, "MAP = \u{3000}\u{200b}■\u{3000}");
    }

    #[test]
    fn normalizes_lines_without_losing_source_spans() {
        let source = ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "  @TEST\r\nPRINT \"a;b\" ; comment\rARG++\n".into(),
            layer: 0,
        };
        let lines = super::Lexer.lex(3, &source);
        assert_eq!(lines[0].text, "@TEST");
        assert_eq!(lines[0].span.source, 3);
        assert_eq!(lines[0].span.line, 1);
        assert_eq!(lines[1].text, "PRINT \"a;b\"");
        assert_eq!(lines[1].span.line, 2);
        assert_eq!(lines[2].text, "ARG++");
        assert_eq!(lines[2].span.line, 3);
    }

    #[test]
    fn preserves_literal_print_semicolons_without_changing_expression_comments() {
        let source = ProgramSource {
            path: "ERB/PRINT.ERB".into(),
            text: "@TEST\nPRINT ;;;\nPRINTFORM foo;bar\nPRINT \"a;b\"; comment\nPRINTVL 1; comment\nX = 1; comment\n".into(),
            layer: 0,
        };
        let lines = super::Lexer.lex(0, &source);
        assert_eq!(lines[1].text, "PRINT ;;;");
        assert_eq!(lines[2].text, "PRINTFORM foo;bar");
        assert_eq!(lines[3].text, "PRINT \"a;b\"");
        assert_eq!(lines[4].text, "PRINTVL 1");
        assert_eq!(lines[5].text, "X = 1");
    }

    #[test]
    fn preserves_trailing_whitespace_for_unquoted_print_literals() {
        let source = ProgramSource {
            path: "ERB/PRINT.ERB".into(),
            text:
                "@TEST\nPRINTFORM  (value)  \nPRINT   \nPRINTVL 1   \nPRINT \"value\" ; comment\n"
                    .into(),
            layer: 0,
        };
        let lines = super::Lexer.lex(0, &source);
        assert_eq!(lines[0].text, "@TEST");
        assert_eq!(lines[1].text, "PRINTFORM  (value)  ");
        assert_eq!(lines[2].text, "PRINT   ");
        assert_eq!(lines[3].text, "PRINTVL 1");
        assert_eq!(lines[4].text, "PRINT \"value\"");
    }
}
