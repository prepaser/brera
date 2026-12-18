use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

use unicode_normalization::UnicodeNormalization;

use crate::{BUILTINS, Value, builtin_id, color_from_name};

#[derive(Debug)]
pub struct BuiltinError {
    pub code: &'static str,
    pub message: String,
}

pub fn evaluate(id: u32, args: &[Value]) -> Result<Option<Value>, BuiltinError> {
    let Some(name) = BUILTINS
        .get(id as usize)
        .filter(|spec| spec.id == id)
        .map(|spec| spec.name)
    else {
        return Ok(None);
    };
    let int = |index: usize| args.get(index).map_or(0, Value::as_int);
    let string = |index: usize| args.get(index).map_or_else(String::new, Value::as_string);
    let arity = |min: usize, max: usize| {
        (min..=max)
            .contains(&args.len())
            .then_some(())
            .ok_or_else(|| BuiltinError {
                code: "E_BUILTIN_ARITY",
                message: format!("{name} expects {min}..={max} arguments, got {}", args.len()),
            })
    };
    let value = match id {
        builtin_id::ALLSAMES | builtin_id::GROUPMATCH | builtin_id::NOSAMES => {
            arity(2, usize::MAX)?;
            same_types(name, args)?;
            if id == builtin_id::ALLSAMES {
                Value::Int(i64::from(args[1..].iter().all(|value| value == &args[0])))
            } else if id == builtin_id::GROUPMATCH {
                Value::Int(args[1..].iter().filter(|value| *value == &args[0]).count() as i64)
            } else {
                let mut seen = HashSet::new();
                Value::Int(i64::from(args.iter().all(|value| seen.insert(value))))
            }
        }
        builtin_id::ABS => {
            arity(1, 1)?;
            Value::Int(int(0).checked_abs().ok_or_else(|| BuiltinError {
                code: "E_INTEGER_RANGE",
                message: "ABS overflow".into(),
            })?)
        }
        builtin_id::SIGN => {
            arity(1, 1)?;
            Value::Int(int(0).signum())
        }
        builtin_id::CBRT | builtin_id::SQRT => {
            arity(1, 1)?;
            if int(0) < 0 {
                return Err(BuiltinError {
                    code: "E_BUILTIN_RANGE",
                    message: format!("{name} argument must be non-negative"),
                });
            }
            let value = if id == builtin_id::CBRT {
                (int(0) as f64).powf(1.0 / 3.0)
            } else {
                (int(0) as f64).sqrt()
            };
            Value::Int(value as i64)
        }
        builtin_id::LOG | builtin_id::LOG10 => {
            arity(1, 1)?;
            if int(0) <= 0 {
                return Err(BuiltinError {
                    code: "E_BUILTIN_RANGE",
                    message: format!("{name} argument must be positive"),
                });
            }
            let value = if id == builtin_id::LOG {
                (int(0) as f64).ln()
            } else {
                (int(0) as f64).log10()
            };
            Value::Int(checked_float_to_int(name, value)?)
        }
        builtin_id::EXPONENT => {
            arity(1, 1)?;
            Value::Int(checked_float_to_int(name, (int(0) as f64).exp())?)
        }
        builtin_id::POWER => {
            arity(2, 2)?;
            Value::Int(checked_float_to_int(
                name,
                (int(0) as f64).powf(int(1) as f64),
            )?)
        }
        builtin_id::MAX | builtin_id::MIN => {
            arity(1, usize::MAX)?;
            let values = args.iter().map(Value::as_int);
            Value::Int(
                if id == builtin_id::MAX {
                    values.max()
                } else {
                    values.min()
                }
                .unwrap_or_default(),
            )
        }
        builtin_id::LIMIT => {
            arity(3, 3)?;
            let value = int(0);
            let minimum = int(1);
            let maximum = int(2);
            Value::Int(if value < minimum {
                minimum
            } else if value > maximum {
                maximum
            } else {
                value
            })
        }
        builtin_id::GETBIT => {
            arity(2, 2)?;
            let bit = int(1);
            if !(0..=63).contains(&bit) {
                return Err(BuiltinError {
                    code: "E_BUILTIN_RANGE",
                    message: "GETBIT bit index must be 0..=63".into(),
                });
            }
            Value::Int((int(0) >> bit) & 1)
        }
        builtin_id::INRANGE => {
            arity(3, 3)?;
            Value::Int(i64::from((int(1)..=int(2)).contains(&int(0))))
        }
        builtin_id::TOINT => {
            arity(1, 1)?;
            let parsed = parse_era_number(&string(0), name)?;
            Value::Int(parsed.unwrap_or_default())
        }
        builtin_id::ISNUMERIC => {
            arity(1, 1)?;
            Value::Int(i64::from(is_era_numeric(&string(0), name)?))
        }
        builtin_id::TOSTR => {
            arity(1, 2)?;
            Value::Text(format_integer_era(
                int(0),
                &args
                    .get(1)
                    .map_or_else(crate::EraString::new, Value::as_era_string),
            )?)
        }
        builtin_id::STRLENSU => {
            arity(1, 1)?;
            Value::Int(args[0].as_era_string().utf16_len() as i64)
        }
        builtin_id::TOUPPER | builtin_id::TOLOWER | builtin_id::TOHALF | builtin_id::TOFULL => {
            arity(1, 1)?;
            let value = args[0].as_era_string();
            Value::Text(transform_era_string(&value, |text| match id {
                builtin_id::TOUPPER => invariant_uppercase(text),
                builtin_id::TOLOWER => invariant_lowercase(text),
                builtin_id::TOHALF => to_half_width(text),
                _ => to_full_width(text),
            }))
        }
        builtin_id::STRCOUNT => {
            arity(2, 2)?;
            let pattern = args[1].as_era_string();
            let count = crate::regex::count_dotnet_utf16(&pattern, &args[0].as_era_string())
                .map_err(|error| regex_compat_builtin_error(name, error))?;
            Value::Int(i64::try_from(count).map_err(|_| BuiltinError {
                code: "E_BUILTIN_RANGE",
                message: format!("{name} match count exceeds integer range"),
            })?)
        }
        builtin_id::REPLACE => {
            arity(3, 3)?;
            let pattern = args[1].as_era_string();
            Value::Text(
                crate::regex::replace_dotnet_utf16(
                    &pattern,
                    &args[0].as_era_string(),
                    &args[2].as_era_string(),
                )
                .map_err(|error| regex_compat_builtin_error(name, error))?,
            )
        }
        builtin_id::COLOR_FROMNAME => {
            arity(1, 1)?;
            let name = string(0);
            if name.eq_ignore_ascii_case("transparent") {
                return Err(BuiltinError {
                    code: "E_COLOR_TRANSPARENT",
                    message: "COLOR_FROMNAME cannot represent Transparent".into(),
                });
            }
            Value::Int(color_from_name(&name).map_or(-1, i64::from))
        }
        builtin_id::COLOR_FROMRGB => {
            arity(3, 3)?;
            if !(0..=255).contains(&int(0))
                || !(0..=255).contains(&int(1))
                || !(0..=255).contains(&int(2))
            {
                return Err(BuiltinError {
                    code: "E_BUILTIN_RANGE",
                    message: "COLOR_FROMRGB components must be 0..=255".into(),
                });
            }
            Value::Int((int(0) << 16) | (int(1) << 8) | int(2))
        }
        builtin_id::CONVERT => {
            arity(2, 2)?;
            let value = int(0);
            Value::string(match int(1) {
                2 => format!("{:b}", value as u64),
                8 => format!("{:o}", value as u64),
                10 => value.to_string(),
                16 => format!("{:x}", value as u64),
                _ => {
                    return Err(BuiltinError {
                        code: "E_BUILTIN_RANGE",
                        message: "CONVERT base must be 2, 8, 10, or 16".into(),
                    });
                }
            })
        }
        builtin_id::ESCAPE => {
            arity(1, 1)?;
            Value::Text(transform_era_string(
                &args[0].as_era_string(),
                regex_escape_dotnet,
            ))
        }
        builtin_id::HTML_ESCAPE => {
            arity(1, 1)?;
            Value::Text(transform_era_string(&args[0].as_era_string(), html_escape))
        }
        builtin_id::HTML_TOPLAINTEXT => return Ok(None),
        builtin_id::CHARATU => {
            arity(2, 2)?;
            let index = int(1);
            let value = args[0].as_era_string();
            let Some(unit) = index
                .try_into()
                .ok()
                .and_then(|index: usize| value.to_utf16().get(index).copied())
            else {
                return Ok(Some(Value::string("")));
            };
            Value::String(crate::EraString::from_utf16([unit]))
        }
        builtin_id::UNICODEBYTE => {
            arity(1, 1)?;
            let value = args[0].as_era_string();
            let first = match &value {
                crate::EraString::Utf8(text) => text.chars().next(),
                // The reference UTF-32 encoder defers a trailing high surrogate with flush=false.
                crate::EraString::Utf16(units)
                    if units.len() == 1 && (0xd800..=0xdbff).contains(&units[0]) =>
                {
                    None
                }
                crate::EraString::Utf16(units) => char::decode_utf16(units.iter().copied())
                    .next()
                    .map(|value| value.unwrap_or(char::REPLACEMENT_CHARACTER)),
            };
            Value::Int(first.ok_or_else(|| BuiltinError {
                code: "E_BUILTIN_RANGE",
                message: "UNICODEBYTE input has no complete code point".into(),
            })? as i64)
        }
        builtin_id::UNICODE => {
            arity(1, 1)?;
            let code = int(0);
            if !(0..=0xffff).contains(&code) {
                return Err(BuiltinError {
                    code: "E_BUILTIN_RANGE",
                    message: "UNICODE code point is outside the BMP".into(),
                });
            }
            Value::Text(crate::EraString::from_utf16(
                if (code < 0x1f && !matches!(code, 0x0a | 0x0d)) || (0x7f..=0x9f).contains(&code) {
                    Vec::new()
                } else {
                    vec![code as u16]
                },
            ))
        }
        builtin_id::ENCODETOUNI => {
            arity(1, 2)?;
            let value = args[0].as_era_string();
            Value::Int(
                utf16_codepoint(&value, int(1))
                    .map_err(|message| BuiltinError {
                        code: "E_ENCODETOUNI_POSITION",
                        message: message.into(),
                    })?
                    .unwrap_or(-1),
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

pub fn invariant_uppercase(value: &str) -> String {
    value.chars().map(invariant_upper).collect()
}

fn invariant_lowercase(value: &str) -> String {
    value.chars().map(invariant_lower).collect()
}

fn invariant_upper(value: char) -> char {
    let point = value as u32;
    match point {
        0x0131 => value,
        0x1f80..=0x1f87 | 0x1f90..=0x1f97 | 0x1fa0..=0x1fa7 => char::from_u32(point + 8).unwrap(),
        0x1fb3 => '\u{1fbc}',
        0x1fc3 => '\u{1fcc}',
        0x1ff3 => '\u{1ffc}',
        0xa7cf | 0xa7d3 | 0xa7d5 => char::from_u32(point - 1).unwrap(),
        0x16ebb..=0x16ed3 => char::from_u32(point - 0x1b).unwrap(),
        _ => simple_case(value, char::to_uppercase),
    }
}

fn invariant_lower(value: char) -> char {
    let point = value as u32;
    match point {
        0xa7ce | 0xa7d2 | 0xa7d4 => char::from_u32(point + 1).unwrap(),
        0x16ea0..=0x16eb8 => char::from_u32(point + 0x1b).unwrap(),
        _ => simple_case(value, char::to_lowercase),
    }
}

fn transform_era_string(
    value: &crate::EraString,
    transform: impl Fn(&str) -> String,
) -> crate::EraString {
    let Some(text) = value.as_str() else {
        let units = value.to_utf16();
        let mut output = Vec::with_capacity(units.len());
        let mut run = String::new();
        let flush = |run: &mut String, output: &mut Vec<u16>| {
            if !run.is_empty() {
                output.extend(transform(run).encode_utf16());
                run.clear();
            }
        };
        let mut index = 0;
        while index < units.len() {
            let unit = units[index];
            if (0xd800..=0xdbff).contains(&unit)
                && units
                    .get(index + 1)
                    .is_some_and(|next| (0xdc00..=0xdfff).contains(next))
            {
                let scalar = 0x1_0000
                    + ((u32::from(unit) - 0xd800) << 10)
                    + (u32::from(units[index + 1]) - 0xdc00);
                run.push(char::from_u32(scalar).expect("valid UTF-16 surrogate pair"));
                index += 2;
            } else if (0xd800..=0xdfff).contains(&unit) {
                flush(&mut run, &mut output);
                output.push(unit);
                index += 1;
            } else {
                run.push(char::from_u32(u32::from(unit)).expect("non-surrogate UTF-16 unit"));
                index += 1;
            }
        }
        flush(&mut run, &mut output);
        return crate::EraString::from_utf16(output);
    };
    crate::EraString::from(transform(text))
}

fn simple_case<I>(value: char, map: impl FnOnce(char) -> I) -> char
where
    I: Iterator<Item = char>,
{
    let mut mapped = map(value);
    let first = mapped.next().unwrap();
    if mapped.next().is_none() {
        first
    } else {
        value
    }
}

fn same_types(name: &str, args: &[Value]) -> Result<(), BuiltinError> {
    if args[1..]
        .iter()
        .any(|value| std::mem::discriminant(value) != std::mem::discriminant(&args[0]))
    {
        return Err(BuiltinError {
            code: "E_BUILTIN_TYPE",
            message: format!("{name} arguments must have the same type"),
        });
    }
    Ok(())
}

fn regex_compat_builtin_error(name: &str, error: crate::regex::ReplaceError) -> BuiltinError {
    match error {
        crate::regex::ReplaceError::Regex(error) => BuiltinError {
            code: "E_BUILTIN_REGEX",
            message: format!("{name} received an invalid regular expression: {error}"),
        },
        crate::regex::ReplaceError::RegexRuntime(error) => BuiltinError {
            code: "E_BUILTIN_REGEX_RUNTIME",
            message: format!("{name} regular expression failed while matching: {error}"),
        },
        crate::regex::ReplaceError::OutputTooLarge => BuiltinError {
            code: "E_BUILTIN_RANGE",
            message: format!("{name} replacement result exceeds 16 MiB"),
        },
        crate::regex::ReplaceError::InvalidPattern(error) => BuiltinError {
            code: "E_BUILTIN_REGEX",
            message: format!("{name} received an invalid regular expression: {error}"),
        },
    }
}

fn html_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        escaped.push_str(match character {
            '&' => "&amp;",
            '>' => "&gt;",
            '<' => "&lt;",
            '"' => "&quot;",
            '\'' => "&apos;",
            _ => {
                escaped.push(character);
                continue;
            }
        });
    }
    escaped
}

pub fn format_integer(value: i64, format: &str) -> Result<String, BuiltinError> {
    if format.is_empty() {
        return Ok(value.to_string());
    }
    let mut characters = format.chars();
    let specifier = characters.next().unwrap_or_default();
    let precision = characters.as_str();
    if matches!(
        specifier,
        'c' | 'C'
            | 'b'
            | 'B'
            | 'd'
            | 'D'
            | 'e'
            | 'E'
            | 'f'
            | 'F'
            | 'g'
            | 'G'
            | 'n'
            | 'N'
            | 'p'
            | 'P'
            | 'r'
            | 'R'
            | 'x'
            | 'X'
    ) && precision
        .chars()
        .all(|character| character.is_ascii_digit())
    {
        let width = if precision.is_empty() {
            if matches!(specifier, 'c' | 'C' | 'f' | 'F' | 'n' | 'N' | 'p' | 'P') {
                2
            } else if matches!(specifier, 'e' | 'E') {
                6
            } else {
                0
            }
        } else {
            precision
                .parse::<usize>()
                .map_err(|_| format_error(format))?
        };
        if width > 999 {
            return Err(format_error(format));
        }
        if matches!(specifier, 'r' | 'R') {
            return Ok(format_general(
                value,
                width,
                if specifier == 'r' { 'g' } else { 'G' },
            ));
        }
        if matches!(specifier, 'b' | 'B') {
            let digits = if value < 0 {
                format!("{:064b}", value as u64)
            } else {
                format!("{:b}", value as u64)
            };
            return Ok(if width > digits.len() {
                format!("{digits:0>width$}")
            } else {
                digits
            });
        }
        if matches!(specifier, 'e' | 'E') {
            return Ok(format_exponential(value, width, specifier));
        }
        if matches!(specifier, 'g' | 'G') {
            return Ok(format_general(value, width, specifier));
        }
        if matches!(specifier, 'c' | 'C' | 'p' | 'P') {
            let mut digits = value.unsigned_abs().to_string();
            if matches!(specifier, 'p' | 'P') && value != 0 {
                digits.push_str("00");
            }
            digits = group_decimal(&digits);
            if width != 0 {
                digits.push('.');
                digits.extend(std::iter::repeat_n('0', width));
            }
            return Ok(if matches!(specifier, 'c' | 'C') {
                if value < 0 {
                    format!("(¤{digits})")
                } else {
                    format!("¤{digits}")
                }
            } else if value < 0 {
                format!("-{digits} %")
            } else {
                format!("{digits} %")
            });
        }
        if matches!(specifier, 'f' | 'F' | 'n' | 'N') {
            let mut digits = value.unsigned_abs().to_string();
            if matches!(specifier, 'n' | 'N') {
                digits = group_decimal(&digits);
            }
            if width != 0 {
                digits.push('.');
                digits.extend(std::iter::repeat_n('0', width));
            }
            if value < 0 {
                digits.insert(0, '-');
            }
            return Ok(digits);
        }
        let (prefix, digits) = if matches!(specifier, 'd' | 'D') {
            (
                if value < 0 { "-" } else { "" },
                value.unsigned_abs().to_string(),
            )
        } else {
            (
                "",
                if specifier == 'x' {
                    format!("{:x}", value as u64)
                } else {
                    format!("{:X}", value as u64)
                },
            )
        };
        return Ok(format!("{prefix}{digits:0>width$}"));
    }
    if specifier.is_ascii_alphabetic()
        && precision
            .chars()
            .all(|character| character.is_ascii_digit())
    {
        return Err(format_error(format));
    }
    format_custom_integer(value, format)
}

pub fn format_integer_era(
    value: i64,
    format: &crate::EraString,
) -> Result<crate::EraString, BuiltinError> {
    let Some(format_text) = format.as_str() else {
        let units = format.to_utf16();
        let mut occupied = HashMap::new();
        let mut index = 0;
        while index < units.len() {
            let unit = units[index];
            if (0xd800..=0xdbff).contains(&unit)
                && units
                    .get(index + 1)
                    .is_some_and(|next| (0xdc00..=0xdfff).contains(next))
            {
                let scalar = 0x1_0000
                    + ((u32::from(unit) - 0xd800) << 10)
                    + (u32::from(units[index + 1]) - 0xdc00);
                occupied.insert(char::from_u32(scalar).unwrap(), ());
                index += 2;
            } else if let Some(character) = char::from_u32(u32::from(unit)) {
                occupied.insert(character, ());
                index += 1;
            } else {
                index += 1;
            }
        }
        let mut marker_units = HashMap::new();
        let mut marker_chars = HashMap::new();
        let mut next_marker = 0xe000;
        let mut normalized = String::new();
        let mut index = 0;
        while index < units.len() {
            let unit = units[index];
            if (0xd800..=0xdbff).contains(&unit)
                && units
                    .get(index + 1)
                    .is_some_and(|next| (0xdc00..=0xdfff).contains(next))
            {
                let scalar = 0x1_0000
                    + ((u32::from(unit) - 0xd800) << 10)
                    + (u32::from(units[index + 1]) - 0xdc00);
                normalized.push(char::from_u32(scalar).unwrap());
                index += 2;
                continue;
            }
            if (0xd800..=0xdfff).contains(&unit) {
                let marker = *marker_units.entry(unit).or_insert_with(|| {
                    loop {
                        let Some(character) = char::from_u32(next_marker) else {
                            break char::REPLACEMENT_CHARACTER;
                        };
                        next_marker += 1;
                        if occupied.insert(character, ()).is_none() {
                            marker_chars.insert(character, unit);
                            break character;
                        }
                    }
                });
                if marker == char::REPLACEMENT_CHARACTER && !marker_chars.contains_key(&marker) {
                    return Err(format_error(&format.to_string_lossy()));
                }
                normalized.push(marker);
            } else {
                normalized.push(char::from_u32(u32::from(unit)).unwrap());
            }
            index += 1;
        }
        let rendered = format_integer(value, &normalized)?;
        let mut output = Vec::new();
        for character in rendered.chars() {
            if let Some(unit) = marker_chars.get(&character) {
                output.push(*unit);
            } else {
                let mut units = [0_u16; 2];
                output.extend_from_slice(character.encode_utf16(&mut units));
            }
        }
        return Ok(crate::EraString::from_utf16(output));
    };
    format_integer(value, format_text).map(crate::EraString::from)
}

fn format_exponential(value: i64, precision: usize, specifier: char) -> String {
    let digits = value.unsigned_abs().to_string();
    let significant = precision + 1;
    let (mut rounded, exponent) = round_significant(&digits, significant);
    if rounded.len() < significant {
        rounded.extend(std::iter::repeat_n(b'0', significant - rounded.len()));
    }
    let mut output = String::with_capacity(significant + 8);
    if value < 0 {
        output.push('-');
    }
    output.push(char::from(rounded[0]));
    if precision != 0 {
        output.push('.');
        output.extend(rounded[1..].iter().map(|digit| char::from(*digit)));
    }
    output.push(specifier);
    output.push('+');
    output.push_str(&format!("{exponent:03}"));
    output
}

fn format_general(value: i64, precision: usize, specifier: char) -> String {
    let digits = value.unsigned_abs().to_string();
    let precision = if precision == 0 { 19 } else { precision };
    if digits.len() <= precision {
        return value.to_string();
    }
    let (rounded, exponent) = round_significant(&digits, precision);
    let mut fractional = rounded[1..].to_vec();
    while fractional.last() == Some(&b'0') {
        fractional.pop();
    }
    let mut output = String::with_capacity(precision + 8);
    if value < 0 {
        output.push('-');
    }
    output.push(char::from(rounded[0]));
    if !fractional.is_empty() {
        output.push('.');
        output.extend(fractional.into_iter().map(char::from));
    }
    output.push(if specifier == 'g' { 'e' } else { 'E' });
    output.push('+');
    output.push_str(&format!("{exponent:02}"));
    output
}

fn round_significant(digits: &str, significant: usize) -> (Vec<u8>, usize) {
    let bytes = digits.as_bytes();
    let mut exponent = bytes.len() - 1;
    let mut rounded = bytes[..bytes.len().min(significant)].to_vec();
    if bytes.get(significant).is_some_and(|digit| *digit >= b'5') {
        let mut index = rounded.len();
        loop {
            if index == 0 {
                rounded.fill(b'0');
                rounded[0] = b'1';
                exponent += 1;
                break;
            }
            index -= 1;
            if rounded[index] != b'9' {
                rounded[index] += 1;
                break;
            }
            rounded[index] = b'0';
        }
    }
    (rounded, exponent)
}

fn format_custom_integer(value: i64, format: &str) -> Result<String, BuiltinError> {
    let sections = split_format_sections(format);
    let section_index = if value < 0 && sections.get(1).is_some_and(|section| !section.is_empty()) {
        1
    } else if value == 0 && sections.get(2).is_some_and(|section| !section.is_empty()) {
        2
    } else {
        0
    };
    let mut section = &sections[section_index];
    let mut automatic_sign = value < 0 && section_index == 0;
    let mut tokens = custom_format_tokens(section);
    let mut effective_value = value;
    if value != 0 && custom_rounds_to_zero(value, &tokens) {
        section = sections
            .get(2)
            .filter(|section| !section.is_empty())
            .unwrap_or(&sections[0]);
        automatic_sign = false;
        effective_value = 0;
        tokens = custom_format_tokens(section);
    }
    if tokens
        .iter()
        .any(|token| matches!(token, FormatToken::Exponent { .. }))
    {
        return format_custom_exponential(effective_value, &tokens, automatic_sign, format);
    }
    let decimal = tokens
        .iter()
        .position(|token| *token == FormatToken::Decimal);
    let integer_end = decimal.unwrap_or(tokens.len());
    let fraction_start = decimal.map_or(tokens.len(), |index| index + 1);
    let integer_tokens = &tokens[..integer_end];
    let fraction_tokens = &tokens[fraction_start..];
    let fraction_precision = fraction_tokens
        .iter()
        .filter(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
        .count();
    let decimal_shift = tokens.iter().fold(0_i32, |shift, token| {
        shift
            + match token {
                FormatToken::Percent => 2,
                FormatToken::PerMille => 3,
                FormatToken::Scale => -3,
                _ => 0,
            }
    });
    let decimal_shift = if effective_value == 0 {
        decimal_shift.min(0)
    } else {
        decimal_shift
    };
    let (mut digits, fraction) = scaled_fixed_digits(
        &effective_value.unsigned_abs().to_string(),
        decimal_shift,
        fraction_precision,
    );
    if digits == b"0" && !integer_tokens.contains(&FormatToken::Zero) {
        digits.clear();
    }
    let first_numeric = integer_tokens
        .iter()
        .position(|token| matches!(token, FormatToken::Zero | FormatToken::Optional));
    let last_numeric = integer_tokens
        .iter()
        .rposition(|token| matches!(token, FormatToken::Zero | FormatToken::Optional));
    let grouping = match (first_numeric, last_numeric) {
        (Some(first), Some(last)) if first < last => {
            integer_tokens[first + 1..last].contains(&FormatToken::Group)
        }
        _ => false,
    };
    let mut output = Vec::with_capacity(section.len() + digits.len() + fraction.len() + 2);
    let mut required = integer_tokens
        .iter()
        .filter(|token| **token == FormatToken::Zero)
        .count();
    for token in integer_tokens.iter().rev() {
        match token {
            FormatToken::Zero => {
                required -= 1;
                output.push((digits.pop().map_or('0', char::from), true));
            }
            FormatToken::Optional => {
                if let Some(digit) = digits.pop() {
                    output.push((char::from(digit), true));
                } else if required != 0 {
                    output.push(('0', true));
                }
            }
            FormatToken::Group | FormatToken::Scale => {}
            FormatToken::Percent => output.push(('%', false)),
            FormatToken::PerMille => output.push(('‰', false)),
            FormatToken::Literal(literal) => output.push((*literal, false)),
            FormatToken::Exponent { .. } | FormatToken::ExponentDecimal => {
                unreachable!("exponent formats use a separate path")
            }
            FormatToken::Decimal => unreachable!("integer token slice excludes decimal"),
        }
    }
    output.reverse();
    if let Some(first_numeric) = output.iter().position(|(_, numeric)| *numeric) {
        output.splice(
            first_numeric..first_numeric,
            digits.into_iter().map(|digit| (char::from(digit), true)),
        );
    } else if decimal.is_some() && effective_value != 0 && !digits.is_empty() {
        output.extend(digits.into_iter().map(|digit| (char::from(digit), true)));
    }
    if grouping {
        let numeric = output.iter().filter(|(_, numeric)| *numeric).count();
        let mut seen = 0;
        let mut grouped = Vec::with_capacity(output.len() + numeric / 3);
        for (character, is_numeric) in output {
            grouped.push(character);
            if is_numeric {
                seen += 1;
                if seen != numeric && (numeric - seen).is_multiple_of(3) {
                    grouped.push(',');
                }
            }
        }
        output = grouped
            .into_iter()
            .map(|character| (character, false))
            .collect();
    }
    let mut rendered = output
        .into_iter()
        .map(|(character, _)| character)
        .collect::<String>();
    if decimal.is_some() {
        let mut placeholder = 0_usize;
        let mut last_required = None;
        for token in fraction_tokens {
            if matches!(token, FormatToken::Zero | FormatToken::Optional) {
                if *token == FormatToken::Zero {
                    last_required = Some(placeholder);
                }
                placeholder += 1;
            }
        }
        let last_nonzero = fraction
            .iter()
            .enumerate()
            .filter_map(|(index, digit)| (*digit != b'0').then_some(index))
            .next_back();
        let last_visible = last_required.max(last_nonzero);
        let mut position = 0_usize;
        let mut fraction_output = String::new();
        let mut emitted_digit = false;
        for token in fraction_tokens {
            match token {
                FormatToken::Zero => {
                    fraction_output.push(char::from(fraction[position]));
                    emitted_digit = true;
                    position += 1;
                }
                FormatToken::Optional => {
                    if last_visible.is_some_and(|last| position <= last) {
                        fraction_output.push(char::from(fraction[position]));
                        emitted_digit = true;
                    }
                    position += 1;
                }
                FormatToken::Percent => fraction_output.push('%'),
                FormatToken::PerMille => fraction_output.push('‰'),
                FormatToken::Literal(literal) => fraction_output.push(*literal),
                FormatToken::Group | FormatToken::Scale => {}
                FormatToken::Decimal
                | FormatToken::Exponent { .. }
                | FormatToken::ExponentDecimal => {
                    return Err(format_error(format));
                }
            }
        }
        if emitted_digit {
            rendered.push('.');
        }
        rendered.push_str(&fraction_output);
    }
    if automatic_sign {
        rendered.insert(0, '-');
    }
    Ok(rendered)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FormatToken {
    Zero,
    Optional,
    Group,
    Scale,
    Decimal,
    Percent,
    PerMille,
    ExponentDecimal,
    Exponent {
        marker: char,
        sign: ExponentSign,
        digits: usize,
    },
    Literal(char),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExponentSign {
    Always,
    Negative,
    None,
}

fn split_format_sections(format: &str) -> Vec<String> {
    let mut sections = vec![String::new()];
    let mut quote = None;
    let mut escaped = false;
    for character in format.chars() {
        if escaped {
            sections.last_mut().unwrap().extend(['\\', character]);
            escaped = false;
        } else if character == '\\' && quote.is_none() {
            escaped = true;
        } else if let Some(delimiter) = quote {
            sections.last_mut().unwrap().push(character);
            if character == delimiter {
                quote = None;
            }
        } else if matches!(character, '\'' | '"') {
            quote = Some(character);
            sections.last_mut().unwrap().push(character);
        } else if character == ';' {
            sections.push(String::new());
        } else {
            sections.last_mut().unwrap().push(character);
        }
    }
    if escaped {
        sections.last_mut().unwrap().push('\\');
    }
    sections
}

fn custom_format_tokens(section: &str) -> Vec<FormatToken> {
    let mut tokens = Vec::new();
    let mut characters = section.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '0' => tokens.push(FormatToken::Zero),
            '#' => tokens.push(FormatToken::Optional),
            ',' => tokens.push(FormatToken::Group),
            '.' if tokens.contains(&FormatToken::Decimal) => {
                if tokens
                    .iter()
                    .any(|token| matches!(token, FormatToken::Exponent { .. }))
                {
                    tokens.push(FormatToken::ExponentDecimal);
                }
            }
            '.' => tokens.push(FormatToken::Decimal),
            '%' => tokens.push(FormatToken::Percent),
            '‰' => tokens.push(FormatToken::PerMille),
            '\\' => {
                if let Some(literal) = characters.next() {
                    tokens.push(FormatToken::Literal(literal));
                }
            }
            '\'' | '"' => {
                let delimiter = character;
                for literal in characters.by_ref() {
                    if literal == delimiter {
                        break;
                    }
                    tokens.push(FormatToken::Literal(literal));
                }
            }
            'e' | 'E' => {
                let has_exponent = tokens
                    .iter()
                    .any(|token| matches!(token, FormatToken::Exponent { .. }));
                if has_exponent {
                    tokens.push(FormatToken::Literal(character));
                    if characters
                        .peek()
                        .is_some_and(|sign| matches!(sign, '+' | '-'))
                    {
                        let sign = characters.next().unwrap();
                        tokens.push(FormatToken::Literal(sign));
                    }
                    while characters.peek() == Some(&'0') {
                        characters.next();
                        tokens.push(FormatToken::Literal('0'));
                    }
                    continue;
                }
                let sign = match characters.peek() {
                    Some('+') => {
                        characters.next();
                        ExponentSign::Always
                    }
                    Some('-') => {
                        characters.next();
                        ExponentSign::Negative
                    }
                    _ => ExponentSign::None,
                };
                let mut digits = 0_usize;
                while characters.peek() == Some(&'0') {
                    characters.next();
                    digits += 1;
                }
                if digits == 0 {
                    tokens.push(FormatToken::Literal(character));
                    match sign {
                        ExponentSign::Always => tokens.push(FormatToken::Literal('+')),
                        ExponentSign::Negative => tokens.push(FormatToken::Literal('-')),
                        ExponentSign::None => {}
                    }
                } else {
                    tokens.push(FormatToken::Exponent {
                        marker: character,
                        sign,
                        digits,
                    });
                }
            }
            literal => tokens.push(FormatToken::Literal(literal)),
        }
    }
    let integer_places = tokens
        .iter()
        .take_while(|token| !matches!(token, FormatToken::Decimal | FormatToken::ExponentDecimal))
        .filter(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
        .count();
    let mut position = 0;
    for token in &mut tokens {
        match token {
            FormatToken::Decimal | FormatToken::ExponentDecimal => break,
            FormatToken::Zero | FormatToken::Optional => position += 1,
            FormatToken::Group if position > 0 && position == integer_places => {
                *token = FormatToken::Scale
            }
            _ => {}
        }
    }
    tokens
}

fn scaled_fixed_digits(digits: &str, shift: i32, precision: usize) -> (Vec<u8>, Vec<u8>) {
    let exponent = i64::from(shift) + precision as i64;
    let mut units = if exponent >= 0 {
        let mut units = digits.as_bytes().to_vec();
        units.extend(std::iter::repeat_n(b'0', exponent as usize));
        units
    } else {
        round_decimal_scale(digits.as_bytes(), (-exponent) as usize)
    };
    let minimum = precision + 1;
    if units.len() < minimum {
        let mut padded = vec![b'0'; minimum - units.len()];
        padded.extend(units);
        units = padded;
    }
    let split = units.len() - precision;
    (units[..split].to_vec(), units[split..].to_vec())
}

fn custom_rounds_to_zero(value: i64, tokens: &[FormatToken]) -> bool {
    if value == 0 {
        return true;
    }
    if tokens
        .iter()
        .any(|token| matches!(token, FormatToken::Exponent { .. }))
    {
        return !tokens
            .iter()
            .any(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
            && value.unsigned_abs().to_string().as_bytes()[0] < b'5';
    }
    let decimal = tokens
        .iter()
        .position(|token| *token == FormatToken::Decimal);
    let precision = decimal
        .map(|index| {
            tokens[index + 1..]
                .iter()
                .filter(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
                .count()
        })
        .unwrap_or(0);
    let shift = tokens.iter().fold(0_i32, |shift, token| {
        shift
            + match token {
                FormatToken::Percent => 2,
                FormatToken::PerMille => 3,
                FormatToken::Scale => -3,
                _ => 0,
            }
    });
    let (integer, fraction) =
        scaled_fixed_digits(&value.unsigned_abs().to_string(), shift, precision);
    integer
        .into_iter()
        .chain(fraction)
        .all(|digit| digit == b'0')
}

fn format_custom_exponential(
    value: i64,
    tokens: &[FormatToken],
    automatic_sign: bool,
    original: &str,
) -> Result<String, BuiltinError> {
    let exponent_index = tokens
        .iter()
        .position(|token| matches!(token, FormatToken::Exponent { .. }))
        .ok_or_else(|| format_error(original))?;
    let FormatToken::Exponent {
        marker,
        sign,
        digits: exponent_digits,
    } = tokens[exponent_index]
    else {
        unreachable!("located exponent token")
    };
    let mantissa = &tokens[..exponent_index];
    let suffix = &tokens[exponent_index + 1..];
    if suffix
        .iter()
        .any(|token| matches!(token, FormatToken::Exponent { .. }))
    {
        return Err(format_error(original));
    }
    let decimal = mantissa
        .iter()
        .position(|token| *token == FormatToken::Decimal);
    let integer_end = decimal.unwrap_or(mantissa.len());
    let fraction_start = decimal.map_or(mantissa.len(), |index| index + 1);
    let integer_tokens = &mantissa[..integer_end];
    let fraction_tokens = &mantissa[fraction_start..];
    let integer_places = integer_tokens
        .iter()
        .filter(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
        .count();
    let fraction_places = fraction_tokens
        .iter()
        .filter(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
        .count();
    let suffix_places = suffix
        .iter()
        .filter(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
        .count();
    let suffix_integer_places = if decimal.is_some() {
        0
    } else {
        suffix
            .iter()
            .take_while(|token| {
                !matches!(token, FormatToken::Decimal | FormatToken::ExponentDecimal)
            })
            .filter(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
            .count()
    };
    let suffix_decimal = decimal.is_some()
        || suffix
            .iter()
            .any(|token| matches!(token, FormatToken::Decimal | FormatToken::ExponentDecimal));
    let shift = tokens.iter().fold(0_i32, |shift, token| {
        shift
            + match token {
                FormatToken::Percent => 2,
                FormatToken::PerMille => 3,
                FormatToken::Scale => -3,
                _ => 0,
            }
    });
    let magnitude = value.unsigned_abs().to_string();
    let significant = integer_places + fraction_places + suffix_places;
    let (mut rounded, base_exponent) = if significant == 0 {
        (
            Vec::new(),
            usize::from(value != 0 && magnitude.as_bytes()[0] >= b'5') * magnitude.len(),
        )
    } else if value == 0 {
        (vec![b'0'; significant], 0_usize)
    } else {
        round_significant(&magnitude, significant)
    };
    if rounded.len() < significant {
        rounded.extend(std::iter::repeat_n(b'0', significant - rounded.len()));
    }
    let exponent = if value == 0 {
        0
    } else {
        base_exponent as i64 + i64::from(shift)
            - (integer_places as i64 - 1)
            - suffix_integer_places as i64
    };
    let mut integer_digits = rounded[..integer_places].to_vec();
    let fraction_end = integer_places + fraction_places;
    let fraction_digits = &rounded[integer_places..fraction_end];
    let suffix_digits = &rounded[fraction_end..];
    let mut output = Vec::with_capacity(original.len() + significant + exponent_digits + 3);
    for token in integer_tokens.iter().rev() {
        match token {
            FormatToken::Zero | FormatToken::Optional => {
                output.push((char::from(integer_digits.pop().unwrap_or(b'0')), true));
            }
            FormatToken::Group | FormatToken::Scale => {}
            FormatToken::Percent => output.push(('%', false)),
            FormatToken::PerMille => output.push(('‰', false)),
            FormatToken::Literal(literal) => output.push((*literal, false)),
            FormatToken::Decimal | FormatToken::Exponent { .. } | FormatToken::ExponentDecimal => {
                return Err(format_error(original));
            }
        }
    }
    output.reverse();
    let integer_end = tokens
        .iter()
        .position(|token| matches!(token, FormatToken::Decimal | FormatToken::ExponentDecimal))
        .unwrap_or(tokens.len());
    let integer_format = &tokens[..integer_end];
    let grouping = integer_format
        .iter()
        .position(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
        .zip(
            integer_format
                .iter()
                .rposition(|token| matches!(token, FormatToken::Zero | FormatToken::Optional)),
        )
        .is_some_and(|(first, last)| integer_format[first..last].contains(&FormatToken::Group));
    let mut remaining_integer = integer_places + suffix_integer_places;
    let mut rendered = String::with_capacity(original.len() + significant + exponent_digits + 3);
    for (character, numeric) in output {
        rendered.push(character);
        if numeric {
            remaining_integer -= 1;
            if grouping && remaining_integer != 0 && remaining_integer.is_multiple_of(3) {
                rendered.push(',');
            }
        }
    }
    if decimal.is_some() {
        let mut placeholder = 0_usize;
        let mut last_required = None;
        for token in fraction_tokens {
            if matches!(token, FormatToken::Zero | FormatToken::Optional) {
                if *token == FormatToken::Zero {
                    last_required = Some(placeholder);
                }
                placeholder += 1;
            }
        }
        let last_nonzero = fraction_digits
            .iter()
            .enumerate()
            .filter_map(|(index, digit)| (*digit != b'0').then_some(index))
            .next_back();
        let suffix_has_fraction = suffix
            .iter()
            .filter(|token| matches!(token, FormatToken::Zero | FormatToken::Optional))
            .zip(suffix_digits)
            .any(|(token, digit)| *token == FormatToken::Zero || *digit != b'0');
        let last_visible = if suffix_has_fraction {
            fraction_places.checked_sub(1)
        } else {
            last_required.max(last_nonzero)
        };
        let mut position = 0_usize;
        let mut fraction_output = String::new();
        let mut emitted_digit = false;
        for token in fraction_tokens {
            match token {
                FormatToken::Zero => {
                    fraction_output.push(char::from(fraction_digits[position]));
                    emitted_digit = true;
                    position += 1;
                }
                FormatToken::Optional => {
                    if last_visible.is_some_and(|last| position <= last) {
                        fraction_output.push(char::from(fraction_digits[position]));
                        emitted_digit = true;
                    }
                    position += 1;
                }
                FormatToken::Percent => fraction_output.push('%'),
                FormatToken::PerMille => fraction_output.push('‰'),
                FormatToken::Literal(literal) => fraction_output.push(*literal),
                FormatToken::Group | FormatToken::Scale => {}
                FormatToken::Decimal
                | FormatToken::Exponent { .. }
                | FormatToken::ExponentDecimal => {
                    return Err(format_error(original));
                }
            }
        }
        if emitted_digit || suffix_has_fraction {
            rendered.push('.');
        }
        rendered.push_str(&fraction_output);
    }
    rendered.push(marker);
    if exponent < 0 {
        rendered.push('-');
    } else if sign == ExponentSign::Always {
        rendered.push('+');
    }
    rendered.push_str(&format!(
        "{:0>width$}",
        exponent.unsigned_abs(),
        width = exponent_digits
    ));
    let mut suffix_position = 0_usize;
    let mut suffix_placeholder = 0_usize;
    let mut suffix_last_required = None;
    for token in suffix {
        if matches!(token, FormatToken::Zero | FormatToken::Optional) {
            if *token == FormatToken::Zero {
                suffix_last_required = Some(suffix_placeholder);
            }
            suffix_placeholder += 1;
        }
    }
    let suffix_last_nonzero = suffix_digits
        .iter()
        .enumerate()
        .filter_map(|(index, digit)| (*digit != b'0').then_some(index))
        .next_back();
    let suffix_last_visible = if suffix_decimal {
        suffix_last_required
            .max(suffix_last_nonzero)
            .max(suffix_integer_places.checked_sub(1))
    } else if suffix_places == 0 {
        None
    } else {
        Some(suffix_places - 1)
    };
    for token in suffix {
        match token {
            FormatToken::Zero | FormatToken::Optional => {
                if *token == FormatToken::Zero
                    || suffix_last_visible.is_some_and(|last| suffix_position <= last)
                {
                    rendered.push(char::from(suffix_digits[suffix_position]));
                    if suffix_position < suffix_integer_places {
                        remaining_integer -= 1;
                        if grouping && remaining_integer != 0 && remaining_integer.is_multiple_of(3)
                        {
                            rendered.push(',');
                        }
                    }
                }
                suffix_position += 1;
            }
            FormatToken::Group | FormatToken::Scale => {}
            FormatToken::Decimal => {
                if suffix_last_visible.is_some_and(|last| suffix_position <= last) {
                    rendered.push('.');
                }
            }
            FormatToken::ExponentDecimal => {}
            FormatToken::Percent => rendered.push('%'),
            FormatToken::PerMille => rendered.push('‰'),
            FormatToken::Literal(literal) => rendered.push(*literal),
            FormatToken::Exponent { .. } => {
                return Err(format_error(original));
            }
        }
    }
    if automatic_sign {
        rendered.insert(0, '-');
    }
    Ok(rendered)
}

fn round_decimal_scale(digits: &[u8], removed: usize) -> Vec<u8> {
    let kept = digits.len().saturating_sub(removed);
    let mut result = if kept == 0 {
        vec![b'0']
    } else {
        digits[..kept].to_vec()
    };
    let round = removed <= digits.len() && digits.get(kept).is_some_and(|digit| *digit >= b'5');
    if round {
        increment_decimal(&mut result);
    }
    result
}

fn increment_decimal(digits: &mut Vec<u8>) {
    for index in (0..digits.len()).rev() {
        if digits[index] != b'9' {
            digits[index] += 1;
            return;
        }
        digits[index] = b'0';
    }
    digits.insert(0, b'1');
}

fn group_decimal(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + value.len() / 3);
    for (index, character) in value.chars().enumerate() {
        if index != 0 && (value.len() - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(character);
    }
    output
}

fn format_error(format: &str) -> BuiltinError {
    BuiltinError {
        code: "E_BUILTIN_FORMAT",
        message: format!("unsupported or invalid integer format {format:?}"),
    }
}

fn checked_float_to_int(name: &str, value: f64) -> Result<i64, BuiltinError> {
    (value.is_finite() && value < i64::MAX as f64 && value > i64::MIN as f64)
        .then_some(value as i64)
        .ok_or_else(|| BuiltinError {
            code: "E_INTEGER_RANGE",
            message: format!("{name} result is invalid"),
        })
}

fn checked_number_to_int(name: &str, value: f64) -> Result<i64, BuiltinError> {
    (value.is_finite() && value < i64::MAX as f64 && value >= i64::MIN as f64)
        .then_some(value as i64)
        .ok_or_else(|| BuiltinError {
            code: "E_INTEGER_RANGE",
            message: format!("{name} result is invalid"),
        })
}

fn parse_era_number(value: &str, name: &str) -> Result<Option<i64>, BuiltinError> {
    if value.is_empty() || !value.is_ascii() {
        return Ok(None);
    }
    let bytes = value.as_bytes();
    let (base, mut cursor) = if bytes.starts_with(b"0x") || bytes.starts_with(b"0X") {
        (16_u32, 2)
    } else if bytes.starts_with(b"0b") || bytes.starts_with(b"0B") {
        (2_u32, 2)
    } else {
        (10_u32, 0)
    };
    let negative = base == 10 && bytes.get(cursor) == Some(&b'-');
    if matches!(bytes.get(cursor), Some(b'+'))
        || (base == 10 && matches!(bytes.get(cursor), Some(b'-')))
    {
        cursor += 1;
    }
    let digit_start = cursor;
    let mut magnitude = 0_u64;
    while let Some(&byte) = bytes.get(cursor) {
        let digit = match byte {
            b'0'..=b'9' => u32::from(byte - b'0'),
            b'a'..=b'f' if base == 16 => u32::from(byte - b'a' + 10),
            b'A'..=b'F' if base == 16 => u32::from(byte - b'A' + 10),
            _ => break,
        };
        if digit >= base {
            return Err(number_error(name, value));
        }
        magnitude = magnitude
            .checked_mul(u64::from(base))
            .and_then(|current| current.checked_add(u64::from(digit)))
            .ok_or_else(|| number_error(name, value))?;
        cursor += 1;
    }
    if cursor == digit_start {
        return match base {
            10 => Ok(None),
            2 if matches!(bytes.get(cursor), Some(b'2'..=b'9')) => Err(number_error(name, value)),
            _ => Ok(Some(0)),
        };
    }
    let limit = if base == 10 {
        if negative {
            i64::MAX as u64 + 1
        } else {
            i64::MAX as u64
        }
    } else {
        u64::MAX
    };
    if magnitude > limit {
        return Err(number_error(name, value));
    }
    let mut number = if base != 10 {
        magnitude as i64
    } else if negative {
        if magnitude == i64::MAX as u64 + 1 {
            i64::MIN
        } else {
            -(magnitude as i64)
        }
    } else {
        magnitude as i64
    };
    let exponent_base = match bytes.get(cursor) {
        Some(b'p' | b'P') => Some(2_f64),
        Some(b'e' | b'E') => Some(10_f64),
        _ => None,
    };
    if let Some(exponent_base) = exponent_base {
        cursor += 1;
        let exponent_negative = bytes.get(cursor) == Some(&b'-');
        if matches!(bytes.get(cursor), Some(b'+' | b'-')) {
            cursor += 1;
        }
        let exponent_start = cursor;
        let mut exponent = 0_u64;
        while let Some(digit) = bytes
            .get(cursor)
            .copied()
            .and_then(|byte| numeric_digit(byte, base).map(u64::from))
        {
            exponent = exponent
                .checked_mul(u64::from(base))
                .and_then(|current| current.checked_add(digit))
                .ok_or_else(|| number_error(name, value))?;
            cursor += 1;
        }
        if cursor == exponent_start {
            return Err(number_error(name, value));
        }
        if base == 2 && matches!(bytes.get(cursor), Some(b'2'..=b'9')) {
            return Err(number_error(name, value));
        }
        let exponent_limit = if exponent_negative {
            i64::MAX as u64 + 1
        } else {
            i64::MAX as u64
        };
        if exponent > exponent_limit {
            return Err(number_error(name, value));
        }
        let exponent = if exponent_negative {
            if exponent == i64::MAX as u64 + 1 {
                i64::MIN
            } else {
                -(exponent as i64)
            }
        } else {
            exponent as i64
        };
        let exponent = exponent as i32;
        if exponent != 0 {
            number = checked_number_to_int(name, (number as f64) * exponent_base.powi(exponent))?;
        }
    }
    if bytes.get(cursor) == Some(&b'.') {
        cursor += 1;
        while matches!(bytes.get(cursor), Some(b'0'..=b'9')) {
            cursor += 1;
        }
    }
    if cursor == bytes.len() {
        Ok(Some(number))
    } else {
        Ok(None)
    }
}

fn number_error(name: &str, value: &str) -> BuiltinError {
    BuiltinError {
        code: "E_INTEGER_RANGE",
        message: format!("{name} cannot represent {value:?} as i64"),
    }
}

fn numeric_digit(byte: u8, base: u32) -> Option<u32> {
    let digit = match byte {
        b'0'..=b'9' => u32::from(byte - b'0'),
        b'a'..=b'f' => u32::from(byte - b'a') + 10,
        b'A'..=b'F' => u32::from(byte - b'A') + 10,
        _ => return None,
    };
    (digit < base).then_some(digit)
}

fn is_era_numeric(value: &str, name: &str) -> Result<bool, BuiltinError> {
    if !numeric_exponent_is_valid(value) {
        return Ok(false);
    }
    Ok(parse_era_number(value, name)?.is_some())
}

fn numeric_exponent_is_valid(value: &str) -> bool {
    if value.is_empty() || !value.is_ascii() {
        return false;
    }
    let bytes = value.as_bytes();
    let (base, mut cursor) = if bytes.starts_with(b"0x") || bytes.starts_with(b"0X") {
        (16_u32, 2)
    } else if bytes.starts_with(b"0b") || bytes.starts_with(b"0B") {
        (2_u32, 2)
    } else {
        (10_u32, 0)
    };
    if matches!(bytes.get(cursor), Some(b'+'))
        || (base == 10 && matches!(bytes.get(cursor), Some(b'-')))
    {
        cursor += 1;
    }
    let significand_start = cursor;
    while bytes
        .get(cursor)
        .copied()
        .and_then(|byte| numeric_digit(byte, base))
        .is_some()
    {
        cursor += 1;
    }
    if cursor == significand_start {
        return base == 2 && matches!(bytes.get(cursor), Some(b'2'..=b'9'));
    }
    if matches!(bytes.get(cursor), Some(b'e' | b'E' | b'p' | b'P')) {
        cursor += 1;
        if matches!(bytes.get(cursor), Some(b'+' | b'-')) {
            return false;
        }
        return matches!(bytes.get(cursor), Some(b'0'..=b'9'));
    }
    true
}

pub fn to_full_width(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            ' ' => result.push('\u{3000}'),
            '!'..='~' => {
                result.push(char::from_u32(ch as u32 + 0xfee0).expect("full-width ASCII"));
            }
            '\u{ff9e}' => result.push('\u{309b}'),
            '\u{ff9f}' => result.push('\u{309c}'),
            '\u{ff61}'..='\u{ffdc}' => {
                let mut source = String::from(ch);
                if matches!(chars.peek(), Some('\u{ff9e}' | '\u{ff9f}')) {
                    source.push(chars.next().expect("peeked half-width mark"));
                }
                result.extend(source.nfkc());
            }
            _ => result.push(ch),
        }
    }
    result
}

fn to_half_width(value: &str) -> String {
    static MAP: OnceLock<HashMap<char, String>> = OnceLock::new();
    let map = MAP.get_or_init(|| {
        let mut map = HashMap::new();
        for codepoint in 0xff61..=0xffdc {
            let half = char::from_u32(codepoint).expect("half-width compatibility character");
            let full = half.to_string().nfkc().collect::<String>();
            if full.chars().count() == 1 {
                map.entry(full.chars().next().expect("one normalized character"))
                    .or_insert_with(|| half.to_string());
            }
            if codepoint <= 0xff9d {
                for mark in ['\u{ff9e}', '\u{ff9f}'] {
                    let full = format!("{half}{mark}").nfkc().collect::<String>();
                    if full.chars().count() == 1 {
                        map.insert(
                            full.chars().next().expect("one normalized character"),
                            format!("{half}{mark}"),
                        );
                    }
                }
            }
        }
        map.insert('\u{3099}', "\u{ff9e}".into());
        map.insert('\u{309a}', "\u{ff9f}".into());
        map.insert('\u{309b}', "\u{ff9e}".into());
        map.insert('\u{309c}', "\u{ff9f}".into());
        map
    });
    let mut result = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\u{3000}' => result.push(' '),
            '\u{ff01}'..='\u{ff5e}' => {
                result.push(char::from_u32(ch as u32 - 0xfee0).expect("half-width ASCII"));
            }
            _ => {
                if let Some(replacement) = map.get(&ch) {
                    result.push_str(replacement);
                } else {
                    result.push(ch);
                }
            }
        }
    }
    result
}

fn regex_escape_dotnet(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\t' => escaped.push_str("\\t"),
            '\n' => escaped.push_str("\\n"),
            '\u{000c}' => escaped.push_str("\\f"),
            '\r' => escaped.push_str("\\r"),
            ' ' | '#' | '$' | '(' | ')' | '*' | '+' | '.' | '?' | '[' | '\\' | '^' | '{' | '|' => {
                escaped.push('\\');
                escaped.push(character);
            }
            _ => escaped.push(character),
        }
    }
    escaped
}

fn utf16_codepoint(value: &crate::EraString, position: i64) -> Result<Option<i64>, &'static str> {
    if value.is_empty() {
        return Ok(None);
    }
    if position < 0 {
        return Err("UTF-16 position cannot be negative");
    }
    let units = value.to_utf16();
    let Some(index) = usize::try_from(position).ok() else {
        return Err("UTF-16 position is outside the string");
    };
    let Some(unit) = units.get(index).copied() else {
        return Err("UTF-16 position is outside the string");
    };
    if (0xd800..=0xdbff).contains(&unit) {
        let Some(low) = index
            .checked_add(1)
            .and_then(|index| units.get(index).copied())
        else {
            return Err("high surrogate is not followed by a low surrogate");
        };
        if !(0xdc00..=0xdfff).contains(&low) {
            return Err("high surrogate is not followed by a low surrogate");
        }
        let scalar = 0x1_0000 + ((u32::from(unit) - 0xd800) << 10) + (u32::from(low) - 0xdc00);
        return Ok(Some(i64::from(scalar)));
    }
    if (0xdc00..=0xdfff).contains(&unit) {
        return Err("UTF-16 position points to a low surrogate");
    }
    Ok(Some(i64::from(unit)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(value: i64, minimum: i64, maximum: i64) -> i64 {
        evaluate(
            builtin_id::LIMIT,
            &[Value::Int(value), Value::Int(minimum), Value::Int(maximum)],
        )
        .expect("LIMIT evaluation")
        .expect("LIMIT is pure")
        .as_int()
    }

    #[test]
    fn limit_matches_emuera_for_ordered_bounds() {
        assert_eq!(limit(-1, 0, 10), 0);
        assert_eq!(limit(5, 0, 10), 5);
        assert_eq!(limit(11, 0, 10), 10);
    }

    #[test]
    fn limit_preserves_emuera_branch_order_for_reversed_bounds() {
        assert_eq!(limit(5, 10, 0), 10);
        assert_eq!(limit(15, 10, 0), 0);
    }

    #[test]
    fn tostr_supports_binary_and_round_trip_precision() {
        assert_eq!(format_integer(5, "B").unwrap(), "101");
        assert_eq!(format_integer(5, "b8").unwrap(), "00000101");
        assert_eq!(format_integer(-1, "B").unwrap(), "1".repeat(64));
        assert_eq!(format_integer(438765, "R0").unwrap(), "438765");
        assert_eq!(format_integer(438765, "r3").unwrap(), "4.39e+05");
    }

    #[test]
    fn tostr_preserves_raw_format_units() {
        let format = Value::Text(crate::EraString::from_utf16([0xd800, b'0' as u16]));
        let result = evaluate(builtin_id::TOSTR, &[Value::Int(1), format])
            .expect("TOSTR evaluation")
            .expect("TOSTR is pure");
        assert_eq!(result.as_era_string().to_utf16(), [0xd800, b'1' as u16]);
    }

    #[test]
    fn integer_minimum_exponent_is_accepted() {
        assert_eq!(
            evaluate(builtin_id::TOINT, &[Value::string("-1p63")])
                .expect("TOINT evaluation")
                .expect("TOINT is pure")
                .as_int(),
            i64::MIN
        );
        assert_eq!(
            evaluate(builtin_id::ISNUMERIC, &[Value::string("-1p63")])
                .expect("ISNUMERIC evaluation")
                .expect("ISNUMERIC is pure")
                .as_int(),
            1
        );
    }

    #[test]
    fn utf16_positions_reject_large_indices_without_casting() {
        assert_eq!(
            evaluate(
                builtin_id::CHARATU,
                &[Value::string("abc"), Value::Int(i64::MAX)],
            )
            .expect("CHARATU evaluation")
            .expect("CHARATU is pure")
            .as_era_string(),
            crate::EraString::new()
        );
        assert_eq!(
            evaluate(
                builtin_id::ENCODETOUNI,
                &[Value::string("abc"), Value::Int(i64::MAX)],
            )
            .expect_err("ENCODETOUNI must reject a large position")
            .code,
            "E_ENCODETOUNI_POSITION"
        );
    }

    #[test]
    fn tostr_matches_custom_integer_rounding_edges() {
        for (value, format, expected) in [
            (1, "0#0", "001"),
            (0, "0#0", "000"),
            (1, "0##", "001"),
            (1, "#0#", "01"),
            (1, "E+00", "E+00"),
            (5, "E+00", "E+02"),
            (-5, "E+00", "-E+02"),
            (5001, "E-00", "E05"),
            (0, "P0", "0 %"),
            (0, "0%", "0%"),
            (0, "0.0‰", "0.0‰"),
            (0, ".", ""),
            (0, "+.", "+"),
            (0, "0.", "0"),
            (0, "#.", ""),
            (1, ".", "1"),
            (1, "+.", "+1"),
            (1, "0.", "1"),
            (1, "#.", "1"),
            (12, ".E+0", "E+0"),
            (12, ".E-0", "E0"),
            (12, ".e-00", "e00"),
            (-12, ".E-0", "E0"),
            (12, ".'E+0'", "12E+0"),
            (12, ".xE+0", "xE+0"),
            (12, ".E+0x%", "E+0x%"),
            (-1, "0,", "0"),
            (-1, "0,;[0,]", "0"),
            (1, "0,;[0,];'zero'", "zero"),
            (-1, "0,;[0,];0.00", "0.00"),
            (1, "0,;[0,];0.00", "0.00"),
            (-1, "0,;[0,];0%", "0%"),
            (1, "0,;[0,];0%", "0%"),
            (1500, "0'foo',", "2foo"),
            (1234, "0.,", "1234"),
            (1234, "0,", "1"),
            (0, ".#E+00x0", ".0E+00x0"),
            (0, ".#E+00", "E+00"),
            (123456789, ",0", "123456789"),
            (123456789, ",0,", "123457"),
            (-123456789, ",0,", "-123457"),
            (0, ",0", "0"),
            (0, ",0,", "0"),
            (-1, ",0,", "0"),
            (1500, ",0,", "2"),
            (-1500, ",0,", "-2"),
            (123456789, "#,##0", "123,456,789"),
            (1234, "x#'abc'0,##", "x1,abc234"),
            (1234, "#,#x0x0e-0", "1,2x3x4e0"),
            (1, "%0,e-0###E+00", "%1,e-1000E+00"),
            (1, "‰#x##,#", "‰1,x000"),
            (12, "0E+0.0", "1E+1.2"),
            (12, "0E+0#", "1E+02"),
            (1, "E+000#.", "E+0001"),
            (-5, "E+000#.", "-E+0005"),
            (0, "E+000#.", "E+0000"),
            (5001, "E+00,0.#E-00", "E+035E-00"),
            (123456789, "E+00x%#.", "E+10x%1"),
            (5, ".E+00# ", ".E+015 "),
            (5, ".E+00 x,#", ".E+01 x5"),
            (1, "0.0E+0 0", "1.0E+0 0"),
            (438765, "0.0E+0#", "4.3E+59"),
            (-123456789, "00E-0,", "-12E4"),
            (-123456789, "00E-0,,", "-12E1"),
            (-123456789, "0.0E+0,", "-1.2E+8"),
            (-123456789, "0E+0.0,", "-1E+8.2"),
            (-123456789, "0E+0%,", "-1E+7%"),
            (-123456789, "0%,", "-12345679%"),
        ] {
            assert_eq!(
                format_integer(value, format).unwrap(),
                expected,
                "{value}, {format}"
            );
        }
    }

    #[test]
    fn strcount_streams_regex_matches() {
        let source = "a".repeat(100_000);
        let result = evaluate(
            builtin_id::STRCOUNT,
            &[Value::string(source), Value::string("a")],
        )
        .expect("STRCOUNT evaluation")
        .expect("STRCOUNT is pure");
        assert_eq!(result.as_int(), 100_000);
    }

    #[test]
    fn unicode_preserves_surrogate_code_units() {
        for code in [0xd800, 0xdc00] {
            let value = evaluate(builtin_id::UNICODE, &[Value::Int(code)])
                .expect("UNICODE evaluation")
                .expect("UNICODE is pure");
            assert_eq!(value.as_era_string().to_utf16(), [code as u16]);
            assert_eq!(
                evaluate(builtin_id::STRLENSU, std::slice::from_ref(&value))
                    .expect("STRLENSU evaluation")
                    .expect("STRLENSU is pure")
                    .as_int(),
                1
            );
        }
    }

    #[test]
    fn is_numeric_rejects_signed_exponents() {
        for value in ["1e-3", "1e+3"] {
            assert_eq!(
                evaluate(builtin_id::ISNUMERIC, &[Value::string(value)])
                    .expect("ISNUMERIC evaluation")
                    .expect("ISNUMERIC is pure")
                    .as_int(),
                0
            );
        }
        for value in ["1e3", "-1", "0xFF", "0b101", "0x1p2"] {
            assert_eq!(
                evaluate(builtin_id::ISNUMERIC, &[Value::string(value)])
                    .expect("ISNUMERIC evaluation")
                    .expect("ISNUMERIC is pure")
                    .as_int(),
                1
            );
        }
        assert_eq!(
            evaluate(
                builtin_id::ISNUMERIC,
                &[Value::string("999999999999999999999")]
            )
            .expect_err("overflow must remain a numeric error")
            .code,
            "E_INTEGER_RANGE"
        );
        assert_eq!(
            evaluate(builtin_id::ISNUMERIC, &[Value::string("0x1pA")])
                .expect("ISNUMERIC evaluation")
                .expect("ISNUMERIC is pure")
                .as_int(),
            0
        );
        for value in ["0x", "0xG", "0b", "0bA"] {
            assert_eq!(
                evaluate(builtin_id::ISNUMERIC, &[Value::string(value)])
                    .expect("ISNUMERIC evaluation")
                    .expect("ISNUMERIC is pure")
                    .as_int(),
                0,
                "{value}"
            );
        }
        assert_eq!(
            evaluate(builtin_id::ISNUMERIC, &[Value::string("0b2")])
                .expect_err("invalid binary digits remain errors")
                .code,
            "E_INTEGER_RANGE"
        );
    }

    #[test]
    fn string_builtins_preserve_unpaired_utf16_units() {
        let surrogate = evaluate(builtin_id::UNICODE, &[Value::Int(0xd800)])
            .expect("UNICODE evaluation")
            .expect("UNICODE is pure");
        for id in [
            builtin_id::CHARATU,
            builtin_id::TOUPPER,
            builtin_id::TOLOWER,
            builtin_id::TOHALF,
            builtin_id::TOFULL,
            builtin_id::HTML_ESCAPE,
            builtin_id::ESCAPE,
        ] {
            let value = if id == builtin_id::CHARATU {
                evaluate(id, &[surrogate.clone(), Value::Int(0)])
            } else {
                evaluate(id, std::slice::from_ref(&surrogate))
            }
            .expect("string builtin evaluation")
            .expect("string builtin is pure");
            assert_eq!(value.as_era_string().to_utf16(), [0xd800]);
        }
    }

    #[test]
    fn to_int_uses_the_significand_radix_for_p_exponents() {
        let value = |text| {
            evaluate(builtin_id::TOINT, &[Value::string(text)])
                .expect("TOINT evaluation")
                .expect("TOINT is pure")
                .as_int()
        };
        assert_eq!(value("0x1p10"), 65_536);
        assert_eq!(value("0b1p10"), 4);
        assert_eq!(value("1e4294967296"), 1);
        assert_eq!(value("1e-9223372036854775808"), 1);
    }

    #[test]
    fn radix_parsing_matches_emuera_on_empty_and_invalid_prefixes() {
        let to_int = |text| evaluate(builtin_id::TOINT, &[Value::string(text)]);
        let is_numeric = |text| evaluate(builtin_id::ISNUMERIC, &[Value::string(text)]);
        for text in ["0x+1", "0b+1"] {
            assert_eq!(
                to_int(text)
                    .expect("TOINT evaluation")
                    .expect("TOINT is pure")
                    .as_int(),
                1,
                "{text}"
            );
            assert_eq!(
                is_numeric(text)
                    .expect("ISNUMERIC evaluation")
                    .expect("ISNUMERIC is pure")
                    .as_int(),
                1,
                "{text}"
            );
        }
        for (text, expected) in [("0x8000000000000000", i64::MIN), ("0xFFFFFFFFFFFFFFFF", -1)] {
            assert_eq!(
                to_int(text)
                    .expect("TOINT evaluation")
                    .expect("TOINT is pure")
                    .as_int(),
                expected,
                "{text}"
            );
            assert_eq!(
                is_numeric(text)
                    .expect("ISNUMERIC evaluation")
                    .expect("ISNUMERIC is pure")
                    .as_int(),
                1,
                "{text}"
            );
        }
        let text = format!("0b{}", "1".repeat(64));
        assert_eq!(
            to_int(&text)
                .expect("TOINT evaluation")
                .expect("TOINT is pure")
                .as_int(),
            -1
        );
        assert_eq!(
            is_numeric(&text)
                .expect("ISNUMERIC evaluation")
                .expect("ISNUMERIC is pure")
                .as_int(),
            1
        );
        assert_eq!(
            to_int("0b10e10")
                .expect("TOINT evaluation")
                .expect("TOINT is pure")
                .as_int(),
            200
        );
        assert_eq!(
            is_numeric("0b10e10")
                .expect("ISNUMERIC evaluation")
                .expect("ISNUMERIC is pure")
                .as_int(),
            1
        );
        for text in ["0x", "0xG", "0b", "0bA"] {
            assert_eq!(
                to_int(text)
                    .expect("TOINT evaluation")
                    .expect("TOINT is pure")
                    .as_int(),
                0,
                "{text}"
            );
        }
        for text in ["1e", "1e+", "0x1p", "0b1p"] {
            assert_eq!(
                to_int(text).expect_err("an empty exponent is invalid").code,
                "E_INTEGER_RANGE",
                "{text}"
            );
        }
        assert_eq!(
            to_int("0b2")
                .expect_err("invalid binary digits remain errors")
                .code,
            "E_INTEGER_RANGE"
        );
    }

    #[test]
    fn regex_builtins_match_utf16_code_units() {
        let emoji = Value::string("😀");
        assert_eq!(
            evaluate(builtin_id::STRCOUNT, &[emoji.clone(), Value::string(".")])
                .expect("STRCOUNT evaluation")
                .expect("STRCOUNT is pure")
                .as_int(),
            2
        );
        let replaced = evaluate(
            builtin_id::REPLACE,
            &[emoji, Value::string("."), Value::string("x")],
        )
        .expect("REPLACE evaluation")
        .expect("REPLACE is pure");
        assert_eq!(replaced.as_string(), "xx");

        let surrogate = evaluate(builtin_id::UNICODE, &[Value::Int(0xd800)])
            .expect("UNICODE evaluation")
            .expect("UNICODE is pure");
        assert_eq!(
            evaluate(
                builtin_id::REPLACE,
                &[
                    surrogate.clone(),
                    Value::string("not-found"),
                    Value::string("x")
                ],
            )
            .expect("REPLACE evaluation")
            .expect("REPLACE is pure")
            .as_era_string()
            .to_utf16(),
            [0xd800]
        );
        assert_eq!(
            evaluate(builtin_id::STRCOUNT, &[surrogate, Value::string("�")])
                .expect("STRCOUNT evaluation")
                .expect("STRCOUNT is pure")
                .as_int(),
            0
        );
    }

    #[test]
    fn nosames_handles_large_and_utf16_values() {
        let mut values = (0..4096).map(Value::Int).collect::<Vec<_>>();
        assert_eq!(
            evaluate(builtin_id::NOSAMES, &values).unwrap(),
            Some(Value::Int(1))
        );
        values.push(Value::Int(2048));
        assert_eq!(
            evaluate(builtin_id::NOSAMES, &values).unwrap(),
            Some(Value::Int(0))
        );
        let surrogate = Value::Text(crate::EraString::from_utf16([0xd800]));
        assert_eq!(
            evaluate(
                builtin_id::NOSAMES,
                &[surrogate.clone(), Value::string("�"), surrogate]
            )
            .unwrap(),
            Some(Value::Int(0))
        );
        assert_eq!(
            evaluate(builtin_id::NOSAMES, &[Value::Int(1), Value::string("1")])
                .unwrap_err()
                .code,
            "E_BUILTIN_TYPE"
        );
    }

    #[test]
    fn unicodebyte_matches_nonflushing_utf32_encoding() {
        for (units, expected) in [
            (vec![0xd83d, 0xde00], 128512),
            (vec![0xdc00], 65533),
            (vec![0xd800, 65], 65533),
            (vec![65, 0xd800], 65),
            (vec![0xd800, 0xd800], 65533),
            (vec![0], 0),
        ] {
            let value = Value::Text(crate::EraString::from_utf16(units));
            assert_eq!(
                evaluate(builtin_id::UNICODEBYTE, &[value])
                    .unwrap()
                    .unwrap()
                    .as_int(),
                expected
            );
        }
        for units in [vec![], vec![0xd800]] {
            let value = Value::Text(crate::EraString::from_utf16(units));
            assert_eq!(
                evaluate(builtin_id::UNICODEBYTE, &[value])
                    .unwrap_err()
                    .code,
                "E_BUILTIN_RANGE"
            );
        }
    }
}
