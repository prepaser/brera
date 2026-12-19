use brera_core::{EastAsianLanguage, EraString};
use regex::Regex;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::pure_builtin::to_full_width;

pub fn create_bar(
    value: i64,
    max: i64,
    length: i64,
    filled: char,
    empty: char,
) -> Result<String, &'static str> {
    if max <= 0 {
        return Err("bar maximum must be positive");
    }
    if length <= 0 {
        return Err("bar length must be positive");
    }
    if length >= 100 {
        return Err("bar length must be less than 100");
    }
    let count = (i128::from(value) * i128::from(length) / i128::from(max))
        .clamp(0, i128::from(length)) as usize;
    let length = length as usize;
    let mut bar = String::with_capacity(length + 2);
    bar.push('[');
    bar.extend(std::iter::repeat_n(filled, count));
    bar.extend(std::iter::repeat_n(empty, length - count));
    bar.push(']');
    Ok(bar)
}

pub(crate) fn display_width(value: &str) -> usize {
    UnicodeWidthStr::width(value)
}

pub(crate) fn column_display_width(value: &str) -> usize {
    let extra = value
        .graphemes(true)
        .filter(|cluster| {
            if display_width(cluster) != 1 {
                return false;
            }
            let Some(glyph) = cluster.nfc().find(|&glyph| glyph.width().unwrap_or(0) > 0) else {
                return false;
            };
            let code = glyph as u32;
            let ranges = crate::font_widths::WIDE;
            let index = ranges.partition_point(|&(start, _)| start <= code);
            index != 0 && code <= ranges[index - 1].1
        })
        .count();
    // The bundled font gives these spacing marks a half-cell advance.
    let halfwidth_marks = value
        .chars()
        .filter(|c| matches!(c, '\u{ff9e}' | '\u{ff9f}'))
        .count();
    display_width(value) + extra + halfwidth_marks
}

pub(crate) fn decode_text_file(bytes: &[u8]) -> Result<String, ()> {
    if let Some(bytes) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| ());
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xff, 0xfe, 0x00, 0x00]) {
        return decode_utf32(bytes, true);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0x00, 0x00, 0xfe, 0xff]) {
        return decode_utf32(bytes, false);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return decode_utf16(bytes, true);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return decode_utf16(bytes, false);
    }
    if let Ok(value) = std::str::from_utf8(bytes) {
        return Ok(value.into());
    }
    brera_core::decode_cp932(bytes, usize::MAX).map_err(|_| ())
}

pub(crate) fn encode_text_file(value: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(value.len() + 3);
    bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
    bytes.extend_from_slice(value.as_bytes());
    bytes
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, ()> {
    let chunks = bytes.chunks_exact(2);
    if !chunks.remainder().is_empty() {
        return Err(());
    }
    let units = chunks.map(|chunk| {
        let pair = [chunk[0], chunk[1]];
        if little_endian {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });
    char::decode_utf16(units)
        .map(|value| value.map_err(|_| ()))
        .collect()
}

fn decode_utf32(bytes: &[u8], little_endian: bool) -> Result<String, ()> {
    let chunks = bytes.chunks_exact(4);
    if !chunks.remainder().is_empty() {
        return Err(());
    }
    chunks
        .map(|chunk| {
            let word = [chunk[0], chunk[1], chunk[2], chunk[3]];
            let value = if little_endian {
                u32::from_le_bytes(word)
            } else {
                u32::from_be_bytes(word)
            };
            char::from_u32(value).ok_or(())
        })
        .collect()
}

pub(crate) fn convert_kana_era(value: &EraString, mode: u8) -> EraString {
    if !matches!(mode, 1..=3) {
        return value.clone();
    }

    let mut result = Vec::with_capacity(value.utf16_len());
    let mut valid_run = String::new();
    for decoded in char::decode_utf16(value.to_utf16()) {
        match decoded {
            Ok(character) if mode == 3 => valid_run.push(character),
            Ok(character) => {
                let character = match mode {
                    1 => hiragana_to_katakana(character),
                    2 => katakana_to_hiragana(character),
                    _ => unreachable!(),
                };
                push_utf16(&mut result, character);
            }
            Err(error) => {
                if mode == 3 {
                    append_full_width_kana(&mut result, &valid_run);
                    valid_run.clear();
                }
                result.push(error.unpaired_surrogate());
            }
        }
    }
    if mode == 3 {
        append_full_width_kana(&mut result, &valid_run);
    }
    EraString::from_utf16(result)
}

fn append_full_width_kana(result: &mut Vec<u16>, value: &str) {
    for character in to_full_width(value).chars().map(katakana_to_hiragana) {
        push_utf16(result, character);
    }
}

fn push_utf16(result: &mut Vec<u16>, character: char) {
    let mut units = [0; 2];
    result.extend_from_slice(character.encode_utf16(&mut units));
}

fn hiragana_to_katakana(value: char) -> char {
    let codepoint = value as u32;
    if (0x3041..=0x3096).contains(&codepoint) || (0x309d..=0x309e).contains(&codepoint) {
        char::from_u32(codepoint + 0x60).unwrap_or(value)
    } else {
        value
    }
}

fn katakana_to_hiragana(value: char) -> char {
    let codepoint = value as u32;
    if (0x30a1..=0x30f6).contains(&codepoint) || (0x30fd..=0x30fe).contains(&codepoint) {
        char::from_u32(codepoint - 0x60).unwrap_or(value)
    } else {
        value
    }
}
pub(crate) fn encoded_length(value: &EraString, language: EastAsianLanguage) -> i64 {
    brera_core::encoded_length(value, language)
}

pub(crate) fn split_print_c_buttons(value: &str) -> Vec<(String, Option<i64>)> {
    split_print_c_buttons_era(&value.into())
        .into_iter()
        .map(|(text, input)| (text.to_string_lossy(), input))
        .collect()
}

pub(crate) fn split_print_c_buttons_era(value: &EraString) -> Vec<(EraString, Option<i64>)> {
    let units = value.to_utf16();
    let starts = utf16_char_starts(&units);
    let mut char_cursor = 0;
    let Some(tokens) = button_tokens(&value.to_string_lossy()) else {
        return vec![(value.clone(), None)];
    };
    let tokens = tokens
        .into_iter()
        .map(|token| match token {
            ButtonToken::Whitespace(text) => EraButtonToken::Whitespace(take_utf16_chars(
                &units,
                &starts,
                &mut char_cursor,
                &text,
            )),
            ButtonToken::Button(text, input) => EraButtonToken::Button(
                take_utf16_chars(&units, &starts, &mut char_cursor, &text),
                input,
            ),
            ButtonToken::Text(text) => {
                EraButtonToken::Text(take_utf16_chars(&units, &starts, &mut char_cursor, &text))
            }
        })
        .collect::<Vec<_>>();
    split_era_button_tokens(tokens)
}

fn split_era_button_tokens(tokens: Vec<EraButtonToken>) -> Vec<(EraString, Option<i64>)> {
    let button_count = tokens
        .iter()
        .filter(|token| matches!(token, EraButtonToken::Button(_, _)))
        .count();
    if button_count == 0 {
        return vec![(
            tokens.into_iter().fold(EraString::new(), |text, token| {
                let value = match token {
                    EraButtonToken::Whitespace(value)
                    | EraButtonToken::Button(value, _)
                    | EraButtonToken::Text(value) => value,
                };
                text.concat(&value)
            }),
            None,
        )];
    }
    if button_count == 1 {
        let input = tokens.iter().find_map(|token| match token {
            EraButtonToken::Button(_, input) => Some(*input),
            _ => None,
        });
        let text = tokens.into_iter().fold(EraString::new(), |text, token| {
            let value = match token {
                EraButtonToken::Whitespace(value)
                | EraButtonToken::Button(value, _)
                | EraButtonToken::Text(value) => value,
            };
            text.concat(&value)
        });
        return vec![(text, input)];
    }

    let first_button = tokens
        .iter()
        .position(|token| matches!(token, EraButtonToken::Button(_, _)))
        .unwrap_or(0);
    let last_button = tokens
        .iter()
        .rposition(|token| matches!(token, EraButtonToken::Button(_, _)))
        .unwrap_or(first_button);
    let before = tokens[..first_button]
        .iter()
        .any(|token| matches!(token, EraButtonToken::Text(_)));
    let after = tokens[last_button + 1..]
        .iter()
        .any(|token| matches!(token, EraButtonToken::Text(_)));
    let align_right = !before && after;
    let align_left = before && !after;
    let align_flexible = !align_right && !align_left;
    let mut result = Vec::new();
    let mut buffer = EraString::new();
    let mut input = None;
    let mut state = 0_u8;
    for token in tokens {
        match token {
            EraButtonToken::Whitespace(text) => {
                if state == 3 && align_flexible && text.to_string_lossy().chars().count() >= 2 {
                    reduce_era_button_segment(&mut result, &mut buffer, &mut input);
                    state = 0;
                }
                buffer = buffer.concat(&text);
            }
            EraButtonToken::Button(text, value) => {
                if state & 1 != 0 || align_right {
                    reduce_era_button_segment(&mut result, &mut buffer, &mut input);
                    buffer = buffer.concat(&text);
                    input = Some(value);
                    state = 1;
                } else if align_left {
                    buffer = buffer.concat(&text);
                    input = Some(value);
                    reduce_era_button_segment(&mut result, &mut buffer, &mut input);
                    state = 0;
                } else {
                    buffer = buffer.concat(&text);
                    input = Some(value);
                    state = 1;
                }
            }
            EraButtonToken::Text(text) => {
                buffer = buffer.concat(&text);
                state |= 2;
            }
        }
    }
    reduce_era_button_segment(&mut result, &mut buffer, &mut input);
    result
}

fn reduce_era_button_segment(
    result: &mut Vec<(EraString, Option<i64>)>,
    buffer: &mut EraString,
    input: &mut Option<i64>,
) {
    if !buffer.is_empty() {
        result.push((std::mem::take(buffer), input.take()));
    }
}

enum ButtonToken {
    Whitespace(String),
    Button(String, i64),
    Text(String),
}

enum EraButtonToken {
    Whitespace(EraString),
    Button(EraString, i64),
    Text(EraString),
}

fn button_tokens(value: &str) -> Option<Vec<ButtonToken>> {
    let mut result = Vec::new();
    let mut cursor = 0;
    while cursor < value.len() {
        let rest = &value[cursor..];
        let character = rest.chars().next().unwrap_or_default();
        if is_era_whitespace(character) {
            let length = rest
                .char_indices()
                .find(|(_, value)| !is_era_whitespace(*value))
                .map_or(rest.len(), |(index, _)| index);
            result.push(ButtonToken::Whitespace(rest[..length].into()));
            cursor += length;
            continue;
        }
        if character == ']' {
            return None;
        }
        if character == '[' {
            let end = rest.find(']')?;
            if rest[1..end].contains('[') {
                return None;
            }
            let length = end + 1;
            if let Some(input) = parse_button_value(&rest[1..end]) {
                result.push(ButtonToken::Button(rest[..length].into(), input));
            } else {
                result.push(ButtonToken::Text(rest[..length].into()));
            }
            cursor += length;
            continue;
        }
        let length = rest
            .char_indices()
            .skip(1)
            .find(|(_, value)| is_era_whitespace(*value) || matches!(value, '[' | ']'))
            .map_or(rest.len(), |(index, _)| index);
        result.push(ButtonToken::Text(rest[..length].into()));
        cursor += length;
    }
    Some(result)
}

fn utf16_char_starts(units: &[u16]) -> Vec<usize> {
    let mut starts = Vec::with_capacity(units.len() + 1);
    let mut cursor = 0;
    while cursor < units.len() {
        starts.push(cursor);
        cursor += decode_utf16_at(units, cursor).1;
    }
    starts.push(units.len());
    starts
}

fn take_utf16_chars(units: &[u16], starts: &[usize], cursor: &mut usize, text: &str) -> EraString {
    let end = *cursor + text.chars().count();
    let value = EraString::from_utf16(units[starts[*cursor]..starts[end]].iter().copied());
    *cursor = end;
    value
}

fn decode_utf16_at(units: &[u16], cursor: usize) -> (Option<char>, usize) {
    let unit = units[cursor];
    if (0xd800..=0xdbff).contains(&unit) {
        if let Some(&low) = units.get(cursor + 1)
            && (0xdc00..=0xdfff).contains(&low)
        {
            let codepoint =
                0x1_0000 + ((u32::from(unit) - 0xd800) << 10) + (u32::from(low) - 0xdc00);
            return (char::from_u32(codepoint), 2);
        }
        return (None, 1);
    }
    if (0xdc00..=0xdfff).contains(&unit) {
        return (None, 1);
    }
    (
        Some(char::from_u32(u32::from(unit)).expect("non-surrogate UTF-16 unit")),
        1,
    )
}

fn is_era_whitespace(value: char) -> bool {
    matches!(
        value,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{0085}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
    )
}

fn parse_button_value(value: &str) -> Option<i64> {
    let value = value.trim_matches(is_era_whitespace);
    static NUMERIC_CORE: OnceLock<Regex> = OnceLock::new();
    if !NUMERIC_CORE
        .get_or_init(|| {
            Regex::new(r"^(0[xXbB])?[+-]?[0-9]+([eEpP][0-9]+)?$")
                .expect("numeric button regex is valid")
        })
        .is_match(value)
    {
        return None;
    }
    let (radix, digits) = if let Some(value) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        (16, value)
    } else if let Some(value) = value
        .strip_prefix("0b")
        .or_else(|| value.strip_prefix("0B"))
    {
        (2, value)
    } else {
        (10, value)
    };
    let marker = digits.char_indices().find(|(_, value)| {
        if radix == 16 {
            matches!(value, 'p' | 'P')
        } else {
            matches!(value, 'e' | 'E' | 'p' | 'P')
        }
    });
    let Some((index, marker)) = marker else {
        return i64::from_str_radix(digits, radix).ok();
    };
    let significand = i64::from_str_radix(&digits[..index], radix).ok()?;
    let exponent = u32::from_str_radix(&digits[index + marker.len_utf8()..], radix).ok()?;
    if exponent > 63 {
        return None;
    }
    let base = if matches!(marker, 'p' | 'P') { 2 } else { 10 };
    (0..exponent).try_fold(significand, |value, _| value.checked_mul(base))
}

pub(crate) fn encoded_substring(
    value: &brera_core::EraString,
    start: i32,
    length: i32,
    language: EastAsianLanguage,
) -> brera_core::EraString {
    let units = value.to_utf16();
    let total = units
        .iter()
        .map(|unit| encoded_utf16_unit_length(*unit, language))
        .sum::<i32>();
    if start >= total || length == 0 {
        return brera_core::EraString::new();
    }
    let length = if length < 0 || length > total {
        total
    } else {
        length
    };
    if start <= 0 && length == total {
        return value.clone();
    }
    let mut cursor = 0;
    if start > 0 {
        let mut bytes = 0;
        while cursor < units.len() {
            bytes += encoded_utf16_unit_length(units[cursor], language);
            cursor += 1;
            if bytes >= start {
                break;
            }
        }
        if cursor >= units.len() {
            return brera_core::EraString::new();
        }
    }
    let begin = cursor;
    let mut bytes = 0;
    while cursor < units.len() {
        bytes += encoded_utf16_unit_length(units[cursor], language);
        cursor += 1;
        if bytes >= length {
            break;
        }
    }
    brera_core::EraString::from_utf16(units[begin..cursor].iter().copied())
}

pub(crate) fn utf16_substring(
    value: &brera_core::EraString,
    start: i32,
    length: i32,
) -> brera_core::EraString {
    let units = value.to_utf16();
    let total = units.len() as i32;
    if start >= total || length == 0 {
        return brera_core::EraString::new();
    }
    let mut length = if length < 0 || length > total {
        total
    } else {
        length
    };
    let start = start.max(0);
    if start == 0 && length == total {
        return value.clone();
    }
    if start.saturating_add(length) > total {
        length = total - start;
    }
    brera_core::EraString::from_utf16(
        units[start as usize..(start + length) as usize]
            .iter()
            .copied(),
    )
}

pub(crate) fn string_find(
    target: &brera_core::EraString,
    word: &brera_core::EraString,
    start: i32,
    unicode: bool,
    language: EastAsianLanguage,
) -> i64 {
    let target_units = target.to_utf16();
    let word_units = word.to_utf16();
    let start = if unicode {
        start
    } else {
        encoded_index_to_utf16(&target_units, start, language)
    };
    if start < 0 || start as usize >= target_units.len() {
        return -1;
    }
    let Some(offset) = find_utf16(&target_units[start as usize..], &word_units) else {
        return -1;
    };
    let index = start as usize + offset;
    if unicode || index == 0 {
        return index as i64;
    }
    encoded_length_utf16(target_units[..index].iter().copied(), language)
}

pub(crate) fn find_utf16(target: &[u16], word: &[u16]) -> Option<usize> {
    if word.is_empty() {
        return Some(0);
    }
    if word.len() <= 16 {
        return target.windows(word.len()).position(|value| value == word);
    }
    if word.len() > target.len() {
        return None;
    }
    let mut prefix = vec![0_usize; word.len()];
    for index in 1..word.len() {
        let mut length = prefix[index - 1];
        while length > 0 && word[index] != word[length] {
            length = prefix[length - 1];
        }
        prefix[index] = length + usize::from(word[index] == word[length]);
    }
    let mut length = 0;
    for (index, value) in target.iter().enumerate() {
        while length > 0 && *value != word[length] {
            length = prefix[length - 1];
        }
        length += usize::from(*value == word[length]);
        if length == word.len() {
            return Some(index + 1 - length);
        }
    }
    None
}

fn encoded_index_to_utf16(units: &[u16], index: i32, language: EastAsianLanguage) -> i32 {
    if index <= 0 {
        return 0;
    }
    let mut bytes = 0;
    for (offset, unit) in units.iter().enumerate() {
        bytes += encoded_utf16_unit_length(*unit, language);
        if bytes >= index {
            return offset as i32 + 1;
        }
    }
    units.len() as i32
}

fn encoded_length_utf16(units: impl IntoIterator<Item = u16>, language: EastAsianLanguage) -> i64 {
    units
        .into_iter()
        .map(|unit| i64::from(encoded_utf16_unit_length(unit, language)))
        .sum()
}

fn encoded_utf16_unit_length(unit: u16, language: EastAsianLanguage) -> i32 {
    brera_core::encoded_unit_length(unit, language)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct ChoiceWhitespaceCase {
        text: String,
        parts: Vec<ChoiceWhitespacePart>,
    }

    #[derive(Deserialize)]
    struct ChoiceWhitespacePart {
        text: String,
        input: Option<String>,
    }

    #[test]
    fn detects_text_file_encodings_and_writes_utf8_bom() {
        assert_eq!(decode_text_file(&[0xef, 0xbb, 0xbf, b'a']).unwrap(), "a");
        assert_eq!(
            decode_text_file(&[0xff, 0xfe, b'a', 0, 0x42, 0x30]).unwrap(),
            "aあ"
        );
        assert_eq!(decode_text_file(&[0x82, 0xa0]).unwrap(), "あ");
        assert_eq!(
            decode_text_file(&[0xa0, 0xfd, 0xfe, 0xff]).unwrap(),
            "\u{f8f0}\u{f8f1}\u{f8f2}\u{f8f3}"
        );
        assert!(decode_text_file(&[0xff, 0xfe, 0]).is_err());
        assert_eq!(encode_text_file("a"), [0xef, 0xbb, 0xbf, b'a']);
    }

    #[test]
    fn creates_bars_without_overflowing_the_ratio() {
        assert_eq!(
            create_bar(i64::MAX, i64::MAX, 10, '#', '-').unwrap(),
            "[##########]"
        );
        assert_eq!(
            create_bar(i64::MIN, i64::MAX, 10, '#', '-').unwrap(),
            "[----------]"
        );
    }

    #[test]
    fn measures_and_slices_legacy_encodings() {
        assert_eq!(
            encoded_length(&"A한글".into(), EastAsianLanguage::Korean),
            5
        );
        for language in [
            EastAsianLanguage::Japanese,
            EastAsianLanguage::Korean,
            EastAsianLanguage::ChineseHans,
            EastAsianLanguage::ChineseHant,
        ] {
            assert_eq!(encoded_length(&"😀".into(), language), 2);
        }
        assert_eq!(
            encoded_substring(&"A한글".into(), 1, 2, EastAsianLanguage::Korean).to_string_lossy(),
            "한"
        );
        assert_eq!(
            string_find(
                &"A한글".into(),
                &"글".into(),
                0,
                false,
                EastAsianLanguage::Korean
            ),
            3
        );
    }

    #[test]
    fn preserves_utf16_positions() {
        assert_eq!(
            utf16_substring(&"A😀한".into(), 1, 2).to_string_lossy(),
            "😀"
        );
        assert_eq!(utf16_substring(&"😀".into(), 0, 1).to_utf16(), [0xd83d]);
        assert_eq!(
            string_find(
                &"A😀한".into(),
                &"한".into(),
                0,
                true,
                EastAsianLanguage::Japanese
            ),
            3
        );
    }

    #[test]
    fn string_find_preserves_unpaired_utf16_units() {
        let target = brera_core::EraString::from_utf16([b'A' as u16, 0xd800, b'B' as u16]);
        let high = brera_core::EraString::from_utf16([0xd800]);
        assert_eq!(
            string_find(&target, &high, 0, true, EastAsianLanguage::Japanese),
            1
        );
        assert_eq!(
            string_find(&target, &high, 0, false, EastAsianLanguage::Japanese),
            1
        );
    }

    #[test]
    fn encoded_string_find_handles_offsets_inside_and_after_multibyte_units() {
        let target = "A한글B".into();
        let word = "글".into();
        for (start, expected) in [
            (-1, 3),
            (0, 3),
            (1, 3),
            (2, 3),
            (3, 3),
            (4, -1),
            (6, -1),
            (100, -1),
        ] {
            assert_eq!(
                string_find(&target, &word, start, false, EastAsianLanguage::Korean),
                expected
            );
        }
    }

    #[test]
    fn long_utf16_search_handles_overlapping_prefixes_and_surrogates() {
        let mut target = vec![u16::from(b'a'); 100_000];
        target.push(0xd800);
        let mut word = vec![u16::from(b'a'); 1_024];
        word.push(0xd800);
        assert_eq!(find_utf16(&target, &word), Some(98_976));
        *word.last_mut().unwrap() = 0xdc00;
        assert_eq!(find_utf16(&target, &word), None);

        let mut seed = 7_u32;
        for length in 17..80 {
            let mut next = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [0x61, 0x62, 0xd800, 0xdc00][(seed >> 16) as usize % 4]
            };
            let target: Vec<_> = (0..length * 4).map(|_| next()).collect();
            for start in [0, length / 2, length * 2] {
                let word = &target[start..start + length];
                assert_eq!(
                    find_utf16(&target, word),
                    target.windows(length).position(|value| value == word)
                );
            }
        }
    }

    #[test]
    fn measures_unicode_display_cells() {
        assert_eq!(display_width("ASCII"), 5);
        assert_eq!(display_width("한글"), 4);
        assert_eq!(display_width("e\u{301}"), 1);
        assert_eq!(display_width("ｶ"), 1);
        assert_eq!(display_width("🙂"), 2);
    }

    #[test]
    fn measures_column_cells_with_builtin_font_advances() {
        for (text, width) in [
            ("Ａ―Ｂ―![002]", 14),
            ("[004] - ＡＢ ＣＤ·ＥＦ", 23),
            ("αéｶ", 5),
            ("ｶﾞ", 2),
            ("ﾊﾟ", 2),
            ("ﾞﾟ", 2),
            ("カ\u{3099}", 2),
            ("e\u{301}", 2),
            ("\u{301}", 0),
            ("한", 2),
            ("©\u{fe0f}", 2),
            ("👨‍👩‍👧‍👦", 2),
            ("لا", 1),
        ] {
            assert_eq!(column_display_width(text), width, "{text}");
        }
        assert_eq!(display_width("―·"), 2);
    }

    #[test]
    fn converts_forced_kana_modes() {
        assert_eq!(
            convert_kana_era(&"かなゔゝゞ".into(), 1).to_string_lossy(),
            "カナヴヽヾ"
        );
        assert_eq!(
            convert_kana_era(&"カナヴヽヾ".into(), 2).to_string_lossy(),
            "かなゔゝゞ"
        );
        assert_eq!(
            convert_kana_era(&"ｶﾞ abc 123".into(), 3).to_string_lossy(),
            "が　ａｂｃ　１２３"
        );
        assert_eq!(
            convert_kana_era(&"カナ".into(), 0).to_string_lossy(),
            "カナ"
        );
    }

    #[test]
    fn forced_kana_preserves_unpaired_utf16_units() {
        let value = EraString::from_utf16([0xd800, 'ｶ' as u16, 0xdc00]);
        assert_eq!(convert_kana_era(&value, 0).to_utf16(), value.to_utf16());
        assert_eq!(
            convert_kana_era(&value, 1).to_utf16(),
            [0xd800, 'ｶ' as u16, 0xdc00]
        );
        assert_eq!(
            convert_kana_era(&value, 3).to_utf16(),
            [0xd800, 'か' as u16, 0xdc00]
        );
    }

    #[test]
    fn splits_print_c_buttons_like_emu_ee() {
        assert_eq!(
            split_print_c_buttons(" [12] One "),
            [(" [12] One ".into(), Some(12))]
        );
        assert_eq!(
            split_print_c_buttons("[1] One  [2] Two"),
            [("[1] One  ".into(), Some(1)), ("[2] Two".into(), Some(2))]
        );
        assert_eq!(
            split_print_c_buttons("One [0x10]  Two [0b-10]"),
            [
                ("One [0x10]".into(), Some(16)),
                ("  Two [0b-10]".into(), Some(-2))
            ]
        );
        assert_eq!(
            split_print_c_buttons("[1e2] [2p3]"),
            [("[1e2] ".into(), Some(100)), ("[2p3]".into(), Some(16))]
        );
        assert_eq!(split_print_c_buttons("[name]"), [("[name]".into(), None)]);
        assert_eq!(split_print_c_buttons("[0xFF]"), [("[0xFF]".into(), None)]);
        assert_eq!(
            split_print_c_buttons("[1] broken ["),
            [("[1] broken [".into(), None)]
        );
        assert_eq!(split_print_c_buttons("[[1]]"), [("[[1]]".into(), None)]);
    }

    #[test]
    fn splits_print_c_buttons_without_normalizing_raw_utf16() {
        let value = EraString::from_utf16([
            0xd800,
            b' ' as u16,
            b'[' as u16,
            b'1' as u16,
            b']' as u16,
            b' ' as u16,
            b'O' as u16,
            b'n' as u16,
            b'e' as u16,
            b' ' as u16,
            b' ' as u16,
            b'[' as u16,
            b'2' as u16,
            b']' as u16,
            b' ' as u16,
            b'T' as u16,
            b'w' as u16,
            b'o' as u16,
        ]);
        let parts = split_print_c_buttons_era(&value);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].1, Some(1));
        assert_eq!(parts[1].1, Some(2));
        assert_eq!(parts[0].0.to_utf16()[0], 0xd800);
        assert_eq!(
            parts[0].0.to_utf16(),
            [
                0xd800,
                b' ' as u16,
                b'[' as u16,
                b'1' as u16,
                b']' as u16,
                b' ' as u16,
                b'O' as u16,
                b'n' as u16,
                b'e' as u16
            ]
        );
        assert_eq!(parts[1].0.to_string_lossy(), "  [2] Two");
    }

    #[test]
    fn matches_shared_choice_whitespace_cases() {
        let cases: Vec<ChoiceWhitespaceCase> =
            serde_json::from_str(include_str!("../../../tests/choice-whitespace-cases.json"))
                .expect("choice whitespace fixture is valid");
        for case in cases {
            let expected = case
                .parts
                .into_iter()
                .map(|part| {
                    (
                        part.text,
                        part.input
                            .map(|value| value.parse::<i64>().expect("integer input")),
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(split_print_c_buttons(&case.text), expected, "{}", case.text);
        }
    }
}
