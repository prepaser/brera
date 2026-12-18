use crate::{
    Compiler, ExprOp, Instruction, Span,
    commands::print::{PrintArgument, PrintSpec},
};

use super::data_block::DataBlockOwner;

impl Compiler {
    pub(super) fn compile_print_data(
        &mut self,
        spec: PrintSpec,
        lines: &[crate::hir::HirLine],
        start: usize,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) -> Result<Option<usize>, ()> {
        let target = if argument.is_empty() {
            None
        } else {
            Some(self.target(argument, span).ok_or(())?)
        };
        let block = self.compile_data_block(lines, start, DataBlockOwner::Print);
        if block.end.is_none() {
            self.diagnose_unclosed_data_block(DataBlockOwner::Print, span);
        }
        code.push(Instruction::PrintData(Box::new(
            crate::PrintDataInstruction {
                target,
                choices: block.choices,
                newline: spec.newline,
                wait: spec.wait,
                kana: spec.kana,
                default_color: spec.default_color,
                span,
            },
        )));
        Ok(block.end)
    }

    pub(super) fn compile_standard_print(
        &mut self,
        spec: PrintSpec,
        argument: &str,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let values = match spec.argument {
            PrintArgument::Literal => Some(vec![smallvec::smallvec![ExprOp::String(
                self.strings.intern(argument)
            )]]),
            PrintArgument::Expression(_) => self.expr(argument, span).map(|value| vec![value]),
            PrintArgument::Expressions(_) if argument.trim().is_empty() => Some(Vec::new()),
            PrintArgument::Expressions(_) => split_printv_arguments(argument)
                .into_iter()
                .map(|value| match value {
                    PrintValue::Literal(value) => {
                        Some(smallvec::smallvec![self.printv_literal(&value)])
                    }
                    PrintValue::Expression(value) => self.expr(value, span),
                })
                .collect::<Option<Vec<_>>>(),
            PrintArgument::Form => self.form(argument, span).map(|value| vec![value]),
            PrintArgument::DynamicForm => self.expr(argument, span).map(|value| {
                vec![smallvec::smallvec![ExprOp::Builtin(Box::new(
                    crate::BuiltinExpr {
                        builtin: crate::builtin_id::STRFORM,
                        arguments: vec![value],
                    }
                ))]]
            }),
        };
        if let Some(values) = values {
            if spec.debug {
                let value = values
                    .into_iter()
                    .next()
                    .expect("debug print always compiles one value");
                code.push(Instruction::DebugPrint {
                    value,
                    newline: spec.newline,
                    span,
                });
            } else if spec.single {
                code.push(Instruction::PrintSingle {
                    values,
                    value_type: spec.argument.value_type(),
                    kana: spec.kana,
                    default_color: spec.default_color,
                    span,
                });
            } else if matches!(spec.argument, PrintArgument::Expressions(_)) {
                code.push(Instruction::PrintValues {
                    values,
                    newline: spec.newline,
                    kana: spec.kana,
                    default_color: spec.default_color,
                    span,
                });
            } else if let Some(value) = values.into_iter().next() {
                code.push(Instruction::Print {
                    value,
                    value_type: spec.argument.value_type(),
                    plain: spec.plain,
                    newline: spec.newline,
                    column: spec.column,
                    kana: spec.kana,
                    default_color: spec.default_color,
                    span,
                });
            }
        }
        if spec.wait {
            code.push(Instruction::Wait {
                any_key: false,
                force: false,
                span,
            });
        }
    }

    fn printv_literal(&mut self, value: &str) -> ExprOp {
        let id = self.strings.intern(value);
        if self.expr_binding_options().translations_enabled {
            ExprOp::LiteralString(id)
        } else {
            ExprOp::String(id)
        }
    }
}

enum PrintValue<'a> {
    Literal(String),
    Expression(&'a str),
}

fn split_printv_arguments(text: &str) -> Vec<PrintValue<'_>> {
    let mut values = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let trimmed = rest.trim_start();
        if let Some(literal) = trimmed.strip_prefix('\'') {
            let (value, tail) = split_comma_literal(literal);
            values.push(PrintValue::Literal(decode_comma_literal(value)));
            rest = tail;
            continue;
        }
        let split = crate::argument::first_separator(rest).unwrap_or(rest.len());
        values.push(PrintValue::Expression(rest[..split].trim()));
        rest = if split == rest.len() {
            ""
        } else {
            &rest[split + 1..]
        };
    }
    values
}

pub(crate) fn split_comma_literal(text: &str) -> (&str, &str) {
    comma_index(text).map_or((text, ""), |index| (&text[..index], &text[index + 1..]))
}

fn comma_index(text: &str) -> Option<usize> {
    let mut escaped = false;
    for (index, value) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if value == '\\' {
            escaped = true;
        } else if value == ',' {
            return Some(index);
        }
    }
    None
}

fn closed_html_expression(text: &str) -> bool {
    let mut escaped = false;
    for (index, value) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if value == '\\' {
            escaped = true;
        } else if value == '\'' {
            let tail = text[index + 1..].trim_start();
            return tail.is_empty()
                || tail.starts_with([
                    ',', ';', '+', '-', '*', '/', '%', '&', '|', '^', '?', '#', '<', '>', '=', '!',
                ]);
        }
    }
    false
}

fn literal_argument_start(text: &str, quote: usize) -> Option<(bool, usize)> {
    let command_end = text
        .trim_start()
        .find(|value: char| value.is_whitespace() || value == '　')?;
    let command_start = text.len() - text.trim_start().len();
    let command = &text[command_start..command_start + command_end];
    let html = command.eq_ignore_ascii_case("HTML_PRINT");
    let printv = command
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("PRINTV"));
    let single_v = command
        .get(..11)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("PRINTSINGLEV"));
    if !(printv || single_v || html) {
        return None;
    }
    let mut argument_start = command_start + command_end;
    let mut depth = 0_u32;
    let mut double_quote = false;
    let mut single_quote = false;
    let mut escaped = false;
    let mut cursor = argument_start;
    while cursor < quote {
        let value = text[cursor..].chars().next()?;
        let next = cursor + value.len_utf8();
        if !double_quote
            && !single_quote
            && depth == 0
            && value == '\''
            && text[argument_start..cursor].trim().is_empty()
            && let Some(index) = comma_index(&text[next..])
        {
            cursor = next + index + 1;
            argument_start = cursor;
            continue;
        }
        if double_quote || single_quote {
            if escaped {
                escaped = false;
            } else if value == '\\' {
                escaped = true;
            } else if (double_quote && value == '"') || (single_quote && value == '\'') {
                double_quote = false;
                single_quote = false;
            }
        } else {
            match value {
                '"' => double_quote = true,
                '\'' => single_quote = true,
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => argument_start = next,
                _ => {}
            }
        }
        cursor = next;
    }
    let argument = text.get(argument_start..quote)?;
    (depth == 0 && argument.trim().is_empty()).then_some((html, argument_start))
}

pub(crate) fn decode_comma_literal(text: &str) -> String {
    let mut value = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(escaped) = chars.next() {
                value.push(match escaped {
                    's' => ' ',
                    'S' => '　',
                    't' => '\t',
                    'n' => '\n',
                    other => other,
                });
            }
        } else {
            value.push(ch);
        }
    }
    value
}

pub(crate) fn comma_literal_at(text: &str, quote: usize) -> Option<usize> {
    let (html, _) = literal_argument_start(text, quote)?;
    let literal = &text[quote + '\''.len_utf8()..];
    if html && closed_html_expression(literal) {
        return None;
    }
    let Some(index) = comma_index(literal) else {
        return Some(text.len());
    };
    Some(quote + '\''.len_utf8() + index + 1)
}

pub(crate) fn comma_literal_argument(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start();
    let literal = text.strip_prefix('\'')?;
    if closed_html_expression(literal) {
        return None;
    }
    let (value, tail) = split_comma_literal(literal);
    Some((decode_comma_literal(value), tail))
}

#[cfg(test)]
mod tests {
    use super::{PrintValue, comma_literal_argument, comma_literal_at, split_printv_arguments};

    #[test]
    fn splits_printv_apostrophe_literals_at_commas() {
        let values = split_printv_arguments("'LV, ABL:욕망, '(, ABL:욕망 * 2, ')");
        assert_eq!(values.len(), 5);
        assert!(matches!(values[0], PrintValue::Literal(ref value) if value == "LV"));
        assert!(matches!(values[1], PrintValue::Expression("ABL:욕망")));
        assert!(matches!(values[2], PrintValue::Literal(ref value) if value == "("));
        assert!(matches!(values[3], PrintValue::Expression("ABL:욕망 * 2")));
        assert!(matches!(values[4], PrintValue::Literal(ref value) if value == ")"));
    }

    #[test]
    fn keeps_expression_function_commas_nested() {
        let values = split_printv_arguments("FUNC(1, \"a,b\"), ' done");
        assert_eq!(values.len(), 2);
        assert!(matches!(
            values[0],
            PrintValue::Expression("FUNC(1, \"a,b\")")
        ));
        assert!(matches!(values[1], PrintValue::Literal(ref value) if value == " done"));
    }

    #[test]
    fn decodes_printv_literal_escapes_without_consuming_escaped_commas() {
        let values = split_printv_arguments(r#"'a\,b\s\S\t\r\\, 7"#);
        assert!(
            matches!(values[0], PrintValue::Literal(ref value) if value == "a,b \u{3000}\tr\\")
        );
        assert!(matches!(values[1], PrintValue::Expression("7")));
    }

    #[test]
    fn keeps_closed_html_literals_on_the_expression_path() {
        assert!(comma_literal_argument("'<b>x</b>, 1").is_some());
        assert!(comma_literal_argument("'<b>x</b>'").is_none());
        assert!(comma_literal_argument("'<b>x</b>', 1").is_none());
        assert!(comma_literal_argument("'<b>x</b>' , 1").is_none());
        assert!(comma_literal_argument("'<b>x</b>' + \"tail\"").is_none());
        assert_eq!(
            comma_literal_argument("'It's red; blue"),
            Some(("It's red; blue".into(), ""))
        );
    }

    #[test]
    fn recognizes_only_top_level_print_literal_arguments() {
        let line = "PRINTVL FUNC('x', 2), 'tail";
        let quotes = line
            .match_indices('\'')
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let nested = quotes[0];
        let top_level = quotes[2];
        assert!(comma_literal_at(line, nested).is_none());
        assert_eq!(comma_literal_at(line, top_level), Some(line.len()));
        assert_eq!(comma_literal_at("PRINTVL 'terminal; text", 8), Some(23));

        let line = "PRINTVL FUNC('(', 2), 'tail";
        let top_level = line
            .match_indices('\'')
            .map(|(index, _)| index)
            .nth(2)
            .unwrap();
        assert_eq!(comma_literal_at(line, top_level), Some(line.len()));
        assert_eq!(
            comma_literal_at("printvl 'terminal; text", 8),
            Some("printvl 'terminal; text".len())
        );
    }

    #[test]
    fn ignores_non_print_commands_with_multibyte_names() {
        for line in [
            "ART_名称:0 '= \"x\"; comment",
            "キャラ名:0 '= \"x\"; comment",
        ] {
            let quote = line.find('\'').expect("assignment quote");
            assert_eq!(comma_literal_at(line, quote), None, "{line}");
        }
    }
}
