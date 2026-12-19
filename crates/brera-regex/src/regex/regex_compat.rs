use std::{collections::HashSet, sync::Arc};

use fancy_regex::{Captures, Error, Regex, RegexBuilder, RegexInput};

use brera_string::EraString;

const MAX_REPLACEMENT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum ReplaceError {
    Regex(Error),
    RegexRuntime(Error),
    OutputTooLarge,
    InvalidPattern(String),
}

#[derive(Clone, Debug)]
pub struct CompiledRegex {
    engine: Engine,
    layout: Arc<super::regex_group_layout::GroupLayout>,
}

#[derive(Clone, Debug)]
enum Engine {
    Native(Regex),
    Linear(super::regex_linear::LinearRegex),
    Shared(super::regex_shared::SharedRegex),
}

#[derive(Clone, Copy, Debug)]
pub struct RegexMatch<'t> {
    text: &'t str,
    start: usize,
    end: usize,
}

impl<'t> RegexMatch<'t> {
    pub fn start(&self) -> usize {
        self.start
    }
    pub fn end(&self) -> usize {
        self.end
    }
    pub fn as_str(&self) -> &'t str {
        &self.text[self.start..self.end]
    }
}

enum CaptureData<'t> {
    Native(Captures<'t, str>),
    Shared(Vec<Option<(usize, usize)>>),
}

fn next_regex_position(text: &str, start: usize, end: usize) -> usize {
    if start != end {
        return end;
    }
    text[end..].chars().next().map_or_else(
        || text.len().saturating_add(1),
        |character| end + character.len_utf8(),
    )
}

pub struct DotnetCaptures<'t> {
    text: &'t str,
    captures: CaptureData<'t>,
    layout: Arc<super::regex_group_layout::GroupLayout>,
}

impl<'t> DotnetCaptures<'t> {
    pub fn len(&self) -> usize {
        self.layout.numbers.len()
    }
    pub fn is_empty(&self) -> bool {
        self.layout.numbers.is_empty()
    }
    pub fn contains_group(&self, number: usize) -> bool {
        self.layout.numbers.binary_search(&number).is_ok()
    }
    pub fn get(&self, number: usize) -> Option<RegexMatch<'t>> {
        self.get_by_ordinal(self.layout.numbers.binary_search(&number).ok()?)
    }
    pub fn get_by_ordinal(&self, index: usize) -> Option<RegexMatch<'t>> {
        let (start, end) = match &self.captures {
            CaptureData::Native(captures) => {
                let capture = captures.get(*self.layout.slot_to_physical.get(index)?)?;
                (capture.start(), capture.end())
            }
            CaptureData::Shared(captures) => {
                let internal = *self.layout.public_to_internal.get(index)?;
                (*captures.get(internal)?)?
            }
        };
        Some(RegexMatch {
            text: self.text,
            start,
            end,
        })
    }
    pub fn name(&self, name: &str) -> Option<RegexMatch<'t>> {
        self.get(*self.layout.names.get(name)?)
    }
}

impl CompiledRegex {
    pub fn captures_len(&self) -> usize {
        self.layout.numbers.len()
    }

    pub fn captures_iter<'r, 't>(
        &'r self,
        text: &'t str,
    ) -> impl Iterator<Item = Result<DotnetCaptures<'t>, Error>> + 'r
    where
        't: 'r,
    {
        let mut from = 0;
        let mut done = false;
        let mut continued = true;
        let mut g_anchor = 0;
        std::iter::from_fn(move || {
            if done {
                return None;
            }
            let captures = match &self.engine {
                Engine::Native(regex) => {
                    let input = RegexInput::new(text).from_pos(from);
                    let input = if continued {
                        input
                    } else {
                        input.continue_from_previous_match_end(false)
                    };
                    regex
                        .captures_input(input)
                        .map(|captures| captures.map(CaptureData::Native))
                }
                Engine::Linear(regex) => regex
                    .find(text, from, g_anchor)
                    .map(|captures| captures.map(CaptureData::Shared)),
                Engine::Shared(regex) => regex
                    .find(text, from, g_anchor)
                    .map(|captures| captures.map(CaptureData::Shared)),
            };
            match captures {
                Ok(Some(captures)) => {
                    let (start, end) = match &captures {
                        CaptureData::Native(captures) => {
                            let capture = captures.get(0).expect("whole regex match");
                            (capture.start(), capture.end())
                        }
                        CaptureData::Shared(captures) => captures[0].expect("whole regex match"),
                    };
                    from = next_regex_position(text, start, end);
                    g_anchor = end;
                    continued = start != end;
                    done = from > text.len();
                    Some(Ok(DotnetCaptures {
                        text,
                        captures,
                        layout: Arc::clone(&self.layout),
                    }))
                }
                Ok(None) => {
                    done = true;
                    None
                }
                Err(error) => {
                    done = true;
                    Some(Err(error))
                }
            }
        })
    }

    pub fn find<'r, 't>(&'r self, text: &'t str) -> Result<Option<RegexMatch<'t>>, Error>
    where
        't: 'r,
    {
        match &self.engine {
            Engine::Native(regex) => regex.find(text).map(|found| {
                found.map(|found| RegexMatch {
                    text,
                    start: found.start(),
                    end: found.end(),
                })
            }),
            Engine::Linear(_) | Engine::Shared(_) => self
                .captures_iter(text)
                .next()
                .transpose()
                .map(|captures| captures.and_then(|captures| captures.get(0))),
        }
    }

    pub fn find_iter<'r, 't>(
        &'r self,
        text: &'t str,
    ) -> impl Iterator<Item = Result<RegexMatch<'t>, Error>> + 'r
    where
        't: 'r,
    {
        let mut from = 0;
        let mut done = false;
        let mut continued = true;
        let mut g_anchor = 0;
        std::iter::from_fn(move || {
            if done {
                return None;
            }
            let found = match &self.engine {
                Engine::Native(regex) => {
                    let input = RegexInput::new(text).from_pos(from);
                    let input = if continued {
                        input
                    } else {
                        input.continue_from_previous_match_end(false)
                    };
                    regex
                        .find_input(input)
                        .map(|found| found.map(|found| (found.start(), found.end())))
                }
                Engine::Linear(regex) => regex.find(text, from, g_anchor).map(|captures| {
                    captures.map(|captures| captures[0].expect("whole regex match"))
                }),
                Engine::Shared(regex) => regex.find(text, from, g_anchor).map(|captures| {
                    captures.map(|captures| captures[0].expect("whole regex match"))
                }),
            };
            match found {
                Ok(Some((start, end))) => {
                    from = next_regex_position(text, start, end);
                    g_anchor = end;
                    continued = start != end;
                    done = from > text.len();
                    Some(Ok(RegexMatch { text, start, end }))
                }
                Ok(None) => {
                    done = true;
                    None
                }
                Err(error) => {
                    done = true;
                    Some(Err(error))
                }
            }
        })
    }

    pub fn try_replacen<F>(
        &self,
        text: &str,
        limit: usize,
        mut replacement: F,
    ) -> Result<String, ReplaceError>
    where
        F: FnMut(&DotnetCaptures<'_>) -> String,
    {
        let mut output = String::new();
        let mut previous = 0;
        for (index, captures) in self.captures_iter(text).enumerate() {
            if limit != 0 && index >= limit {
                break;
            }
            let captures = captures.map_err(ReplaceError::RegexRuntime)?;
            let whole = captures.get(0).expect("whole regex match");
            append(&mut output, &text[previous..whole.start()])?;
            append(&mut output, &replacement(&captures))?;
            previous = whole.end();
        }
        append(&mut output, &text[previous..])?;
        Ok(output)
    }
}

const UTF16_SENTINEL_START: u32 = 0xf0000;
const UTF16_SENTINEL_COUNT: u32 = 0x800;

pub fn encode_regex_text(value: &EraString) -> String {
    if let Some(text) = value
        .as_str()
        .filter(|text| text.chars().all(|value| value <= '\u{ffff}'))
    {
        return text.to_owned();
    }
    value
        .to_utf16()
        .into_iter()
        .map(encode_regex_unit)
        .collect()
}

pub fn decode_regex_text(value: &str) -> EraString {
    if value.chars().all(|value| value <= '\u{ffff}') {
        return EraString::from(value);
    }
    let mut units = Vec::new();
    for character in value.chars() {
        let scalar = character as u32;
        if (UTF16_SENTINEL_START..UTF16_SENTINEL_START + UTF16_SENTINEL_COUNT).contains(&scalar) {
            units.push(0xd800 + (scalar - UTF16_SENTINEL_START) as u16);
        } else {
            let mut buffer = [0; 2];
            units.extend(character.encode_utf16(&mut buffer).iter().copied());
        }
    }
    EraString::from_utf16(units)
}

pub fn compile_regex_utf16(pattern: &EraString) -> Result<CompiledRegex, ReplaceError> {
    let source = pattern.to_string_lossy();
    if has_unsupported_dotnet_regex(&source) {
        return Err(ReplaceError::InvalidPattern(
            "regex syntax is not supported by .NET".into(),
        ));
    }
    let encoded = super::regex_utf16_pattern::encode_pattern(pattern)
        .map_err(ReplaceError::InvalidPattern)?;
    let mut layout =
        super::regex_group_layout::prepare(&encoded).map_err(ReplaceError::InvalidPattern)?;
    let mut backend = std::mem::take(&mut layout.backend);
    if backend.len() > super::regex_utf16_pattern::MAX_PATTERN_BYTES {
        return Err(ReplaceError::InvalidPattern(
            "UTF-16 regex pattern exceeds its size limit".into(),
        ));
    }
    let engine =
        if layout.shared || has_case_insensitive_option(&backend) || has_lookbehind(&backend) {
            Engine::Shared(
                super::regex_shared::SharedRegex::new(
                    &backend,
                    &layout.internal_physical_to_slot,
                    &layout.internal_physical_subtractions,
                    layout.internal_slots,
                )
                .map_err(ReplaceError::Regex)?,
            )
        } else {
            backend = super::regex_utf16_pattern::normalize_single_atom_repeats(&backend)
                .map_err(ReplaceError::InvalidPattern)?;
            if layout.numbers.len() == 1
                && let Some(normalized) =
                    super::regex_utf16_pattern::normalize_standalone_nullable_repeat(&backend)
            {
                RegexBuilder::new(&backend)
                    .allow_input_assertion_overrides(true)
                    .build()
                    .map_err(ReplaceError::Regex)?;
                backend = normalized;
            }
            match super::regex_linear::LinearRegex::new(
                &backend,
                &layout.internal_physical_to_slot,
                &layout.internal_physical_subtractions,
                layout.internal_slots,
            )
            .map_err(ReplaceError::Regex)?
            {
                Some(regex) => Engine::Linear(regex),
                None if super::regex_linear::requires_compatible_repeat(&backend)
                    .map_err(ReplaceError::Regex)? =>
                {
                    Engine::Shared(
                        super::regex_shared::SharedRegex::new(
                            &backend,
                            &layout.internal_physical_to_slot,
                            &layout.internal_physical_subtractions,
                            layout.internal_slots,
                        )
                        .map_err(ReplaceError::Regex)?,
                    )
                }
                None => Engine::Native(
                    RegexBuilder::new(&backend)
                        .allow_input_assertion_overrides(true)
                        .build()
                        .map_err(ReplaceError::Regex)?,
                ),
            }
        };
    Ok(CompiledRegex {
        engine,
        layout: Arc::new(layout),
    })
}

fn has_lookbehind(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut index = 0;
    let mut class_depth = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'[' => {
                class_depth += 1;
                index += 1;
            }
            b']' if class_depth != 0 => {
                class_depth -= 1;
                index += 1;
            }
            b'(' if class_depth == 0 && pattern[index..].starts_with("(?#") => {
                index += pattern[index..]
                    .find(')')
                    .map_or(pattern.len() - index, |end| end + 1);
            }
            b'(' if class_depth == 0
                && (pattern[index..].starts_with("(?<=")
                    || pattern[index..].starts_with("(?<!")) =>
            {
                return true;
            }
            _ => index += 1,
        }
    }
    false
}

fn has_case_insensitive_option(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut index = 0;
    let mut class = false;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'[' => {
                class = true;
                index += 1;
            }
            b']' if class => {
                class = false;
                index += 1;
            }
            b'(' if !class && bytes.get(index + 1) == Some(&b'?') => {
                let mut cursor = index + 2;
                let mut enabled = true;
                while let Some(&unit) = bytes.get(cursor) {
                    match unit {
                        b'-' => enabled = false,
                        b'i' if enabled => return true,
                        b':' | b')' => break,
                        b'a'..=b'z' | b'A'..=b'Z' => {}
                        _ => break,
                    }
                    cursor += 1;
                }
                index += 2;
            }
            _ => index += 1,
        }
    }
    false
}

pub fn count_dotnet_utf16(pattern: &EraString, source: &EraString) -> Result<usize, ReplaceError> {
    let encoded_source = encode_regex_text(source);
    let regex = compile_regex_utf16(pattern)?;
    regex
        .find_iter(&encoded_source)
        .try_fold(0_usize, |count, result| {
            result
                .map(|_| count + 1)
                .map_err(ReplaceError::RegexRuntime)
        })
}

pub fn replace_dotnet_utf16(
    pattern: &EraString,
    source: &EraString,
    replacement: &EraString,
) -> Result<EraString, ReplaceError> {
    let regex = compile_regex_utf16(pattern)?;
    let encoded = replace_dotnet(
        &regex,
        &encode_regex_text(source),
        &encode_regex_text(replacement),
    )?;
    Ok(decode_regex_text(&encoded))
}

fn encode_regex_unit(unit: u16) -> char {
    char::from_u32(if is_surrogate(unit) {
        UTF16_SENTINEL_START + u32::from(unit - 0xd800)
    } else {
        u32::from(unit)
    })
    .expect("UTF-16 regex encoding scalar")
}

fn is_surrogate(unit: u16) -> bool {
    (0xd800..=0xdfff).contains(&unit)
}

impl From<Error> for ReplaceError {
    fn from(error: Error) -> Self {
        Self::Regex(error)
    }
}

pub fn has_unsupported_dotnet_regex(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut index = 0;
    let mut in_class = false;
    let mut free_spacing = false;
    let mut spacing_scopes = Vec::new();
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                if let Some(&next) = bytes.get(index + 1) {
                    if matches!(next, b'K' | b'h' | b'H' | b'R' | b'N') {
                        return true;
                    }
                    index += 1 + pattern[index + 1..].chars().next().unwrap().len_utf8();
                } else {
                    index += 1;
                }
            }
            b'[' => {
                in_class = true;
                index += 1;
            }
            b']' if in_class => {
                in_class = false;
                index += 1;
            }
            b'#' if free_spacing && !in_class => {
                index += 1;
                while bytes.get(index).is_some_and(|value| *value != b'\n') {
                    index += pattern[index..].chars().next().unwrap().len_utf8();
                }
            }
            b'\x0c' if free_spacing && !in_class => index += 1,
            b'(' if !in_class => {
                if pattern[index..].starts_with("(?#") {
                    index += pattern[index..]
                        .find(')')
                        .map_or(pattern.len() - index, |offset| offset + 1);
                    continue;
                }
                if pattern[index..].starts_with("(?P") {
                    return true;
                }
                if pattern[index..].starts_with("(?<__brera_internal_cond_") {
                    let begin = index + 3;
                    if let Some(end) = pattern[begin..].find('>')
                        && pattern[begin..begin + end].ends_with('$')
                    {
                        return true;
                    }
                }
                if pattern[index..].starts_with("(?") {
                    let mut cursor = index + 2;
                    let previous_spacing = free_spacing;
                    let mut enabled = true;
                    let mut consumed = false;
                    while let Some(&flag) = bytes.get(cursor) {
                        if matches!(flag, b'U' | b'u' | b'R') {
                            return true;
                        }
                        match flag {
                            b'x' => free_spacing = enabled,
                            b'-' => enabled = false,
                            b'i' | b'm' | b'n' | b's' => {}
                            b':' if cursor > index + 2 => {
                                spacing_scopes.push(previous_spacing);
                                index = cursor + 1;
                                consumed = true;
                                break;
                            }
                            b')' if cursor > index + 2 => {
                                index = cursor + 1;
                                consumed = true;
                                break;
                            }
                            _ => {
                                free_spacing = previous_spacing;
                                break;
                            }
                        }
                        cursor += 1;
                    }
                    if consumed {
                        continue;
                    }
                }
                spacing_scopes.push(free_spacing);
                index += 1;
            }
            b')' if !in_class => {
                free_spacing = spacing_scopes.pop().unwrap_or(false);
                index += 1;
            }
            _ => {
                index += pattern[index..].chars().next().unwrap().len_utf8();
            }
        }
    }
    false
}

pub fn replace_dotnet(
    regex: &CompiledRegex,
    source: &str,
    replacement: &str,
) -> Result<String, ReplaceError> {
    validate_replacement(replacement)?;
    let names = regex
        .layout
        .names
        .keys()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let mut output = String::new();
    let mut previous = 0;
    for captures in regex.captures_iter(source) {
        let captures = captures.map_err(ReplaceError::RegexRuntime)?;
        let whole = captures
            .get(0)
            .expect("replacement requires a complete match");
        append(&mut output, &source[previous..whole.start()])?;
        expand_replacement(&captures, &names, source, replacement, &mut output)?;
        previous = whole.end();
    }
    append(&mut output, &source[previous..])?;
    Ok(output)
}

fn validate_replacement(replacement: &str) -> Result<(), ReplaceError> {
    let bytes = replacement.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'$' || index + 1 == bytes.len() {
            index += 1;
            continue;
        }
        if bytes[index + 1] == b'$' {
            index += 2;
            continue;
        }
        index += 1;
        if bytes[index] == b'{' {
            index += 1;
        }
        let mut number = 0_i32;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            number = number
                .checked_mul(10)
                .and_then(|number| number.checked_add(i32::from(bytes[index] - b'0')))
                .ok_or_else(|| {
                    ReplaceError::InvalidPattern(
                        "replacement group number exceeds 2147483647".into(),
                    )
                })?;
            index += 1;
        }
    }
    Ok(())
}

fn expand_replacement(
    captures: &DotnetCaptures<'_>,
    names: &HashSet<&str>,
    source: &str,
    replacement: &str,
    output: &mut String,
) -> Result<(), ReplaceError> {
    let whole = captures
        .get(0)
        .expect("replacement requires a complete match");
    let bytes = replacement.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'$' || index + 1 == bytes.len() {
            let character = replacement[index..].chars().next().expect("valid UTF-8");
            append(output, character.encode_utf8(&mut [0; 4]))?;
            index += character.len_utf8();
            continue;
        }
        let next = bytes[index + 1];
        match next {
            b'$' => append(output, "$")?,
            b'&' => append(output, whole.as_str())?,
            b'`' => append(output, &source[..whole.start()])?,
            b'\'' => append(output, &source[whole.end()..])?,
            b'+' => {
                if let Some(value) = captures.get_by_ordinal(captures.len().saturating_sub(1)) {
                    append(output, value.as_str())?;
                }
            }
            b'_' => append(output, source)?,
            b'{' => {
                let tail = &replacement[index + 2..];
                let Some(end) = tail.find(['}', '$']) else {
                    append(output, "$")?;
                    index += 1;
                    continue;
                };
                if tail.as_bytes()[end] == b'$' {
                    append(output, "$")?;
                    index += 1;
                    continue;
                }
                let name = &tail[..end];
                let group = (!name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()))
                    .then(|| name.parse::<usize>().ok())
                    .flatten()
                    .filter(|group| captures.contains_group(*group));
                if let Some(group) = group {
                    if let Some(value) = captures.get(group) {
                        append(output, value.as_str())?;
                    }
                } else if names.contains(name) {
                    if let Some(value) = captures.name(name) {
                        append(output, value.as_str())?;
                    }
                } else {
                    append(output, "$")?;
                    index += 1;
                    continue;
                }
                index += end + 3;
                continue;
            }
            b'0'..=b'9' => {
                let end = replacement[index + 1..]
                    .find(|character: char| !character.is_ascii_digit())
                    .map_or(bytes.len(), |offset| index + 1 + offset);
                let token = &replacement[index + 1..end];
                if let Some(value) = token
                    .parse::<usize>()
                    .ok()
                    .filter(|group| captures.contains_group(*group))
                    .and_then(|group| captures.get(group))
                {
                    append(output, value.as_str())?;
                } else if token
                    .parse::<usize>()
                    .is_ok_and(|group| captures.contains_group(group))
                {
                } else {
                    append(output, "$")?;
                    append(output, token)?;
                }
                index = end;
                continue;
            }
            _ => {
                append(output, "$")?;
                index += 1;
                continue;
            }
        }
        index += 2;
    }
    Ok(())
}

fn append(output: &mut String, value: &str) -> Result<(), ReplaceError> {
    let length = output
        .len()
        .checked_add(value.len())
        .filter(|length| *length <= MAX_REPLACEMENT_BYTES)
        .ok_or(ReplaceError::OutputTooLarge)?;
    output
        .try_reserve(length - output.len())
        .map_err(|_| ReplaceError::OutputTooLarge)?;
    output.push_str(value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        CompiledRegex, ReplaceError, compile_regex_utf16, count_dotnet_utf16,
        has_unsupported_dotnet_regex, replace_dotnet, replace_dotnet_utf16,
    };
    use brera_string::EraString;

    fn regex(pattern: &str) -> CompiledRegex {
        compile_regex_utf16(&pattern.into()).expect("valid regex")
    }

    #[test]
    fn expands_dotnet_context_and_capture_tokens() {
        let regex = regex("([0-9]+)");
        assert_eq!(
            replace_dotnet(&regex, "abc123def", "<$&>|$`|$'|$+|$_|$$").unwrap(),
            "abc<123>|abc|def|123|abc123def|$def"
        );
    }

    #[test]
    fn preserves_unknown_groups_and_distinguishes_braced_numbers() {
        let regex = regex("([0-9]+)");
        assert_eq!(
            replace_dotnet(&regex, "abc123def", "$10|${1}0|$2|${missing}").unwrap(),
            "abc$10|1230|$2|${missing}def"
        );
    }

    #[test]
    fn expands_named_and_unmatched_groups() {
        let regex = regex("(?<word>[a-z]+)(?<digit>[0-9]+)?");
        assert_eq!(
            replace_dotnet(&regex, "abc", "${word}:${digit}:${missing}").unwrap(),
            "abc::${missing}"
        );
    }

    #[test]
    fn expands_highest_capture_for_dollar_plus() {
        for (pattern, source, replacement, expected) in [
            ("(a)(b)?", "a", "$+", ""),
            ("(?<word>a)(?<digit>b)?", "a", "<$+>", "<>"),
            ("a", "a", "<$+>", "<a>"),
        ] {
            assert_eq!(
                replace_dotnet(&regex(pattern), source, replacement).unwrap(),
                expected,
                "{pattern}"
            );
        }
    }

    #[test]
    fn matches_dotnet_case_insensitive_class_sets() {
        for (pattern, source, expected) in [
            (r"(?i)[s]", "ſ", false),
            (r"(?i)[S]", "s", true),
            (r"(?i)[i]", "İ", false),
            (r"(?i)[I]", "i", true),
            (r"(?i)[^s]", "ſ", true),
            (r"(?i)[^S]", "s", false),
            (r"(?i)[a-z-[s]]", "ſİ", false),
            (r"(?i)[a-z-[s]]", "s", false),
            (r"(?i)[s-[S]]", "s", false),
            (r"(?i)[a-z]", "İ", false),
            (r"(?i)[\p{Lu}]", "a", true),
            (r"(?i)[\p{Lu}]", "0", false),
            (r"(?i)\p{Ll}", "0", false),
            (r"(?i)\P{Lu}", "0", true),
            (r"(?i)\p{Lu}", "µ", true),
            (r"(?i)\p{Lt}", "A", true),
            (r"(?i)\P{Lu}", "µ", false),
            (r"(?i)[^\p{Lu}]", "A", false),
            (r"(?i)[\P{Lu}]", "A", false),
            (r"(?i)[\P{Lu}]", "a", false),
            (r"(?i)[^\P{Lu}0]", "a", true),
            (r"(?i)[^\P{Lu}0]", "A", true),
            (r"(?i)[^\P{Lu}0]", "0", false),
            (r"(?i:(?<x>[a-z]))\k<x>", "İi", false),
            (r"(?i)(?<x>[a-z])\k<x>", "İi", false),
        ] {
            assert_eq!(
                regex(pattern).find(source).unwrap().is_some(),
                expected,
                "{pattern} {source:?}"
            );
        }
    }

    #[test]
    fn restores_inline_options_after_enclosing_groups() {
        for (pattern, source, replacement, expected) in [
            ("((?i)a)b?", "aB", "X", "XB"),
            ("(?<n>(?i)a)|b", "B", "X", "B"),
            ("(?i)(a(?-i)b)c", "AbC", "X", "X"),
            ("(?i)(a(?-i)b)c", "ABC", "X", "ABC"),
            ("((?i)a)+b", "AaB", "X", "AaB"),
            ("((?i)a)((?i)b)c", "ABc", "$1:$2", "A:B"),
            ("(?=(?i)a)a", "A", "X", "A"),
            ("(?:(?i)a)b", "AB", "X", "AB"),
            ("(?((?i)a)b|c)", "C", "X", "C"),
        ] {
            assert_eq!(
                replace_dotnet(&regex(pattern), source, replacement).unwrap(),
                expected,
                "{pattern} {source:?}"
            );
        }
        let mut nested = String::from("a");
        for _ in 0..40 {
            nested = format!("((?i){nested})");
        }
        nested.push('b');
        assert_eq!(replace_dotnet(&regex(&nested), "ab", "X").unwrap(), "X");
        assert_eq!(replace_dotnet(&regex(&nested), "aB", "X").unwrap(), "aB");
    }

    #[test]
    fn preserves_final_empty_capture_and_backtracking_in_nullable_repeats() {
        for (pattern, source, expected) in [
            (r"(a?)*", "a", "[][]"),
            (r"(a?)*a", "aa", "[]"),
            (r"(a?)*(?(1)b|a)", "a", "[]"),
            (r"(a?)*(?=\1b)a", "aab", "[a]b"),
            (r"(a?)+", "a", "[][]"),
            (r"((?:ab|cd)?)*", "abcd", "[][]"),
        ] {
            assert_eq!(
                replace_dotnet(&regex(pattern), source, "[$1]").unwrap(),
                expected,
                "{pattern} {source:?}"
            );
        }
        let source = "a".repeat(1_000_000);
        let expression = regex("(a?)*");
        let captures = expression.captures_iter(&source).next().unwrap().unwrap();
        assert_eq!(captures.get(0).unwrap().as_str(), source);
        assert_eq!(captures.get(1).unwrap().as_str(), "");

        let regex = regex("(?:a?|b)*");
        let matches = regex
            .find_iter("aab")
            .map(|value| value.unwrap().as_str().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(matches, ["aa", "", ""]);
    }

    #[test]
    fn nullable_alternatives_preserve_dotnet_priority() {
        for (pattern, source, expected) in [
            (r"(?:a?|b)*b", "aabb", "XX"),
            (r"(a?|b)*b", "ab", "X"),
            (r"(?=(a+?)b)(?:a?|b)*b", "aabb", "Xb"),
            (r"(?=((a?)+))(?:a?|b)*b", "aabb", "XX"),
        ] {
            assert_eq!(
                replace_dotnet(&regex(pattern), source, "X").unwrap(),
                expected,
                "{pattern} {source:?}"
            );
        }
        let source = format!("{}bb", "a".repeat(100_000));
        let expression = regex(r"(?:a?|b)*b");
        let lengths = expression
            .find_iter(&source)
            .map(|value| value.unwrap().as_str().len())
            .collect::<Vec<_>>();
        assert_eq!(lengths, [100_001, 1]);

        let lookahead = regex(r"(?=((a?|b){0,2}a))(?:a?|b)*b");
        assert_eq!(
            lookahead.find(&source).unwrap().unwrap().as_str().len(),
            100_001
        );
        assert_eq!(
            replace_dotnet(&lookahead, "ba", "<$&:$1:$2>").unwrap(),
            "<b:ba:>a"
        );
    }

    #[test]
    fn matches_dotnet_case_insensitive_special_literals() {
        for (pattern, source, expected) in [
            (r"(?i)µ", "Μ", false),
            (r"(?i)µ", "μ", false),
            (r"(?i)ς", "σ", false),
            (r"(?i)ϐ", "Β", false),
            (r"(?i)ϑ", "Θ", false),
            (r"(?i)ϵ", "Ε", false),
            (r"(?i)ϕ", "Φ", false),
            (r"(?i)ϖ", "Π", false),
        ] {
            assert_eq!(
                regex(pattern).find(source).unwrap().is_some(),
                expected,
                "{pattern} {source:?}"
            );
        }
    }

    #[test]
    fn uses_dotnet_numbering_for_named_groups_before_unnamed_groups() {
        let regex = regex("(?<name>a)(b)");
        assert_eq!(replace_dotnet(&regex, "ab", "$1|$2").unwrap(), "b|a");
    }

    #[test]
    fn shares_duplicate_names_and_explicit_numeric_slots() {
        for (source, pattern, replacement, expected) in [
            ("ab", "(?<x>a)|(?<x>b)", "${x}|$1", "a|ab|b"),
            ("ba", "(?:(?<x>a)|(?<x>b))+", "${x}|$1", "a|a"),
            ("ab", "(?<x>a(?<x>b))", "${x}", "ab"),
            ("a", "(?<1>a)(b)?", "$1|${1}|$2", "a|a|$2"),
            ("a", "(?<7>a)", "$1|$7|$+", "$1|a|a"),
            ("ab", "(?<=(?<x>a(?<x>b)))", "${x}", "abab"),
        ] {
            assert_eq!(
                replace_dotnet(&regex(pattern), source, replacement).unwrap(),
                expected,
                "{pattern}"
            );
        }
        let expression = regex(r"^(?:(?<x>a)|(?<x>b))+\k<x>$");
        assert!(expression.find("baa").unwrap().is_some());
        assert!(expression.find("bab").unwrap().is_none());
        let sparse = regex("(?<7>a)");
        let captures = sparse.captures_iter("a").next().unwrap().unwrap();
        assert_eq!(captures.len(), 2);
        assert!(captures.get(1).is_none());
        assert_eq!(captures.get(7).unwrap().as_str(), "a");
        assert_eq!(captures.get_by_ordinal(1).unwrap().as_str(), "a");
    }

    #[test]
    fn matches_dotnet_shared_capture_oracle() {
        let cases: Vec<(String, String, String, String)> =
            serde_json::from_str(include_str!("../../../../tests/regex-shared-cases.json"))
                .unwrap();
        for (pattern, source, replacement, expected) in cases {
            assert_eq!(
                replace_dotnet(&regex(&pattern), &source, &replacement).unwrap(),
                expected,
                "pattern={pattern:?} source={source:?}"
            );
        }
    }

    #[test]
    fn matches_dotnet_conditional_assertion_capture_layout() {
        for (pattern, source, replacement, expected) in [
            ("(?(?=a)(a)|(b))", "ab", "<$1|$2>", "<|><b|>"),
            ("(?(?=a)a|b)(c)(d)", "acd", "$1|$2", "d|"),
            ("(?(?=a)(?<x>a)|(b))(c)", "bc", "${x}|$1|$2", "|c|"),
            ("(?(?=(a))\\1|b)", "aa", "X", "aa"),
            ("(?(?=(a))\\1|b)", "ab", "X", "aX"),
            ("(?(?=(a))a|b)", "a", "$1", ""),
            ("(?(?=(a)(b))a|c)", "ab", "$1|$2|$3", "b||$3b"),
            ("(a)(?(?=(b)(c))b|d)", "abc", "$1|$2|$3|$4", "a|c||$4c"),
            ("(?(?=(?<x>a)(b))a|c)", "ab", "${x}|$1|$2", "a||ab"),
            ("(?(?=(?<1>a)(b))a|c)", "ab", "$1|$2", "a|$2b"),
            ("(?(?=(?:a)(b))a|c)", "ab", "$1|$2", "|$2b"),
            ("(?(?=(?n)(a)(?-n)(b))a|c)", "ab", "$1|$2", "b|$2b"),
            ("(?(?=(?-n)(a)(?n)(b))a|c)", "ab", "$1|$2", "|$2b"),
            ("(?(?=(?(?=z)(a)|(b)))b|d)", "bX", "$1|$2", "b|X"),
            (
                "(?(?=(?(?=z)(a)(b)|(c)(d)))cd|e)",
                "cd",
                "$1|$2|$3|$4|$5",
                "|c|d||$5",
            ),
        ] {
            assert_eq!(
                replace_dotnet_utf16(&pattern.into(), &source.into(), &replacement.into())
                    .unwrap()
                    .to_string_lossy(),
                expected,
                "pattern={pattern}"
            );
        }
    }

    #[test]
    fn matches_dotnet_captures_in_variable_width_lookbehind() {
        for (pattern, source, expected) in [
            (r"(?<=(a|ab))b", "abb", "a<a><ab>"),
            (r"(?<=(a|ab))b\1", "abbab", "ab<ab>"),
        ] {
            assert_eq!(
                replace_dotnet_utf16(&pattern.into(), &source.into(), &"<$1>".into())
                    .unwrap()
                    .to_string_lossy(),
                expected,
                "pattern={pattern}"
            );
        }
    }

    #[test]
    fn repeats_grouped_assertions() {
        for (pattern, source, expected) in [
            ("(?:(?=a))*", "a", "XaX"),
            ("(?:(?:(?=a)))+", "a", "Xa"),
            ("(?:(?=a)(?=a))*", "a", "XaX"),
            ("(?x:(?: (?=a) )){0,2}", "a", "XaX"),
            ("(?:(?!b))*", "ab", "XaXbX"),
        ] {
            assert_eq!(
                replace_dotnet_utf16(&pattern.into(), &source.into(), &"X".into())
                    .unwrap()
                    .to_string_lossy(),
                expected,
                "{pattern}"
            );
        }
    }

    #[test]
    fn replacement_resumes_after_invalid_braced_token() {
        for (replacement, expected) in [
            ("$$2147483648", "$2147483648"),
            ("${+1}", "${+1}"),
            ("${x${1}}", "${xa}"),
            ("${x$$${1}}", "${x$a}"),
        ] {
            assert_eq!(
                replace_dotnet_utf16(&"(a)".into(), &"a".into(), &replacement.into())
                    .unwrap()
                    .to_string_lossy(),
                expected,
                "{replacement}"
            );
        }
        for replacement in ["$2147483648", "${2147483648x}", "$$$2147483648"] {
            assert!(matches!(
                replace_dotnet_utf16(&"a".into(), &"".into(), &replacement.into()),
                Err(ReplaceError::InvalidPattern(_))
            ));
        }
    }

    #[test]
    fn accepts_free_spacing_after_assertions_before_quantifiers() {
        for (pattern, source, expected) in [
            ("(?x)(?= a ) ? b", "ab", "aX"),
            ("(?x)(?= a ) # optional\n ? b", "ab", "aX"),
            ("(?x:(?= a ) ? b)", "ab", "aX"),
            ("(?x)(?! a ) ? b", "bb", "XX"),
        ] {
            assert_eq!(
                replace_dotnet_utf16(&pattern.into(), &source.into(), &"X".into())
                    .unwrap()
                    .to_string_lossy(),
                expected,
                "pattern={pattern}"
            );
        }
    }

    #[test]
    fn matches_dotnet_regex_spacing_and_unicode_group_names() {
        for (pattern, source, replacement, expected) in [
            ("(?x)a# note\r[", "ab ac", "X", "Xb Xc"),
            ("(?x)a\u{000c}b", "ab a\u{000c}b", "X", "X a\u{000c}b"),
            ("(?x)a[\u{000c}]b", "a\u{000c}b", "X", "X"),
            ("(?x)a\u{000b}b", "ab a\u{000b}b", "X", "ab X"),
            ("(?<١>a)", "a", "${١}", "a"),
            ("(?<１>a)", "a", "${１}", "a"),
            ("(?<é>a)", "a", "${é}", "a"),
            ("(?<é>a)", "a", "${é}", "a"),
            ("(?<a١>a)", "a", "${a١}", "a"),
        ] {
            assert_eq!(
                replace_dotnet_utf16(&pattern.into(), &source.into(), &replacement.into())
                    .unwrap()
                    .to_string_lossy(),
                expected,
                "pattern={pattern}"
            );
        }
        assert!(compile_regex_utf16(&"(?<05>a)".into()).is_err());
    }

    #[test]
    fn balances_capture_stacks_and_reports_the_last_capture() {
        let cases: Vec<(String, String, String, String)> =
            serde_json::from_str(include_str!("../../../../tests/regex-balancing-cases.json"))
                .unwrap();
        for (pattern, source, replacement, expected) in cases {
            assert_eq!(
                replace_dotnet(&regex(&pattern), &source, &replacement).unwrap(),
                expected,
                "{pattern}"
            );
        }
        assert!(
            regex(r"^(?<open>o)+(?<-open>c)+(?(open)(?!))$")
                .find("ooc")
                .unwrap()
                .is_none()
        );
        assert!(regex(r"^(?<1>a)(?<-1>b)$").find("ab").unwrap().is_some());
        assert!(
            regex(r"^(?<open>a)(?<-open>b)\k<open>$")
                .find("ab")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn restores_balancing_captures_across_backtracking_and_assertions() {
        for (pattern, source, expected) in [
            (r"^(?<open>a)(?:(?<-open>b)c|b)x(?(open)$|y$)", "abx", true),
            (r"^(?<open>a)(?!(?<-open>b)c)bx(?(open)$|y$)", "abx", true),
            (r"^(?<open>a)(?=(?<-open>b))b(?(open)(?!))$", "ab", true),
            (r"^(?<open>a)(?:(?<-open>b)|b)x(?(open)$|y$)", "abx", true),
            (r"^(?<open>a)(?>(?<-open>b)|b)x(?(open)$|y$)", "abx", false),
        ] {
            assert_eq!(
                regex(pattern).find(source).unwrap().is_some(),
                expected,
                "{pattern}"
            );
        }
    }

    #[test]
    fn remaps_numeric_backreferences_and_conditions() {
        for (source, pattern) in [
            ("abb", r"(?<name>a)(b)\1"),
            ("abb", r"(?<name>a)(b)\k<1>"),
            ("bc", r"(?<name>a)?(b)(?(1)c|d)"),
        ] {
            assert!(regex(pattern).find(source).unwrap().is_some(), "{pattern}");
        }
        assert!(regex(r"(?<name>a)(b)\1").find("aba").unwrap().is_none());
    }

    #[test]
    fn matches_dotnet_numeric_octal_ambiguity() {
        for (pattern, source) in [
            (r"\10", EraString::from_utf16([0x0008])),
            (r"\12", EraString::from_utf16([0x000a])),
            (r"\123", EraString::from("S")),
            (r"[\1]", EraString::from_utf16([0x0001])),
            (r"[\12]", EraString::from_utf16([0x000a])),
            (r"[\123]", EraString::from("S")),
            (r"\400", EraString::from_utf16([0x0000])),
            (r"\777", EraString::from_utf16([0x00ff])),
        ] {
            assert_eq!(
                count_dotnet_utf16(&pattern.into(), &source).unwrap(),
                1,
                "{pattern}"
            );
        }
        assert!(compile_regex_utf16(&r"\1".into()).is_err());
        assert!(compile_regex_utf16(&r"[\8]".into()).is_err());
        assert!(compile_regex_utf16(&r"\k<10>".into()).is_err());
        assert!(
            regex(r"(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)\10")
                .find("abcdefghijj")
                .unwrap()
                .is_some()
        );
        assert!(
            regex(r"(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)\12")
                .find("abcdefghijk\n")
                .unwrap()
                .is_some()
        );
        assert!(
            regex(r"(a)\10")
                .find(&EraString::from_utf16([b'a' as u16, 8]).to_string_lossy())
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn preserves_options_and_scopes_explicit_capture() {
        for (source, pattern, replacement, expected) in [
            ("abc", "(?n:(a))(?<n>b)(c)", "$1|$2", "c|b"),
            ("ab", "(?n)(a)(?-n)(b)", "$1", "b"),
            ("AB", "(?in)(a)(?<name>b)", "${name}|$1", "B|B"),
            ("ab", "(?n)(?=a)(?:a)(?<name>b)(?(name)|x)", "$1", "b"),
            ("A", "(?i)a", "x", "x"),
            ("a\nb", "(?s)a.b", "x", "x"),
        ] {
            assert_eq!(
                replace_dotnet(&regex(pattern), source, replacement).unwrap(),
                expected,
                "{pattern}"
            );
        }
    }

    #[test]
    fn uses_dotnet_word_membership_and_boundaries() {
        let excluded = "\u{200c}\u{0903}\u{20dd}\u{2160}";
        assert_eq!(
            count_dotnet_utf16(&r"\w".into(), &excluded.into()).unwrap(),
            0
        );
        assert_eq!(
            count_dotnet_utf16(&r"[\W]".into(), &excluded.into()).unwrap(),
            4
        );
        assert_eq!(
            count_dotnet_utf16(&r"\b".into(), &"\u{200c}".into()).unwrap(),
            2
        );
        for value in ["\u{0903}", "\u{20dd}"] {
            assert_eq!(
                count_dotnet_utf16(&r"\b".into(), &value.into()).unwrap(),
                0,
                "U+{:04X}",
                value.chars().next().unwrap() as u32
            );
        }
        assert_eq!(
            count_dotnet_utf16(&r"\w".into(), &"\u{0300}\u{203f}".into()).unwrap(),
            2
        );
    }

    #[test]
    fn supports_balancing_groups_without_changing_other_headers() {
        assert!(!has_unsupported_dotnet_regex(r"(?<open>a)(?<-open>b)"));
        assert!(!has_unsupported_dotnet_regex(r"(?<open>a)(?<close-open>b)"));
        assert!(!has_unsupported_dotnet_regex(r"(?<word>[a-z]+)"));
        assert!(!has_unsupported_dotnet_regex(r"(?<=a)b"));
    }

    #[test]
    fn ignores_balancing_group_syntax_inside_character_classes() {
        let regex = regex(r"[(?<a\-b>]");
        assert!(!has_unsupported_dotnet_regex(r"[(?<a\-b>]"));
        assert_eq!(replace_dotnet(&regex, "?", "x").unwrap(), "x");
    }

    #[test]
    fn accepts_escaped_multibyte_punctuation_in_character_classes() {
        for pattern in [r"[\。]", r"[\、]", r"[\😀]"] {
            assert!(!has_unsupported_dotnet_regex(pattern));
        }
        assert_eq!(
            replace_dotnet_utf16(&r"[\。]".into(), &"甲。乙".into(), &"!".into())
                .unwrap()
                .to_string_lossy(),
            "甲!乙"
        );
    }

    #[test]
    fn bounds_contextual_replacement_growth() {
        let regex = regex("a");
        let source = "a".repeat(6_000);
        assert!(matches!(
            replace_dotnet(&regex, &source, "$`"),
            Err(ReplaceError::OutputTooLarge)
        ));
    }

    #[test]
    fn matches_utf16_literals_ranges_and_properties() {
        let emoji = EraString::from("😀");
        assert_eq!(
            count_dotnet_utf16(&EraString::from("."), &emoji).unwrap(),
            2
        );
        assert_eq!(
            count_dotnet_utf16(&EraString::from("😀"), &EraString::from("😀😀")).unwrap(),
            2
        );
        assert_eq!(
            count_dotnet_utf16(&EraString::from(r"\uD83D"), &emoji).unwrap(),
            1
        );
        assert_eq!(
            count_dotnet_utf16(
                &EraString::from(r"\p{Cs}"),
                &EraString::from_utf16([0xd800])
            )
            .unwrap(),
            1
        );
        assert_eq!(
            count_dotnet_utf16(
                &EraString::from(r"\p{Co}"),
                &EraString::from_utf16([0xd800])
            )
            .unwrap(),
            0
        );
        assert_eq!(
            count_dotnet_utf16(
                &EraString::from(r"[\uD800-\uE000]"),
                &EraString::from_utf16([0xd800, 0xe000]),
            )
            .unwrap(),
            2
        );
        assert_eq!(
            count_dotnet_utf16(&EraString::from(r"\p{L}"), &EraString::from("abc😀")).unwrap(),
            3
        );
        assert_eq!(
            replace_dotnet_utf16(&EraString::from("."), &emoji, &EraString::from("x"),)
                .unwrap()
                .to_string_lossy(),
            "xx"
        );
    }

    #[test]
    fn preserves_empty_matches_after_nonempty_matches() {
        for pattern in ["a*", r"(?<x>a*)|(?<x>b*)"] {
            let pattern = EraString::from(pattern);
            assert_eq!(
                count_dotnet_utf16(&pattern, &EraString::from("a")).unwrap(),
                2,
                "{pattern}"
            );
            assert_eq!(
                replace_dotnet_utf16(&pattern, &EraString::from("a"), &EraString::from("X"))
                    .unwrap()
                    .to_string_lossy(),
                "XX",
                "{pattern}"
            );
        }
    }

    #[test]
    fn preserves_anchor_context_between_empty_matches() {
        let pattern = EraString::from("^|$");
        let source = EraString::from("ab");
        assert_eq!(count_dotnet_utf16(&pattern, &source).unwrap(), 2);
        assert_eq!(
            replace_dotnet_utf16(&pattern, &source, &EraString::from("X"))
                .unwrap()
                .to_string_lossy(),
            "XabX"
        );
    }

    #[test]
    fn preserves_g_anchor_context_after_empty_matches() {
        for (pattern, source, count, replaced) in [
            (r"\G", "ab", 1, "Xab"),
            (r"\G(?:a*)", "aabaaa", 2, "XXbaaa"),
            (r"\G[A-Z]*", "ABCxDEF", 2, "XXxDEF"),
        ] {
            assert_eq!(
                count_dotnet_utf16(&pattern.into(), &source.into()).unwrap(),
                count,
                "{pattern}"
            );
            assert_eq!(
                replace_dotnet_utf16(&pattern.into(), &source.into(), &"X".into())
                    .unwrap()
                    .to_string_lossy(),
                replaced,
                "{pattern}"
            );
        }
    }

    #[test]
    fn preserves_g_anchor_context_in_shared_regexes() {
        for (pattern, source, expected_count, expected_replace) in [
            (r"(?i)\G[A-Z]*", "ABCxDEF", 2, "XX"),
            (r"(?i)\G[A-Z]*", "ABC#DEF", 2, "XX#DEF"),
            (r"(?i)(?<x>\G(?:a*))|(?<x>b)", "aabaaa", 2, "XXbaaa"),
        ] {
            assert_eq!(
                count_dotnet_utf16(&pattern.into(), &source.into()).unwrap(),
                expected_count,
                "{pattern}"
            );
            assert_eq!(
                replace_dotnet_utf16(&pattern.into(), &source.into(), &"X".into())
                    .unwrap()
                    .to_string_lossy(),
                expected_replace,
                "{pattern}"
            );
        }
    }

    #[test]
    fn accepts_dotnet_assertion_forms() {
        assert_eq!(
            count_dotnet_utf16(&"(?(?=a)a|b)".into(), &"ab".into()).unwrap(),
            2
        );
        assert_eq!(
            replace_dotnet_utf16(&"(?(?=a)a|b)".into(), &"ab".into(), &"X".into())
                .unwrap()
                .to_string_lossy(),
            "XX"
        );
        assert_eq!(
            count_dotnet_utf16(&"(?(?=a)b|a)".into(), &"a".into()).unwrap(),
            0
        );
        assert_eq!(
            count_dotnet_utf16(&"(?(?!a)b|a)".into(), &"a".into()).unwrap(),
            1
        );
        assert_eq!(
            count_dotnet_utf16(&"(?(?=a)(?x)a|# comment (\n b)".into(), &"a".into()).unwrap(),
            1
        );
        assert_eq!(
            replace_dotnet_utf16(&"(?(?=(a))(b)|(c))".into(), &"c".into(), &"$1|$2|$3".into())
                .unwrap()
                .to_string_lossy(),
            "|c|"
        );
        assert_eq!(
            replace_dotnet_utf16(
                &"(?(?=a)(?<__brera_internal_cond_0>a)|b)".into(),
                &"a".into(),
                &"${__brera_internal_cond_0}".into()
            )
            .unwrap()
            .to_string_lossy(),
            "a"
        );
        assert_eq!(
            replace_dotnet_utf16(&"(?(?=a)a|b)+".into(), &"ab".into(), &"X".into())
                .unwrap()
                .to_string_lossy(),
            "X"
        );
        assert_eq!(
            replace_dotnet_utf16(&"(?(?=a).|x)+".into(), &"ab".into(), &"X".into())
                .unwrap()
                .to_string_lossy(),
            "Xb"
        );
        assert_eq!(
            replace_dotnet_utf16(&"(?=b)?".into(), &"ab".into(), &"X".into())
                .unwrap()
                .to_string_lossy(),
            "XaXbX"
        );
    }

    #[test]
    fn rejects_non_dotnet_regex_extensions() {
        for pattern in [
            r"(?U)a+", r"(?u)a", r"(?R)a", r"a\Kb", r"\h", r"\H", r"\R", r"\N", r"[\R]", r"[\N]",
        ] {
            assert!(has_unsupported_dotnet_regex(pattern), "{pattern}");
            assert!(compile_regex_utf16(&pattern.into()).is_err(), "{pattern}");
        }
        assert!(has_unsupported_dotnet_regex(r"(?P<name>a)"));
        assert!(compile_regex_utf16(&r"(?P<name>a)".into()).is_err());
        assert!(has_unsupported_dotnet_regex(
            r"(?<__brera_internal_cond_0$>a)"
        ));
        assert!(has_unsupported_dotnet_regex(r"[\h]"));
        assert!(!has_unsupported_dotnet_regex(r"\\h"));
        assert!(!has_unsupported_dotnet_regex("(?x)# \\h\na"));
        assert!(!has_unsupported_dotnet_regex(r"(?# \h)a"));
        for pattern in [r"\\R", r"\\N", r"(?# \R \N)a", "(?x)# \\R \\N\na"] {
            assert!(!has_unsupported_dotnet_regex(pattern), "{pattern}");
            assert!(compile_regex_utf16(&pattern.into()).is_ok(), "{pattern}");
        }
    }

    #[test]
    fn matches_dotnet_case_folding_and_final_lf_anchors() {
        for (pattern, source, expected) in [
            (r"(?i)(k)\1", "kK", 1),
            (r"(?i)(i)\1", "iİ", 0),
            (r"(?i)(?<x>k)\k<x>", "kK", 1),
            (r"(?i)i", "İ", 0),
            (r"(?i)k", "K", 1),
            (r"(?i)s", "ſ", 0),
            (r"(?i)ſ", "S", 0),
            ("a$", "a\n", 1),
            ("^a$", "a\n", 1),
            (r"a\z", "a\n", 0),
            (r"(?m)^a$", "a\n", 1),
            (r"\$$", "$\n", 1),
            (r"[$]$", "$\n", 1),
            (r"(?m)(?-m)^a$", "a\nb", 0),
        ] {
            assert_eq!(
                count_dotnet_utf16(&pattern.into(), &source.into()).unwrap(),
                expected,
                "{pattern:?}"
            );
        }
        assert_eq!(
            replace_dotnet_utf16(&"a$".into(), &"a\n".into(), &"X".into())
                .unwrap()
                .to_string_lossy(),
            "X\n"
        );
        assert_eq!(
            count_dotnet_utf16(&r"(?i)[^s-[i]]".into(), &"ſsİi".into()).unwrap(),
            2
        );
    }

    #[test]
    fn advances_empty_matches_by_encoded_utf16_units() {
        let pattern = EraString::from(r"(?=.)");
        let source = EraString::from("😀");
        assert_eq!(count_dotnet_utf16(&pattern, &source).unwrap(), 2);
        assert_eq!(
            replace_dotnet_utf16(&pattern, &source, &EraString::from("X"))
                .unwrap()
                .to_utf16(),
            ['X' as u16, 0xd83d, 'X' as u16, 0xde00]
        );
    }
}
