pub(crate) use brera_core::{BuiltinError, format_integer_era, to_full_width};

use brera_core::{Value, builtin_id, evaluate_pure_builtin};

pub(crate) fn evaluate(id: u32, args: &[Value]) -> Result<Option<Value>, BuiltinError> {
    if let Some(value) = evaluate_pure_builtin(id, args)? {
        return Ok(Some(value));
    }
    if id != builtin_id::HTML_TOPLAINTEXT {
        return Ok(None);
    }
    if args.len() != 1 {
        return Err(BuiltinError {
            code: "E_BUILTIN_ARITY",
            message: format!(
                "HTML_TOPLAINTEXT expects 1..=1 arguments, got {}",
                args.len()
            ),
        });
    }
    crate::html::to_plain_text_era(&args[0].as_era_string()).map(|value| Some(Value::Text(value)))
}

#[cfg(test)]
mod tests {
    use super::evaluate;
    use brera_core::{EraString, Value, builtin_id};

    #[test]
    fn html_to_plain_text_preserves_raw_utf16_input() {
        let input = Value::Text(EraString::from_utf16([b'A' as u16, 0xd800, b'B' as u16]));
        let output = evaluate(builtin_id::HTML_TOPLAINTEXT, &[input])
            .unwrap()
            .unwrap();
        assert_eq!(
            output.as_era_string().to_utf16(),
            [b'A' as u16, 0xd800, b'B' as u16]
        );
    }
}
