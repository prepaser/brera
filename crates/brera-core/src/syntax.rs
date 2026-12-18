pub use brera_model::{
    DECLARATION_ATTRIBUTES, DECLARATION_LIMITS, DeclarationAttributeSpec, DeclarationLimitsSpec,
    DeclarationScope, MACRO_DIRECTIVES, MacroDirectiveSpec, OPERATORS, OperatorAssociativity,
    OperatorSpec, PREPROCESSOR_CONTROLS, PreprocessorArgument, PreprocessorControlKind,
    PreprocessorControlSpec, SYNTAX_DIRECTIVES, SyntaxDirectiveScope, SyntaxDirectiveSpec,
    declaration_attribute, macro_directive, operator, preprocessor_control, syntax_directive,
};

pub(crate) fn split_unquoted_once(text: &str, needle: char) -> Option<(&str, &str)> {
    let mut quote = None;
    let mut escaped = false;
    for (index, value) in text.char_indices() {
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
        } else if value == needle {
            return Some((&text[..index], &text[index + value.len_utf8()..]));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::split_unquoted_once;

    #[test]
    fn split_unquoted_once_respects_quotes_and_escapes() {
        assert_eq!(
            split_unquoted_once(r#""a,b", c"#, ','),
            Some((r#""a,b""#, " c"))
        );
        assert_eq!(
            split_unquoted_once(r#""a\"b", c"#, ','),
            Some((r#""a\"b""#, " c"))
        );
    }
}
