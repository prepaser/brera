use brera_vm::{
    LegacySaveField, LegacySaveLayout, SaveDocument, SaveEntry, SavePayload, SparseIntDefaultRange,
    SparseStringDefaultRange,
};

use crate::CodecError;

const FINISHER: &str = "__FINISHED";
const SEPARATOR: &str = "__EMU_SEPARATOR__";
const START_1700: &str = "__EMUERA_STRAT__";
const START_1708: &str = "__EMUERA_1708_STRAT__";
const START_1729: &str = "__EMUERA_1729_STRAT__";
const START_1803: &str = "__EMUERA_1803_STRAT__";
const START_1808: &str = "__EMUERA_1808_STRAT__";
const MAX_ARRAY_ELEMENTS: usize = brera_vm::MAX_SAVE_ARRAY_ELEMENTS;
const MAX_TOTAL_ARRAY_ELEMENTS: usize = brera_vm::MAX_SAVE_ARRAY_TOTAL_ELEMENTS;
const MAX_ARRAY_ALLOCATION_BYTES: usize = brera_vm::MAX_SAVE_ARRAY_ALLOCATION_BYTES;
const MAX_SPARSE_DEFAULT_RANGES: usize = 1_000_000;
const MAX_CHARACTERS: usize = brera_vm::MAX_CHARACTERS;
const MAX_TEXT_LINES: usize = MAX_ARRAY_ELEMENTS * 3
    + MAX_CHARACTERS
        * (CHARACTER_STRINGS.len() + CHARACTER_INTS.len() + CHARACTER_INT_ARRAYS.len() + 6)
    + VARIABLE_INT_ARRAYS.len()
    + 20;

const CHARACTER_STRINGS: &[&str] = &["NAME", "CALLNAME"];
const CHARACTER_INTS: &[&str] = &["ISASSI", "NO"];
const CHARACTER_INT_ARRAYS: &[&str] = &[
    "BASE", "MAXBASE", "ABL", "TALENT", "EXP", "MARK", "PALAM", "SOURCE", "EX", "CFLAG", "JUEL",
    "RELATION", "EQUIP", "TEQUIP", "STAIN", "GOTJUEL", "NOWEX",
];
const VARIABLE_INT_ARRAYS: &[Option<&str>] = &[
    Some("DAY"),
    Some("MONEY"),
    Some("ITEM"),
    Some("FLAG"),
    Some("TFLAG"),
    Some("UP"),
    Some("PALAMLV"),
    Some("EXPLV"),
    Some("EJAC"),
    Some("DOWN"),
    Some("RESULT"),
    Some("COUNT"),
    Some("TARGET"),
    Some("ASSI"),
    Some("MASTER"),
    Some("NOITEM"),
    Some("LOSEBASE"),
    Some("SELECTCOM"),
    Some("ASSIPLAY"),
    Some("PREVCOM"),
    None,
    None,
    Some("TIME"),
    Some("ITEMSALES"),
    Some("PLAYER"),
    Some("NEXTCOM"),
    Some("PBAND"),
    Some("BOUGHT"),
    None,
    None,
    Some("A"),
    Some("B"),
    Some("C"),
    Some("D"),
    Some("E"),
    Some("F"),
    Some("G"),
    Some("H"),
    Some("I"),
    Some("J"),
    Some("K"),
    Some("L"),
    Some("M"),
    Some("N"),
    Some("O"),
    Some("P"),
    Some("Q"),
    Some("R"),
    Some("S"),
    Some("T"),
    Some("U"),
    Some("V"),
    Some("W"),
    Some("X"),
    Some("Y"),
    Some("Z"),
    None,
    None,
    None,
    None,
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LegacyEncoding {
    #[default]
    Auto,
    Utf8,
    Cp932,
}

pub fn decode_game_header(
    bytes: &[u8],
    encoding: LegacyEncoding,
) -> Result<SaveDocument, CodecError> {
    validate_input_size(bytes.len())?;
    let encoding = if encoding == LegacyEncoding::Auto
        && !bytes.starts_with(&[0xef, 0xbb, 0xbf])
        && std::str::from_utf8(bytes).is_err()
    {
        LegacyEncoding::Cp932
    } else {
        encoding
    };
    let end = bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'\n')
        .nth(2)
        .map_or(bytes.len(), |(index, _)| index + 1);
    let text = decode_text_with_encoding(&bytes[..end], encoding)?;
    let mut reader = Reader::new(&text)?;
    Ok(SaveDocument {
        legacy_text: true,
        code: reader.integer("game code")?,
        version: reader.integer("game version")?,
        description: reader.string("save description")?,
        characters: Vec::new(),
        variables: Vec::new(),
        user_character_variables: Vec::new(),
    })
}

pub fn decode_game(bytes: &[u8], layout: &LegacySaveLayout) -> Result<SaveDocument, CodecError> {
    decode_game_with_encoding(bytes, layout, LegacyEncoding::Auto)
}

pub fn decode_game_with_encoding(
    bytes: &[u8],
    layout: &LegacySaveLayout,
    encoding: LegacyEncoding,
) -> Result<SaveDocument, CodecError> {
    let text = decode_text_with_encoding(bytes, encoding)?;
    let mut reader = Reader::new(&text)?;
    let mut budget = DecodeBudget::default();
    let user_character_variables = legacy_user_character_variables(layout);
    let code = reader.integer("game code")?;
    let version = reader.integer("game version")?;
    let description = reader.string("save description")?;
    budget.reserve_string(description.len())?;
    let character_count = reader.length("character count")?;
    if character_count > MAX_CHARACTERS {
        return Err(CodecError::Invalid(
            "legacy character count exceeds size limit".into(),
        ));
    }
    let mut characters = Vec::new();
    characters
        .try_reserve_exact(character_count)
        .map_err(|_| CodecError::Invalid("legacy character allocation failed".into()))?;

    for _ in 0..character_count {
        let mut entries = Vec::new();
        for name in CHARACTER_STRINGS {
            let value = reader.string(name)?;
            insert_scalar(
                layout,
                &mut entries,
                name,
                true,
                Scalar::String(value),
                &mut budget,
            )?;
        }
        for name in CHARACTER_INTS {
            let value = reader.integer(name)?;
            insert_scalar(
                layout,
                &mut entries,
                name,
                true,
                Scalar::Int(value),
                &mut budget,
            )?;
        }
        for name in CHARACTER_INT_ARRAYS {
            let values =
                reader.integer_array(name, base_array_limit(layout, name, true, false)?)?;
            insert_array(
                layout,
                &mut entries,
                name,
                true,
                ArrayValues::Int(values),
                &mut budget,
            )?;
        }
        characters.push(entries);
    }

    let mut variables = Vec::new();
    for field_name in VARIABLE_INT_ARRAYS {
        let name = field_name.unwrap_or("unused variable");
        let values = reader.integer_array(name, base_array_limit(layout, name, false, false)?)?;
        if let Some(name) = field_name {
            insert_array(
                layout,
                &mut variables,
                name,
                false,
                ArrayValues::Int(values),
                &mut budget,
            )?;
        }
    }
    insert_array(
        layout,
        &mut variables,
        "SAVESTR",
        false,
        ArrayValues::String(reader.raw_array(base_array_limit(layout, "SAVESTR", false, true)?)?),
        &mut budget,
    )?;

    let Some(extension_version) = reader.seek_extension()? else {
        normalize_game_metadata(&mut variables);
        return Ok(SaveDocument {
            legacy_text: true,
            code,
            version,
            description,
            characters,
            variables,
            user_character_variables,
        });
    };
    for entries in &mut characters {
        read_scalar_section(&mut reader, layout, entries, true, true, &mut budget)?;
        read_scalar_section(&mut reader, layout, entries, true, false, &mut budget)?;
        read_array_section(&mut reader, layout, entries, true, true, 1, &mut budget)?;
        read_array_section(&mut reader, layout, entries, true, false, 1, &mut budget)?;
        if extension_version >= 1803 {
            read_array_section(&mut reader, layout, entries, true, true, 2, &mut budget)?;
            read_array_section(&mut reader, layout, entries, true, false, 2, &mut budget)?;
        }
    }

    read_game_scalar_section(
        &mut reader,
        layout,
        &mut variables,
        false,
        true,
        &mut budget,
    )?;
    read_game_scalar_section(
        &mut reader,
        layout,
        &mut variables,
        false,
        false,
        &mut budget,
    )?;
    for (string, rank) in [(true, 1), (false, 1)] {
        read_game_array_section(
            &mut reader,
            layout,
            &mut variables,
            false,
            string,
            rank,
            &mut budget,
        )?;
    }
    if extension_version >= 1708 {
        for (string, rank) in [(true, 2), (false, 2)] {
            read_game_array_section(
                &mut reader,
                layout,
                &mut variables,
                false,
                string,
                rank,
                &mut budget,
            )?;
        }
    }
    if extension_version >= 1729 {
        for (string, rank) in [(true, 3), (false, 3)] {
            read_game_array_section(
                &mut reader,
                layout,
                &mut variables,
                false,
                string,
                rank,
                &mut budget,
            )?;
        }
    }
    if extension_version >= 1808 {
        for (string, rank) in [
            (true, 1),
            (false, 1),
            (true, 2),
            (false, 2),
            (true, 3),
            (false, 3),
        ] {
            read_game_array_section(
                &mut reader,
                layout,
                &mut variables,
                false,
                string,
                rank,
                &mut budget,
            )?;
        }
    }

    reader.finish()?;
    normalize_game_metadata(&mut variables);
    Ok(SaveDocument {
        legacy_text: true,
        code,
        version,
        description,
        characters,
        variables,
        user_character_variables,
    })
}

pub fn decode_global(bytes: &[u8], layout: &LegacySaveLayout) -> Result<SaveDocument, CodecError> {
    decode_global_with_encoding(bytes, layout, LegacyEncoding::Auto)
}

pub fn decode_global_with_encoding(
    bytes: &[u8],
    layout: &LegacySaveLayout,
    encoding: LegacyEncoding,
) -> Result<SaveDocument, CodecError> {
    let text = decode_text_with_encoding(bytes, encoding)?;
    let mut reader = Reader::new(&text)?;
    let mut budget = DecodeBudget::default();
    let code = reader.integer("game code")?;
    let version = reader.integer("game version")?;
    let mut variables = Vec::new();
    insert_array(
        layout,
        &mut variables,
        "GLOBAL",
        false,
        ArrayValues::Int(
            reader.integer_array("GLOBAL", base_array_limit(layout, "GLOBAL", false, false)?)?,
        ),
        &mut budget,
    )?;
    insert_array(
        layout,
        &mut variables,
        "GLOBALS",
        false,
        ArrayValues::String(reader.raw_array(base_array_limit(layout, "GLOBALS", false, true)?)?),
        &mut budget,
    )?;
    let Some(extension_version) = reader.seek_extension()? else {
        return Ok(SaveDocument {
            legacy_text: true,
            code,
            version,
            description: String::new(),
            characters: Vec::new(),
            variables,
            user_character_variables: Vec::new(),
        });
    };
    for (string, rank) in [(true, 1), (false, 1)] {
        read_array_section(
            &mut reader,
            layout,
            &mut variables,
            false,
            string,
            rank,
            &mut budget,
        )?;
    }
    if extension_version >= 1708 {
        for (string, rank) in [(true, 2), (false, 2)] {
            read_array_section(
                &mut reader,
                layout,
                &mut variables,
                false,
                string,
                rank,
                &mut budget,
            )?;
        }
    }
    if extension_version >= 1729 {
        for (string, rank) in [(true, 3), (false, 3)] {
            read_array_section(
                &mut reader,
                layout,
                &mut variables,
                false,
                string,
                rank,
                &mut budget,
            )?;
        }
    }
    reader.finish()?;
    Ok(SaveDocument {
        legacy_text: true,
        code,
        version,
        description: String::new(),
        characters: Vec::new(),
        variables,
        user_character_variables: Vec::new(),
    })
}

pub fn encode_game(
    document: &SaveDocument,
    layout: &LegacySaveLayout,
    utf8: bool,
) -> Result<Vec<u8>, CodecError> {
    if document.characters.len() > MAX_CHARACTERS {
        return Err(CodecError::Invalid(
            "legacy character count exceeds size limit".into(),
        ));
    }
    validate_game_strings(document)?;
    let mut elements = 0;
    for entries in &document.characters {
        validate_entries_layout(
            entries,
            layout,
            true,
            LegacyDocumentKind::Game,
            &mut elements,
        )?;
    }
    validate_entries_layout(
        &document.variables,
        layout,
        false,
        LegacyDocumentKind::Game,
        &mut elements,
    )?;
    let mut writer = Writer::default();
    writer.integer(document.code)?;
    writer.integer(document.version)?;
    writer.line(&document.description)?;
    writer.integer(document.characters.len())?;
    for entries in &document.characters {
        for name in CHARACTER_STRINGS {
            if let Some(value) = string_value(entries, name) {
                writer.era_string(value)?;
            } else {
                writer.line("")?;
            }
        }
        for name in CHARACTER_INTS {
            writer.integer(integer_scalar(entries, name))?;
        }
        for name in CHARACTER_INT_ARRAYS {
            writer.integer_payload(entry(entries, name))?;
        }
    }
    for name in VARIABLE_INT_ARRAYS {
        writer.integer_payload(name.and_then(|name| entry(&document.variables, name)))?;
    }
    writer.string_payload(entry(&document.variables, "SAVESTR"))?;
    writer.line(START_1808)?;

    for entries in &document.characters {
        write_sections(&mut writer, entries, layout, true)?;
    }
    write_sections(&mut writer, &document.variables, layout, false)?;
    encode_text(&writer.finish()?, utf8)
}

pub fn encode_global(
    document: &SaveDocument,
    layout: &LegacySaveLayout,
    utf8: bool,
) -> Result<Vec<u8>, CodecError> {
    if !document.description.is_empty() {
        return Err(CodecError::Invalid(
            "legacy global save cannot contain a description".into(),
        ));
    }
    if !document.characters.is_empty() {
        return Err(CodecError::Invalid(
            "legacy global save cannot contain characters".into(),
        ));
    }
    let mut string_bytes = 0;
    validate_entries_strings(&document.variables, &mut string_bytes)?;
    let mut elements = 0;
    validate_entries_layout(
        &document.variables,
        layout,
        false,
        LegacyDocumentKind::Global,
        &mut elements,
    )?;
    let mut writer = Writer::default();
    writer.integer(document.code)?;
    writer.integer(document.version)?;
    writer.integer_payload(entry(&document.variables, "GLOBAL"))?;
    writer.string_payload(entry(&document.variables, "GLOBALS"))?;
    writer.line(START_1808)?;
    write_user_array_sections(&mut writer, &document.variables, layout)?;
    encode_text(&writer.finish()?, utf8)
}

#[cfg(test)]
fn decode_text(bytes: &[u8]) -> Result<String, CodecError> {
    decode_text_with_encoding(bytes, LegacyEncoding::Auto)
}

fn decode_text_with_encoding(bytes: &[u8], encoding: LegacyEncoding) -> Result<String, CodecError> {
    validate_input_size(bytes.len())?;
    if encoding == LegacyEncoding::Cp932 {
        return decode_shift_jis(bytes, crate::MAX_INFLATED_SAVE_BYTES);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return std::str::from_utf8(bytes)
            .map_err(|_| CodecError::Invalid("UTF-8 legacy save is malformed".into()))
            .and_then(copy_string);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => copy_string(text),
        Err(_) if encoding == LegacyEncoding::Auto => {
            decode_shift_jis(bytes, crate::MAX_INFLATED_SAVE_BYTES)
        }
        Err(_) => Err(CodecError::Invalid("UTF-8 legacy save is malformed".into())),
    }
}

fn validate_input_size(size: usize) -> Result<(), CodecError> {
    if size > crate::MAX_INFLATED_SAVE_BYTES {
        Err(CodecError::Invalid(
            "legacy text save input exceeds size limit".into(),
        ))
    } else {
        Ok(())
    }
}

fn decode_shift_jis(bytes: &[u8], limit: usize) -> Result<String, CodecError> {
    brera_core::decode_cp932(bytes, limit).map_err(|error| {
        CodecError::Invalid(
            match error {
                brera_core::Cp932Error::Limit => "legacy text save exceeds size limit",
                brera_core::Cp932Error::Allocation => "legacy text allocation failed",
                brera_core::Cp932Error::Malformed => {
                    "legacy text save is neither UTF-8 nor Shift-JIS"
                }
            }
            .into(),
        )
    })
}

fn encode_text(text: &str, utf8: bool) -> Result<Vec<u8>, CodecError> {
    if utf8 {
        validate_output_size(text.len().saturating_add(3))?;
        let mut bytes = vec![0xef, 0xbb, 0xbf];
        bytes.extend_from_slice(text.as_bytes());
        return Ok(bytes);
    }
    let bytes =
        brera_core::encode_cp932(text, crate::MAX_INFLATED_SAVE_BYTES).map_err(|error| {
            CodecError::Invalid(
                match error {
                    brera_core::Cp932Error::Limit => "legacy text save exceeds size limit",
                    brera_core::Cp932Error::Allocation => "legacy text allocation failed",
                    brera_core::Cp932Error::Malformed => {
                        "legacy text save contains characters not representable in Shift-JIS"
                    }
                }
                .into(),
            )
        })?;
    if decode_shift_jis(&bytes, crate::MAX_INFLATED_SAVE_BYTES)? != text {
        return Err(CodecError::Invalid(
            "legacy text save is not losslessly representable in Shift-JIS".into(),
        ));
    }
    Ok(bytes)
}

fn validate_output_size(size: usize) -> Result<(), CodecError> {
    if size > crate::MAX_INFLATED_SAVE_BYTES {
        Err(CodecError::Invalid(
            "legacy text save exceeds size limit".into(),
        ))
    } else {
        Ok(())
    }
}

fn validate_game_strings(document: &SaveDocument) -> Result<(), CodecError> {
    let mut bytes = 0;
    validate_string_bytes(&mut bytes, &document.description)?;
    for entries in &document.characters {
        validate_entries_strings(entries, &mut bytes)?;
    }
    validate_entries_strings(&document.variables, &mut bytes)
}

fn validate_entries_strings(entries: &[SaveEntry], bytes: &mut usize) -> Result<(), CodecError> {
    for entry in entries {
        match &entry.value {
            SavePayload::String(value) => {
                validate_era_string(bytes, value)?;
            }
            SavePayload::StringArray { values, .. } => {
                for value in values {
                    validate_era_string(bytes, value)?;
                }
            }
            SavePayload::SparseStringArray {
                default,
                default_ranges,
                values,
                ..
            } => {
                validate_era_string(bytes, default)?;
                for range in default_ranges {
                    validate_era_string(bytes, &range.value)?;
                }
                for (_, value) in values {
                    validate_era_string(bytes, value)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn reserve_string_bytes(
    total: &mut usize,
    value: &brera_core::EraString,
) -> Result<(), CodecError> {
    let bytes = value
        .as_str()
        .map(str::len)
        .or_else(|| value.utf16_len().checked_mul(3))
        .ok_or_else(|| CodecError::Invalid("legacy string size overflow".into()))?;
    *total = total
        .checked_add(bytes)
        .filter(|total| *total <= crate::MAX_INFLATED_SAVE_BYTES)
        .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
    Ok(())
}

fn validate_era_string(total: &mut usize, value: &brera_core::EraString) -> Result<(), CodecError> {
    reserve_string_bytes(total, value)?;
    validate_legacy_string(value.as_str().ok_or_else(|| {
        CodecError::Invalid("legacy text saves cannot represent isolated UTF-16 surrogates".into())
    })?)
}

fn validate_legacy_string(value: &str) -> Result<(), CodecError> {
    if value.contains(['\r', '\n']) {
        return Err(CodecError::Invalid(
            "legacy text saves cannot represent CR or LF in strings".into(),
        ));
    }
    Ok(())
}

fn validate_string_bytes(total: &mut usize, value: &str) -> Result<(), CodecError> {
    validate_legacy_string(value)?;
    *total = total
        .checked_add(value.len())
        .filter(|total| *total <= crate::MAX_INFLATED_SAVE_BYTES)
        .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
    Ok(())
}

fn validate_entries_layout(
    entries: &[SaveEntry],
    layout: &LegacySaveLayout,
    character: bool,
    kind: LegacyDocumentKind,
    elements: &mut usize,
) -> Result<(), CodecError> {
    let mut keys = std::collections::HashSet::with_capacity(entries.len());
    let mut fields = std::collections::HashSet::with_capacity(entries.len());
    for entry in entries {
        if is_extended_payload(&entry.value) {
            continue;
        }
        if !keys.insert(entry.key.clone()) {
            return Err(CodecError::Invalid(format!(
                "legacy save section contains duplicate entry {}",
                entry.key
            )));
        }
        let Some(field) = layout.field(&entry.key, character) else {
            return Err(CodecError::Invalid(format!(
                "legacy save entry {} is missing from its layout",
                entry.key
            )));
        };
        if !fields.insert(field.name.as_str()) {
            return Err(CodecError::Invalid(format!(
                "legacy save entries resolve to the same layout field {}",
                field.name
            )));
        }
        let base = is_base_field(&field.name, character);
        if base && !base_field_allowed(&field.name, character, kind) {
            return Err(CodecError::Invalid(format!(
                "legacy save entry {} is not representable in this file type",
                entry.key
            )));
        }
        if base && !base_field_layout_valid(&field.name, field, character) {
            return Err(CodecError::Invalid(format!(
                "legacy save layout for {} is invalid",
                entry.key
            )));
        }
        if !base && !extended_field_allowed(field, character, kind) {
            return Err(CodecError::Invalid(format!(
                "legacy save entry {} is not representable in this file type",
                entry.key
            )));
        }
        let payload_elements = match &entry.value {
            SavePayload::Int(_) if !field.string && field.dimensions.is_empty() => Some(0),
            SavePayload::String(_) if field.string && field.dimensions.is_empty() => Some(0),
            SavePayload::IntArray { dimensions, values } => (!field.string
                && if base {
                    dimensions == &field.dimensions && valid_array_length(dimensions, values.len())
                } else {
                    valid_extended_array_length(dimensions, values.len(), &field.dimensions)
                })
            .then_some(values.len()),
            SavePayload::StringArray { dimensions, values } => (field.string
                && if base {
                    dimensions == &field.dimensions && valid_array_length(dimensions, values.len())
                } else {
                    valid_extended_array_length(dimensions, values.len(), &field.dimensions)
                })
            .then_some(values.len()),
            SavePayload::LegacyIntArray { dimensions, rows } => (!field.string
                && dimensions == &field.dimensions
                && brera_vm::valid_legacy_int_rows(dimensions, rows))
            .then_some(rows.iter().map(|row| row.values.len()).sum()),
            SavePayload::SparseIntArray {
                dimensions,
                default_ranges,
                values,
                default,
            } => (!field.string
                && if base {
                    dimensions == &field.dimensions
                } else {
                    valid_extended_dimensions(dimensions, &field.dimensions)
                }
                && valid_sparse_int_array(dimensions, *default, default_ranges, values))
            .then_some(values.len()),
            SavePayload::SparseStringArray {
                dimensions,
                default_ranges,
                values,
                default,
            } => (field.string
                && if base {
                    dimensions == &field.dimensions
                } else {
                    valid_extended_dimensions(dimensions, &field.dimensions)
                }
                && valid_sparse_string_array(dimensions, default, default_ranges, values))
            .then_some(values.len()),
            _ => None,
        };
        let Some(payload_elements) = payload_elements else {
            return Err(CodecError::Invalid(format!(
                "legacy save entry {} does not match its layout",
                field.name
            )));
        };
        if !reserve_array_elements(elements, payload_elements) {
            return Err(CodecError::Invalid(
                "legacy save array elements exceed size limit".into(),
            ));
        }
    }
    Ok(())
}

fn is_extended_payload(payload: &SavePayload) -> bool {
    matches!(
        payload,
        SavePayload::Map(_) | SavePayload::Xml(_) | SavePayload::DataTable { .. }
    )
}

#[derive(Clone, Copy)]
enum LegacyDocumentKind {
    Game,
    Global,
}

fn base_field_allowed(name: &str, character: bool, kind: LegacyDocumentKind) -> bool {
    if character {
        return matches!(kind, LegacyDocumentKind::Game)
            && CHARACTER_STRINGS
                .iter()
                .chain(CHARACTER_INTS)
                .chain(CHARACTER_INT_ARRAYS)
                .any(|candidate| candidate.eq_ignore_ascii_case(name));
    }
    match kind {
        LegacyDocumentKind::Game => {
            name.eq_ignore_ascii_case("SAVESTR")
                || VARIABLE_INT_ARRAYS
                    .iter()
                    .flatten()
                    .any(|candidate| candidate.eq_ignore_ascii_case(name))
        }
        LegacyDocumentKind::Global => {
            name.eq_ignore_ascii_case("GLOBAL") || name.eq_ignore_ascii_case("GLOBALS")
        }
    }
}

fn base_field_layout_valid(name: &str, field: &LegacySaveField, character: bool) -> bool {
    if character {
        if CHARACTER_STRINGS
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(name))
        {
            return field.string && field.dimensions.is_empty();
        }
        if CHARACTER_INTS
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(name))
        {
            return !field.string && field.dimensions.is_empty();
        }
        return !field.string && field.dimensions.len() == 1;
    }
    let string = name.eq_ignore_ascii_case("SAVESTR") || name.eq_ignore_ascii_case("GLOBALS");
    field.string == string && field.dimensions.len() == 1
}

fn extended_field_allowed(
    field: &LegacySaveField,
    character: bool,
    kind: LegacyDocumentKind,
) -> bool {
    let rank = field.dimensions.len();
    let builtin = is_builtin_extended(&field.name, character);
    match (kind, character) {
        (LegacyDocumentKind::Game, true) => builtin && rank <= 2,
        (LegacyDocumentKind::Game, false) => {
            (builtin && rank <= 3) || (!builtin && (1..=3).contains(&rank))
        }
        (LegacyDocumentKind::Global, false) => !builtin && (1..=3).contains(&rank),
        (LegacyDocumentKind::Global, true) => false,
    }
}

fn valid_array_length(dimensions: &[u32], values: usize) -> bool {
    (1..=3).contains(&dimensions.len())
        && dimensions.iter().all(|dimension| *dimension > 0)
        && brera_vm::valid_save_array(dimensions, values, dimensions.len())
}

fn valid_extended_array_length(
    dimensions: &[u32],
    values: usize,
    layout_dimensions: &[u32],
) -> bool {
    valid_extended_dimensions(dimensions, layout_dimensions)
        && brera_vm::save_array_length(dimensions) == Some(values)
}

fn valid_extended_dimensions(dimensions: &[u32], layout_dimensions: &[u32]) -> bool {
    (1..=3).contains(&dimensions.len())
        && dimensions.len() == layout_dimensions.len()
        && dimensions
            .iter()
            .zip(layout_dimensions)
            .all(|(dimension, bound)| *dimension <= *bound)
}

fn valid_sparse_int_array(
    dimensions: &[u32],
    default: i64,
    ranges: &[SparseIntDefaultRange],
    values: &[(u32, i64)],
) -> bool {
    if !(1..=3).contains(&dimensions.len()) || dimensions.contains(&0) {
        return false;
    }
    if !valid_sparse_default_ranges(
        dimensions,
        ranges.iter().map(|range| (range.dimensions.as_slice(), ())),
    ) {
        return false;
    }
    let Some(length) = brera_vm::save_array_length(dimensions) else {
        return false;
    };
    if values.len() > brera_vm::MAX_SAVE_ARRAY_STORED_VALUES {
        return false;
    }
    let mut previous = None;
    values.iter().all(|(index, value)| {
        let index = *index as usize;
        let valid = index < length
            && previous.is_none_or(|previous| index > previous)
            && (!ranges.is_empty() || *value != default);
        if valid {
            previous = Some(index);
        }
        valid
    })
}

fn valid_sparse_string_array(
    dimensions: &[u32],
    default: &brera_core::EraString,
    ranges: &[SparseStringDefaultRange],
    values: &[(u32, brera_core::EraString)],
) -> bool {
    if !(1..=3).contains(&dimensions.len()) || dimensions.contains(&0) {
        return false;
    }
    if !valid_sparse_default_ranges(
        dimensions,
        ranges.iter().map(|range| (range.dimensions.as_slice(), ())),
    ) {
        return false;
    }
    let Some(length) = brera_vm::save_array_length(dimensions) else {
        return false;
    };
    if values.len() > brera_vm::MAX_SAVE_ARRAY_STORED_VALUES {
        return false;
    }
    let mut previous = None;
    values.iter().all(|(index, value)| {
        let index = *index as usize;
        let valid = index < length
            && previous.is_none_or(|previous| index > previous)
            && (!ranges.is_empty() || value != default);
        if valid {
            previous = Some(index);
        }
        valid
    })
}

fn valid_sparse_default_ranges<'a, I>(dimensions: &[u32], ranges: I) -> bool
where
    I: ExactSizeIterator<Item = (&'a [u32], ())>,
{
    !dimensions.is_empty()
        && ranges.len() <= MAX_SPARSE_DEFAULT_RANGES
        && brera_vm::save_array_length(dimensions)
            .and_then(|length| length.checked_mul(ranges.len()))
            .is_some_and(|work| work <= brera_vm::MAX_SAVE_DEFAULT_RANGE_WORK)
        && ranges.into_iter().all(|(range, ())| {
            range.len() == dimensions.len()
                && range
                    .iter()
                    .zip(dimensions)
                    .all(|(size, bound)| *size > 0 && *size <= *bound)
        })
}

fn range_contains_flat(dimensions: &[u32], range: &[u32], index: usize) -> bool {
    if dimensions.len() != range.len() {
        return false;
    }
    let mut flat = index;
    dimensions
        .iter()
        .zip(range)
        .rev()
        .all(|(dimension, bound)| {
            let coordinate = flat % *dimension as usize;
            flat /= *dimension as usize;
            coordinate < *bound as usize
        })
}

fn sparse_int_range_default(
    dimensions: &[u32],
    default: i64,
    ranges: &[SparseIntDefaultRange],
    index: usize,
) -> i64 {
    ranges
        .iter()
        .rev()
        .find(|range| range_contains_flat(dimensions, &range.dimensions, index))
        .map_or(default, |range| range.value)
}

fn sparse_string_range_default<'a>(
    dimensions: &[u32],
    default: &'a brera_core::EraString,
    ranges: &'a [SparseStringDefaultRange],
    index: usize,
) -> &'a brera_core::EraString {
    ranges
        .iter()
        .rev()
        .find(|range| range_contains_flat(dimensions, &range.dimensions, index))
        .map_or(default, |range| &range.value)
}

fn sparse_last_index<T: PartialEq + Default>(
    length: usize,
    default: &T,
    values: &[(u32, T)],
) -> Option<usize> {
    if default != &T::default() {
        return length.checked_sub(1);
    }
    values.last().map(|(index, _)| *index as usize)
}

fn sparse_last_index_ranges<T: PartialEq + Default>(
    dimensions: &[u32],
    default: &T,
    ranges: &[impl SparseRangeValue<T>],
    values: &[(u32, T)],
) -> Option<usize> {
    let length = brera_vm::save_array_length(dimensions)?;
    if default == &T::default() && ranges.iter().all(|range| range.value() == default) {
        return values.last().map(|(index, _)| *index as usize);
    }
    (0..length).rev().find(|index| {
        values
            .binary_search_by_key(&(*index as u32), |(stored, _)| *stored)
            .map_or_else(
                |_| {
                    let Some(range) = ranges
                        .iter()
                        .rev()
                        .find(|range| range_contains_flat(dimensions, range.dimensions(), *index))
                    else {
                        return default != &T::default();
                    };
                    range.value() != &T::default() || range.value() != default
                },
                |_| true,
            )
    })
}

trait SparseRangeValue<T> {
    fn dimensions(&self) -> &[u32];
    fn value(&self) -> &T;
}

impl SparseRangeValue<i64> for SparseIntDefaultRange {
    fn dimensions(&self) -> &[u32] {
        &self.dimensions
    }

    fn value(&self) -> &i64 {
        &self.value
    }
}

impl SparseRangeValue<brera_core::EraString> for SparseStringDefaultRange {
    fn dimensions(&self) -> &[u32] {
        &self.dimensions
    }

    fn value(&self) -> &brera_core::EraString {
        &self.value
    }
}

fn sparse_int_value(
    default: i64,
    default_length: usize,
    values: &[(u32, i64)],
    index: usize,
) -> i64 {
    values
        .binary_search_by_key(&(index as u32), |(stored, _)| *stored)
        .map_or(
            if index < default_length { default } else { 0 },
            |position| values[position].1,
        )
}

fn sparse_int_value_ranges(
    dimensions: &[u32],
    default: i64,
    ranges: &[SparseIntDefaultRange],
    values: &[(u32, i64)],
    index: usize,
) -> i64 {
    if let Some(value) = values
        .binary_search_by_key(&(index as u32), |(stored, _)| *stored)
        .ok()
        .map(|position| values[position].1)
    {
        return value;
    }
    sparse_int_range_default(dimensions, default, ranges, index)
}

fn sparse_string_value<'a>(
    default: &'a brera_core::EraString,
    values: &'a [(u32, brera_core::EraString)],
    index: usize,
) -> &'a brera_core::EraString {
    values
        .binary_search_by_key(&(index as u32), |(stored, _)| *stored)
        .map_or(default, |position| &values[position].1)
}

fn sparse_string_value_ranges<'a>(
    dimensions: &[u32],
    default: &'a brera_core::EraString,
    ranges: &'a [SparseStringDefaultRange],
    values: &'a [(u32, brera_core::EraString)],
    index: usize,
) -> &'a brera_core::EraString {
    if let Ok(position) = values.binary_search_by_key(&(index as u32), |(stored, _)| *stored) {
        return &values[position].1;
    }
    sparse_string_range_default(dimensions, default, ranges, index)
}

fn reserve_array_elements(total: &mut usize, count: usize) -> bool {
    let Some(next) = total.checked_add(count) else {
        return false;
    };
    if next > MAX_TOTAL_ARRAY_ELEMENTS {
        return false;
    }
    *total = next;
    true
}

fn validate_array_capacity<T>(length: usize) -> Result<(), CodecError> {
    length
        .checked_mul(std::mem::size_of::<T>())
        .filter(|bytes| *bytes <= MAX_ARRAY_ALLOCATION_BYTES)
        .ok_or_else(|| CodecError::Invalid("legacy array allocation exceeds size limit".into()))
        .map(|_| ())
}

fn reserve_array_slot<T>(values: &mut Vec<T>) -> Result<(), CodecError> {
    if values.len() < values.capacity() {
        return Ok(());
    }
    let maximum = (MAX_ARRAY_ALLOCATION_BYTES / std::mem::size_of::<T>()).min(MAX_ARRAY_ELEMENTS);
    let additional = maximum
        .checked_sub(values.len())
        .filter(|additional| *additional != 0)
        .map(|additional| additional.min(1024))
        .ok_or_else(|| CodecError::Invalid("legacy array allocation exceeds size limit".into()))?;
    values
        .try_reserve_exact(additional)
        .map_err(|_| CodecError::Invalid("legacy array allocation failed".into()))
}

fn write_sections(
    writer: &mut Writer,
    entries: &[SaveEntry],
    layout: &LegacySaveLayout,
    character: bool,
) -> Result<(), CodecError> {
    if character {
        let unsupported = entries.iter().any(|entry| {
            if is_extended_payload(&entry.value) {
                return false;
            }
            layout.field(&entry.key, true).is_some_and(|field| {
                !is_base_field(&field.name, true) && !is_builtin_extended(&field.name, true)
            })
        });
        if unsupported {
            return Err(CodecError::Unsupported(
                "legacy text saves cannot represent user-defined character variables",
            ));
        }
    }
    for (string, rank) in [
        (true, 0),
        (false, 0),
        (true, 1),
        (false, 1),
        (true, 2),
        (false, 2),
    ] {
        write_section(writer, entries, layout, character, string, rank, true)?;
    }
    if character {
        return Ok(());
    }
    for (string, rank) in [(true, 3), (false, 3)] {
        write_section(writer, entries, layout, false, string, rank, true)?;
    }
    write_user_array_sections(writer, entries, layout)
}

fn write_user_array_sections(
    writer: &mut Writer,
    entries: &[SaveEntry],
    layout: &LegacySaveLayout,
) -> Result<(), CodecError> {
    for (string, rank) in [
        (true, 1),
        (false, 1),
        (true, 2),
        (false, 2),
        (true, 3),
        (false, 3),
    ] {
        write_section(writer, entries, layout, false, string, rank, false)?;
    }
    Ok(())
}

fn write_section(
    writer: &mut Writer,
    entries: &[SaveEntry],
    layout: &LegacySaveLayout,
    character: bool,
    string: bool,
    rank: usize,
    builtin: bool,
) -> Result<(), CodecError> {
    for entry in entries {
        if is_extended_payload(&entry.value) {
            continue;
        }
        let Some(field) = layout.field(&entry.key, character) else {
            continue;
        };
        if field.string != string
            || field.dimensions.len() != rank
            || is_base_field(&field.name, character)
            || is_builtin_extended(&field.name, character) != builtin
        {
            continue;
        }
        writer.extended(&field.name, &entry.value)?;
    }
    writer.line(SEPARATOR)
}

fn is_base_field(name: &str, character: bool) -> bool {
    if character {
        CHARACTER_STRINGS
            .iter()
            .chain(CHARACTER_INTS)
            .chain(CHARACTER_INT_ARRAYS)
            .any(|candidate| *candidate == name)
    } else {
        name == "SAVESTR"
            || VARIABLE_INT_ARRAYS
                .iter()
                .flatten()
                .any(|candidate| *candidate == name)
            || name == "GLOBAL"
            || name == "GLOBALS"
    }
}

fn is_builtin_extended(name: &str, character: bool) -> bool {
    brera_core::variable_exact(name)
        .is_some_and(|field| field.character == character && field.save_data && !field.global)
}

fn entry<'a>(entries: &'a [SaveEntry], name: &str) -> Option<&'a SavePayload> {
    entries
        .iter()
        .find(|entry| entry.key == name && !is_extended_payload(&entry.value))
        .or_else(|| {
            entries.iter().find(|entry| {
                entry.key.eq_ignore_ascii_case(name) && !is_extended_payload(&entry.value)
            })
        })
        .map(|entry| &entry.value)
}

fn integer_scalar(entries: &[SaveEntry], name: &str) -> i64 {
    match entry(entries, name) {
        Some(SavePayload::Int(value)) => *value,
        _ => 0,
    }
}

fn string_value<'a>(entries: &'a [SaveEntry], name: &str) -> Option<&'a brera_core::EraString> {
    match entry(entries, name) {
        Some(SavePayload::String(value)) => Some(value),
        _ => None,
    }
}

fn read_scalar_section(
    reader: &mut Reader<'_>,
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    character: bool,
    string: bool,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    read_scalar_section_with_metadata(reader, layout, entries, character, string, false, budget)
}

fn read_game_scalar_section(
    reader: &mut Reader<'_>,
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    character: bool,
    string: bool,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    read_scalar_section_with_metadata(reader, layout, entries, character, string, true, budget)
}

fn read_scalar_section_with_metadata(
    reader: &mut Reader<'_>,
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    character: bool,
    string: bool,
    game_metadata: bool,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    while reader.peek()? != SEPARATOR {
        let line = reader.line("extended scalar")?;
        let (name, value) = line.split_once(':').ok_or_else(|| {
            CodecError::Invalid("extended scalar is missing ':' separator".into())
        })?;
        let value =
            if string {
                Scalar::String(copy_string(value)?)
            } else {
                Scalar::Int(value.parse().map_err(|_| {
                    CodecError::Invalid(format!("extended integer {name} is invalid"))
                })?)
            };
        if game_metadata {
            insert_game_scalar(layout, entries, name, character, value, budget)?;
        } else {
            insert_scalar(layout, entries, name, character, value, budget)?;
        }
    }
    reader.expect(SEPARATOR)
}

fn read_array_section(
    reader: &mut Reader<'_>,
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    character: bool,
    string: bool,
    rank: usize,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    read_array_section_with_metadata(
        reader,
        layout,
        entries,
        ArraySection {
            character,
            string,
            rank,
            game_metadata: false,
        },
        budget,
    )
}

fn read_game_array_section(
    reader: &mut Reader<'_>,
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    character: bool,
    string: bool,
    rank: usize,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    read_array_section_with_metadata(
        reader,
        layout,
        entries,
        ArraySection {
            character,
            string,
            rank,
            game_metadata: true,
        },
        budget,
    )
}

struct ArraySection {
    character: bool,
    string: bool,
    rank: usize,
    game_metadata: bool,
}

fn read_array_section_with_metadata(
    reader: &mut Reader<'_>,
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    section: ArraySection,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    let ArraySection {
        character,
        string,
        rank,
        game_metadata,
    } = section;
    while reader.peek()? != SEPARATOR {
        let name = copy_string(reader.line("extended array name")?)?;
        if game_metadata && !character && name == "SAVEDATA_TEXT" {
            return Err(CodecError::Invalid(
                "legacy SAVEDATA_TEXT metadata must be a scalar string".into(),
            ));
        }
        let Some(field) = layout
            .field(&name, character)
            .filter(|field| field.string == string && field.dimensions.len() == rank)
        else {
            reader.skip_extended_array(rank)?;
            continue;
        };
        if rank != 1 && !string {
            budget.reserve_elements(array_length(&field.dimensions, &name)?)?;
            let mut rows = std::collections::BTreeMap::<[u32; 2], Vec<i64>>::new();
            let mut allocated = 0_usize;
            reader.extended_integer_array(rank, |indices, value, count| {
                if flatten_index(&field.dimensions, &indices[..rank]).is_none() {
                    return Ok(());
                }
                let value = match value {
                    Some(value) => value.parse().map_err(|_| {
                        CodecError::Invalid(format!(
                            "legacy array {name} contains an invalid integer"
                        ))
                    })?,
                    None => 0,
                };
                let coordinates = [
                    indices[0] as u32,
                    if rank == 3 { indices[1] as u32 } else { 0 },
                ];
                if !rows.contains_key(&coordinates) {
                    allocated = allocated
                        .checked_add(192)
                        .filter(|bytes| *bytes <= MAX_ARRAY_ALLOCATION_BYTES)
                        .ok_or_else(|| {
                            CodecError::Invalid("legacy array allocation exceeds size limit".into())
                        })?;
                }
                let row = rows.entry(coordinates).or_default();
                let column = indices[rank - 1];
                let required = column + count.min(field.dimensions[rank - 1] as usize - column);
                if row.len() < required {
                    if required > row.capacity() {
                        let mut capacity = row.capacity();
                        while capacity < required {
                            capacity = capacity
                                .saturating_mul(2)
                                .clamp(capacity + 1, field.dimensions[rank - 1] as usize);
                        }
                        let extra = capacity - row.capacity();
                        allocated = allocated
                            .checked_add(extra.saturating_mul(std::mem::size_of::<i64>()))
                            .filter(|bytes| *bytes <= MAX_ARRAY_ALLOCATION_BYTES)
                            .ok_or_else(|| {
                                CodecError::Invalid(
                                    "legacy array allocation exceeds size limit".into(),
                                )
                            })?;
                        row.try_reserve_exact(row.capacity() - row.len() + extra)
                            .map_err(|_| {
                                CodecError::Invalid("legacy array allocation failed".into())
                            })?;
                    }
                    row.resize(required, 0);
                }
                row[column..required].fill(value);
                Ok(())
            })?;
            insert_first(
                entries,
                SaveEntry {
                    key: field.name.clone(),
                    value: SavePayload::LegacyIntArray {
                        dimensions: field.dimensions.clone(),
                        rows: rows
                            .into_iter()
                            .map(|(coordinates, values)| brera_vm::LegacyIntRow {
                                coordinates: coordinates[..rank - 1].to_vec(),
                                values,
                            })
                            .collect(),
                    },
                },
            )?;
            continue;
        }
        if rank != 1 {
            let length = array_length(&field.dimensions, &name)?;
            budget.reserve_elements(length)?;
            let mut values = ArrayValues::zeros(string, length)?;
            reader.extended_array(rank, |indices, value| {
                let Some(index) = flatten_index(&field.dimensions, &indices[..rank]) else {
                    return Ok(());
                };
                values.set(index, value, &name)
            })?;
            insert_first(
                entries,
                SaveEntry {
                    key: field.name.clone(),
                    value: values.payload(field.dimensions.clone())?,
                },
            )?;
            continue;
        }
        let maximum_length = array_length(&field.dimensions, &name)?;
        let mut extent_reader = reader.clone();
        let mut source_length = 0_usize;
        extent_reader.extended_array(1, |indices, _| {
            source_length = source_length.max(indices[0].saturating_add(1).min(maximum_length));
            Ok(())
        })?;
        let source_dimensions = vec![source_length as u32];
        let length = brera_vm::save_array_length(&source_dimensions).ok_or_else(|| {
            CodecError::Invalid(format!("legacy array {name} dimensions exceed size limit"))
        })?;
        budget.reserve_elements(length)?;
        let mut values = ArrayValues::zeros(string, length)?;
        reader.extended_array(1, |indices, value| {
            if indices[0] >= source_length {
                return Ok(());
            }
            values.set(indices[0], value, &name)
        })?;
        insert_first(
            entries,
            SaveEntry {
                key: field.name.clone(),
                value: values.payload(source_dimensions)?,
            },
        )?;
        continue;
    }
    reader.expect(SEPARATOR)
}

fn insert_scalar(
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    name: &str,
    character: bool,
    value: Scalar,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    let Some(field) = layout.field(name, character) else {
        return Ok(());
    };
    if !field.dimensions.is_empty() || field.string != value.is_string() {
        return Err(CodecError::Invalid(format!(
            "legacy save layout for {name} does not match its scalar"
        )));
    }
    if let Scalar::String(value) = &value {
        budget.reserve_string(value.len())?;
    }
    insert_first(
        entries,
        SaveEntry {
            key: field.name.clone(),
            value: match value {
                Scalar::Int(value) => SavePayload::Int(value),
                Scalar::String(value) => SavePayload::String(value.into()),
            },
        },
    )?;
    Ok(())
}

fn insert_game_scalar(
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    name: &str,
    character: bool,
    value: Scalar,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    if !character && name == "SAVEDATA_TEXT" {
        if !matches!(&value, Scalar::String(_)) {
            return Err(CodecError::Invalid(
                "legacy SAVEDATA_TEXT metadata must be a scalar string".into(),
            ));
        }
        if entries.iter().any(|entry| entry.key == "SAVEDATA_TEXT") {
            return Err(CodecError::Invalid(
                "legacy save contains duplicate SAVEDATA_TEXT metadata".into(),
            ));
        }
        if let Scalar::String(value) = &value {
            budget.reserve_string(value.len())?;
        }
        entries.push(SaveEntry {
            key: "SAVEDATA_TEXT".into(),
            value: match value {
                Scalar::String(value) => SavePayload::String(value.into()),
                Scalar::Int(_) => unreachable!("metadata integer rejected above"),
            },
        });
        return Ok(());
    }
    insert_scalar(layout, entries, name, character, value, budget)
}

fn normalize_game_metadata(entries: &mut Vec<SaveEntry>) {
    entries.retain(|entry| entry.key != "SAVEDATA_TEXT");
}

fn insert_array(
    layout: &LegacySaveLayout,
    entries: &mut Vec<SaveEntry>,
    name: &str,
    character: bool,
    mut values: ArrayValues,
    budget: &mut DecodeBudget,
) -> Result<(), CodecError> {
    let Some(field) = layout.field(name, character) else {
        return Ok(());
    };
    if field.dimensions.len() != 1 || field.string != values.is_string() {
        return Err(CodecError::Invalid(format!(
            "legacy save layout for {name} does not match its array"
        )));
    }
    values.resize(field.dimensions[0] as usize, budget)?;
    insert_first(
        entries,
        SaveEntry {
            key: field.name.clone(),
            value: values.payload(field.dimensions.clone())?,
        },
    )?;
    Ok(())
}

fn insert_first(entries: &mut Vec<SaveEntry>, entry: SaveEntry) -> Result<(), CodecError> {
    if entries.iter().any(|existing| existing.key == entry.key) {
        return Ok(());
    }
    entries
        .try_reserve(1)
        .map_err(|_| CodecError::Invalid("legacy entry allocation failed".into()))?;
    entries.push(entry);
    Ok(())
}

fn array_length(dimensions: &[u32], name: &str) -> Result<usize, CodecError> {
    if dimensions.contains(&0) {
        return Err(CodecError::Invalid(format!(
            "array {name} dimensions must be non-zero"
        )));
    }
    dimensions
        .iter()
        .try_fold(1_usize, |length, dimension| {
            length
                .checked_mul(*dimension as usize)
                .ok_or_else(|| CodecError::Invalid(format!("array {name} dimensions overflow")))
        })
        .and_then(|length| {
            (length <= MAX_ARRAY_ELEMENTS)
                .then_some(length)
                .ok_or_else(|| CodecError::Invalid(format!("array {name} exceeds size limit")))
        })
}

fn base_array_limit(
    layout: &LegacySaveLayout,
    name: &str,
    character: bool,
    string: bool,
) -> Result<Option<usize>, CodecError> {
    let Some(field) = layout.field(name, character) else {
        return Ok(None);
    };
    if field.string != string || field.dimensions.len() != 1 {
        return Err(CodecError::Invalid(format!(
            "legacy save layout for {name} does not match its array"
        )));
    }
    Ok(Some(array_length(&field.dimensions, name)?))
}

fn legacy_user_character_variables(layout: &LegacySaveLayout) -> Vec<String> {
    layout
        .fields
        .iter()
        .filter(|field| field.character && brera_core::variable_exact(&field.name).is_none())
        .map(|field| field.name.clone())
        .collect()
}

fn flatten_index(dimensions: &[u32], indices: &[usize]) -> Option<usize> {
    if dimensions.len() != indices.len() {
        return None;
    }
    dimensions
        .iter()
        .zip(indices)
        .try_fold(0_usize, |flat, (dimension, index)| {
            (*index < *dimension as usize)
                .then(|| flat.checked_mul(*dimension as usize)?.checked_add(*index))
                .flatten()
        })
}

enum Scalar {
    Int(i64),
    String(String),
}

impl Scalar {
    fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }
}

enum ArrayValues {
    Int(Vec<i64>),
    String(Vec<brera_core::EraString>),
    SparseInt(Vec<(u32, i64)>),
    SparseString(Vec<(u32, brera_core::EraString)>),
}

impl ArrayValues {
    fn is_string(&self) -> bool {
        matches!(self, Self::String(_) | Self::SparseString(_))
    }

    fn zeros(string: bool, length: usize) -> Result<Self, CodecError> {
        if length > 2_000_000 {
            return Ok(if string {
                Self::SparseString(Vec::new())
            } else {
                Self::SparseInt(Vec::new())
            });
        }
        if string {
            validate_array_capacity::<brera_core::EraString>(length)?;
            let mut values = Vec::new();
            values
                .try_reserve_exact(length)
                .map_err(|_| CodecError::Invalid("legacy array allocation failed".into()))?;
            values.resize(length, brera_core::EraString::new());
            Ok(Self::String(values))
        } else {
            validate_array_capacity::<i64>(length)?;
            let mut values = Vec::new();
            values
                .try_reserve_exact(length)
                .map_err(|_| CodecError::Invalid("legacy array allocation failed".into()))?;
            values.resize(length, 0);
            Ok(Self::Int(values))
        }
    }

    fn resize(&mut self, length: usize, budget: &mut DecodeBudget) -> Result<(), CodecError> {
        budget.reserve_elements(length)?;
        match self {
            Self::Int(values) => {
                validate_array_capacity::<i64>(length)?;
                values
                    .try_reserve_exact(length.saturating_sub(values.len()))
                    .map_err(|_| CodecError::Invalid("legacy array allocation failed".into()))?;
                values.resize(length, 0);
                values.truncate(length);
            }
            Self::String(values) => {
                validate_array_capacity::<brera_core::EraString>(length)?;
                values
                    .try_reserve_exact(length.saturating_sub(values.len()))
                    .map_err(|_| CodecError::Invalid("legacy array allocation failed".into()))?;
                values.resize(length, brera_core::EraString::new());
                values.truncate(length);
            }
            Self::SparseInt(_) | Self::SparseString(_) => {}
        }
        Ok(())
    }

    fn set(&mut self, index: usize, value: &str, name: &str) -> Result<(), CodecError> {
        match self {
            Self::Int(values) => {
                values[index] = value.parse().map_err(|_| {
                    CodecError::Invalid(format!("extended array {name} contains invalid integer"))
                })?;
            }
            Self::String(values) => values[index] = copy_string(value)?.into(),
            Self::SparseInt(values) => {
                let value = value.parse().map_err(|_| {
                    CodecError::Invalid(format!("extended array {name} contains invalid integer"))
                })?;
                if value == 0 {
                    if let Ok(position) =
                        values.binary_search_by_key(&(index as u32), |(stored, _)| *stored)
                    {
                        values.remove(position);
                    }
                    return Ok(());
                }
                match values.binary_search_by_key(&(index as u32), |(stored, _)| *stored) {
                    Ok(position) => values[position].1 = value,
                    Err(_position) if values.len() >= brera_vm::MAX_SAVE_ARRAY_STORED_VALUES => {
                        return Err(CodecError::Invalid(
                            "legacy stored array values exceed size limit".into(),
                        ));
                    }
                    Err(position) => values.insert(position, (index as u32, value)),
                }
            }
            Self::SparseString(values) => {
                let value: brera_core::EraString = copy_string(value)?.into();
                if value.is_empty() {
                    if let Ok(position) =
                        values.binary_search_by_key(&(index as u32), |(stored, _)| *stored)
                    {
                        values.remove(position);
                    }
                    return Ok(());
                }
                match values.binary_search_by_key(&(index as u32), |(stored, _)| *stored) {
                    Ok(position) => values[position].1 = value,
                    Err(_position) if values.len() >= brera_vm::MAX_SAVE_ARRAY_STORED_VALUES => {
                        return Err(CodecError::Invalid(
                            "legacy stored array values exceed size limit".into(),
                        ));
                    }
                    Err(position) => values.insert(position, (index as u32, value)),
                }
            }
        }
        Ok(())
    }

    fn payload(self, dimensions: Vec<u32>) -> Result<SavePayload, CodecError> {
        Ok(match self {
            Self::Int(values) => SavePayload::IntArray { dimensions, values },
            Self::String(values) => SavePayload::StringArray { dimensions, values },
            Self::SparseInt(values) => SavePayload::SparseIntArray {
                dimensions,
                default: 0,
                default_ranges: Vec::new(),
                values,
            },
            Self::SparseString(values) => SavePayload::SparseStringArray {
                dimensions,
                default: brera_core::EraString::default(),
                default_ranges: Vec::new(),
                values,
            },
        })
    }
}

#[derive(Default)]
struct Writer {
    text: String,
    stored_array_values: usize,
}

impl Writer {
    fn line(&mut self, value: &str) -> Result<(), CodecError> {
        self.reserve_line(value.len())?;
        self.push_line(value);
        Ok(())
    }

    fn integer(&mut self, value: impl ToString) -> Result<(), CodecError> {
        self.line(&value.to_string())
    }

    fn integer_array(&mut self, values: &[i64]) -> Result<(), CodecError> {
        let length = values
            .iter()
            .rposition(|value| *value != 0)
            .map_or(0, |index| index + 1);
        for value in &values[..length] {
            self.reserve_stored_array_value()?;
            self.integer(value)?;
        }
        self.line(FINISHER)
    }

    fn array_string(&mut self, value: &brera_core::EraString) -> Result<(), CodecError> {
        if value.as_str() == Some(FINISHER) {
            return Err(CodecError::Invalid(
                "legacy string array contains its finisher".into(),
            ));
        }
        self.era_string(value)
    }

    fn string_array(&mut self, values: &[brera_core::EraString]) -> Result<(), CodecError> {
        let length = values
            .iter()
            .rposition(|value| !value.is_empty())
            .map_or(0, |index| index + 1);
        for value in &values[..length] {
            self.reserve_stored_array_value()?;
            self.array_string(value)?;
        }
        self.line(FINISHER)
    }

    fn reserve_stored_array_value(&mut self) -> Result<(), CodecError> {
        self.stored_array_values = self
            .stored_array_values
            .checked_add(1)
            .filter(|count| *count <= brera_vm::MAX_SAVE_ARRAY_STORED_VALUES)
            .ok_or_else(|| {
                CodecError::Invalid("legacy stored array values exceed size limit".into())
            })?;
        Ok(())
    }

    fn ensure_stored_array_values(&self, count: usize) -> Result<(), CodecError> {
        self.stored_array_values
            .checked_add(count)
            .filter(|count| *count <= brera_vm::MAX_SAVE_ARRAY_STORED_VALUES)
            .map(|_| ())
            .ok_or_else(|| {
                CodecError::Invalid("legacy stored array values exceed size limit".into())
            })
    }

    fn integer_payload(&mut self, payload: Option<&SavePayload>) -> Result<(), CodecError> {
        match payload {
            Some(SavePayload::IntArray { values, .. }) => self.integer_array(values),
            Some(SavePayload::SparseIntArray {
                dimensions,
                default,
                default_ranges,
                values,
                ..
            }) => self.integer_sparse_array(dimensions, *default, default_ranges, values),
            _ => self.integer_array(&[]),
        }
    }

    fn string_payload(&mut self, payload: Option<&SavePayload>) -> Result<(), CodecError> {
        match payload {
            Some(SavePayload::StringArray { values, .. }) => self.string_array(values),
            Some(SavePayload::SparseStringArray {
                dimensions,
                default,
                default_ranges,
                values,
                ..
            }) => self.string_sparse_array(dimensions, default, default_ranges, values),
            _ => self.string_array(&[]),
        }
    }

    fn integer_sparse_array(
        &mut self,
        dimensions: &[u32],
        default: i64,
        default_ranges: &[SparseIntDefaultRange],
        values: &[(u32, i64)],
    ) -> Result<(), CodecError> {
        let length = brera_vm::save_array_length(dimensions).ok_or_else(|| {
            CodecError::Invalid("sparse array dimensions exceed size limit".into())
        })?;
        let last = if default_ranges.is_empty() {
            sparse_last_index(length, &default, values)
        } else {
            sparse_last_index_ranges(dimensions, &default, default_ranges, values)
        };
        let Some(last) = last else {
            return self.line(FINISHER);
        };
        for index in 0..=last {
            self.reserve_stored_array_value()?;
            let value = if default_ranges.is_empty() {
                sparse_int_value(default, length, values, index)
            } else {
                sparse_int_value_ranges(dimensions, default, default_ranges, values, index)
            };
            self.integer(value)?;
        }
        self.line(FINISHER)
    }

    fn string_sparse_array(
        &mut self,
        dimensions: &[u32],
        default: &brera_core::EraString,
        default_ranges: &[SparseStringDefaultRange],
        values: &[(u32, brera_core::EraString)],
    ) -> Result<(), CodecError> {
        let length = brera_vm::save_array_length(dimensions).ok_or_else(|| {
            CodecError::Invalid("sparse array dimensions exceed size limit".into())
        })?;
        let last = if default_ranges.is_empty() {
            sparse_last_index(length, default, values)
        } else {
            sparse_last_index_ranges(dimensions, default, default_ranges, values)
        };
        let Some(last) = last else {
            return self.line(FINISHER);
        };
        for index in 0..=last {
            self.reserve_stored_array_value()?;
            let value = if default_ranges.is_empty() {
                sparse_string_value(default, values, index)
            } else {
                sparse_string_value_ranges(dimensions, default, default_ranges, values, index)
            };
            self.array_string(value)?;
        }
        self.line(FINISHER)
    }

    fn extended(&mut self, name: &str, payload: &SavePayload) -> Result<(), CodecError> {
        match payload {
            SavePayload::Int(value) => self.line_parts(&[name, ":", &value.to_string()])?,
            SavePayload::String(value) => self.era_string_parts(&[name, ":"], value)?,
            SavePayload::IntArray { dimensions, values } => {
                self.extended_int_array(name, dimensions, values)?
            }
            SavePayload::LegacyIntArray { dimensions, rows } => {
                self.extended_legacy_int_array(name, dimensions, rows)?
            }
            SavePayload::StringArray { dimensions, values } => {
                self.extended_string_array(name, dimensions, values)?
            }
            SavePayload::SparseIntArray {
                dimensions,
                default,
                default_ranges,
                values,
            } => {
                self.extended_sparse_int_array(name, dimensions, *default, default_ranges, values)?
            }
            SavePayload::SparseStringArray {
                dimensions,
                default,
                default_ranges,
                values,
            } => self.extended_sparse_string_array(
                name,
                dimensions,
                default,
                default_ranges,
                values,
            )?,
            SavePayload::Map(_) | SavePayload::Xml(_) | SavePayload::DataTable { .. } => {}
        }
        Ok(())
    }

    fn array_name(&mut self, name: &str) -> Result<(), CodecError> {
        if matches!(name, FINISHER | SEPARATOR) {
            return Err(CodecError::Invalid(
                "legacy array name collides with a framing marker".into(),
            ));
        }
        self.line(name)
    }

    fn extended_legacy_int_array(
        &mut self,
        name: &str,
        dimensions: &[u32],
        rows: &[brera_vm::LegacyIntRow],
    ) -> Result<(), CodecError> {
        if rows.is_empty() {
            return Ok(());
        }
        self.array_name(name)?;
        if dimensions.len() == 2 {
            let mut next = 0;
            for row in rows {
                while next < row.coordinates[0] {
                    self.line("")?;
                    next += 1;
                }
                self.integer_row(&row.values)?;
                next += 1;
            }
        } else {
            let mut plane = None;
            let mut next_plane = 0;
            let mut next = 0;
            for row in rows {
                if plane != Some(row.coordinates[0]) {
                    if plane.is_some() {
                        self.line("}")?;
                    }
                    while next_plane < row.coordinates[0] {
                        self.line_parts(&[&next_plane.to_string(), "{"])?;
                        self.line("}")?;
                        next_plane += 1;
                    }
                    self.line_parts(&[&row.coordinates[0].to_string(), "{"])?;
                    plane = Some(row.coordinates[0]);
                    next_plane = row.coordinates[0] + 1;
                    next = 0;
                }
                while next < row.coordinates[1] {
                    self.line("")?;
                    next += 1;
                }
                self.integer_row(&row.values)?;
                next += 1;
            }
            self.line("}")?;
        }
        self.line(FINISHER)
    }

    fn extended_int_array(
        &mut self,
        name: &str,
        dimensions: &[u32],
        values: &[i64],
    ) -> Result<(), CodecError> {
        self.extended_complete_int_array(name, dimensions, |index| values[index])
    }

    fn extended_sparse_int_array(
        &mut self,
        name: &str,
        dimensions: &[u32],
        default: i64,
        default_ranges: &[SparseIntDefaultRange],
        values: &[(u32, i64)],
    ) -> Result<(), CodecError> {
        let length = brera_vm::save_array_length(dimensions).ok_or_else(|| {
            CodecError::Invalid("sparse array dimensions exceed size limit".into())
        })?;
        self.extended_complete_int_array(name, dimensions, |index| {
            if default_ranges.is_empty() {
                sparse_int_value(default, length, values, index)
            } else {
                sparse_int_value_ranges(dimensions, default, default_ranges, values, index)
            }
        })
    }

    fn extended_complete_int_array(
        &mut self,
        name: &str,
        dimensions: &[u32],
        mut value: impl FnMut(usize) -> i64,
    ) -> Result<(), CodecError> {
        let length = brera_vm::save_array_length(dimensions)
            .ok_or_else(|| CodecError::Invalid("array dimensions exceed size limit".into()))?;
        if length == 0 {
            return Ok(());
        }
        self.ensure_stored_array_values(length)?;
        self.array_name(name)?;
        match dimensions {
            [_] => {
                use std::fmt::Write as _;
                let mut item = String::with_capacity(20);
                for index in 0..length {
                    self.reserve_stored_array_value()?;
                    item.clear();
                    write!(&mut item, "{}", value(index)).expect("string formatting is infallible");
                    self.line(&item)?;
                }
            }
            [rows, columns] => {
                let columns = *columns as usize;
                for row in 0..*rows as usize {
                    self.integer_row_values(columns, |index| value(row * columns + index))?;
                }
            }
            [planes, rows, columns] => {
                let rows = *rows as usize;
                let columns = *columns as usize;
                for plane in 0..*planes as usize {
                    self.line_parts(&[&plane.to_string(), "{"])?;
                    for row in 0..rows {
                        self.integer_row_values(columns, |index| {
                            value((plane * rows + row) * columns + index)
                        })?;
                    }
                    self.line("}")?;
                }
            }
            _ => {
                return Err(CodecError::Unsupported(
                    "legacy text saves cannot represent arrays with this rank",
                ));
            }
        }
        self.line(FINISHER)
    }

    fn integer_row_values(
        &mut self,
        length: usize,
        mut value: impl FnMut(usize) -> i64,
    ) -> Result<(), CodecError> {
        use std::fmt::Write as _;
        if length > 1 && (0..length).all(|index| value(index) == 0) {
            self.ensure_stored_array_values(length)?;
            let bytes = length
                .checked_mul(2)
                .and_then(|bytes| bytes.checked_sub(1))
                .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
            self.reserve_line(bytes)?;
            self.stored_array_values += length;
            if !self.text.is_empty() {
                self.text.push_str("\r\n");
            }
            for _ in 1..length {
                self.text.push_str("0,");
            }
            self.text.push('0');
            return Ok(());
        }
        let limit = crate::MAX_INFLATED_SAVE_BYTES
            .checked_sub(self.text.len())
            .and_then(|remaining| remaining.checked_sub(usize::from(!self.text.is_empty()) * 2 + 2))
            .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
        let mut line = String::new();
        let mut item = String::with_capacity(20);
        for index in 0..length {
            self.reserve_stored_array_value()?;
            item.clear();
            write!(&mut item, "{}", value(index)).expect("string formatting is infallible");
            let additional = item.len() + usize::from(index != 0);
            line.len()
                .checked_add(additional)
                .filter(|total| *total <= limit)
                .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
            line.try_reserve(additional)
                .map_err(|_| CodecError::Invalid("legacy text allocation failed".into()))?;
            if index != 0 {
                line.push(',');
            }
            line.push_str(&item);
        }
        self.line(&line)
    }

    fn extended_array_string(&mut self, value: &brera_core::EraString) -> Result<(), CodecError> {
        if value.as_str() == Some(SEPARATOR) {
            return Err(CodecError::Invalid(
                "legacy string array contains its section separator".into(),
            ));
        }
        self.array_string(value)
    }

    fn extended_string_array(
        &mut self,
        name: &str,
        dimensions: &[u32],
        values: &[brera_core::EraString],
    ) -> Result<(), CodecError> {
        if dimensions.len() != 1 {
            return Err(CodecError::Unsupported(
                "legacy text saves cannot represent multidimensional string arrays",
            ));
        }
        if values.is_empty() {
            return Ok(());
        }
        self.ensure_stored_array_values(values.len())?;
        self.array_name(name)?;
        for value in values {
            self.reserve_stored_array_value()?;
            self.extended_array_string(value)?;
        }
        self.line(FINISHER)
    }

    fn extended_sparse_string_array(
        &mut self,
        name: &str,
        dimensions: &[u32],
        default: &brera_core::EraString,
        default_ranges: &[SparseStringDefaultRange],
        values: &[(u32, brera_core::EraString)],
    ) -> Result<(), CodecError> {
        if dimensions.len() != 1 {
            return Err(CodecError::Unsupported(
                "legacy text saves cannot represent multidimensional string arrays",
            ));
        }
        let length = brera_vm::save_array_length(dimensions).ok_or_else(|| {
            CodecError::Invalid("sparse array dimensions exceed size limit".into())
        })?;
        if length == 0 {
            return Ok(());
        }
        self.ensure_stored_array_values(length)?;
        self.array_name(name)?;
        for index in 0..length {
            self.reserve_stored_array_value()?;
            let value = if default_ranges.is_empty() {
                sparse_string_value(default, values, index)
            } else {
                sparse_string_value_ranges(dimensions, default, default_ranges, values, index)
            };
            self.extended_array_string(value)?;
        }
        self.line(FINISHER)
    }

    fn integer_row(&mut self, values: &[i64]) -> Result<(), CodecError> {
        let length = values
            .iter()
            .try_fold(0_usize, |length, value| {
                length.checked_add(value.to_string().len() + 1)
            })
            .and_then(|length| length.checked_sub(usize::from(!values.is_empty())))
            .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
        self.reserve_line(length)?;
        let mut line = String::new();
        line.try_reserve_exact(length)
            .map_err(|_| CodecError::Invalid("legacy text allocation failed".into()))?;
        for _ in values {
            self.reserve_stored_array_value()?;
        }
        for (index, value) in values.iter().enumerate() {
            if index != 0 {
                line.push(',');
            }
            line.push_str(&value.to_string());
        }
        self.push_line(&line);
        Ok(())
    }

    fn era_string(&mut self, value: &brera_core::EraString) -> Result<(), CodecError> {
        if let Some(value) = value.as_str() {
            return self.line(value);
        }
        let length = value
            .utf16_len()
            .checked_mul(3)
            .ok_or_else(|| CodecError::Invalid("legacy string size overflow".into()))?;
        self.reserve_line(length)?;
        self.push_line(&value.to_string_lossy());
        Ok(())
    }

    fn era_string_parts(
        &mut self,
        prefix: &[&str],
        value: &brera_core::EraString,
    ) -> Result<(), CodecError> {
        if let Some(value) = value.as_str() {
            let mut parts = prefix.to_vec();
            parts.push(value);
            return self.line_parts(&parts);
        }
        let prefix_length = prefix
            .iter()
            .try_fold(0_usize, |length, value| length.checked_add(value.len()));
        let length = prefix_length
            .and_then(|length| length.checked_add(value.utf16_len().checked_mul(3)?))
            .ok_or_else(|| CodecError::Invalid("legacy string size overflow".into()))?;
        self.reserve_line(length)?;
        let value = value.to_string_lossy();
        self.push_line_parts(prefix, &value);
        Ok(())
    }

    fn line_parts(&mut self, parts: &[&str]) -> Result<(), CodecError> {
        let length = parts
            .iter()
            .try_fold(0_usize, |length, value| length.checked_add(value.len()))
            .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
        self.reserve_line(length)?;
        self.push_line_parts(parts, "");
        Ok(())
    }

    fn reserve_line(&mut self, length: usize) -> Result<(), CodecError> {
        let separator = usize::from(!self.text.is_empty()) * 2;
        let total = self
            .text
            .len()
            .checked_add(separator)
            .and_then(|total| total.checked_add(length))
            .and_then(|total| total.checked_add(2))
            .filter(|total| *total <= crate::MAX_INFLATED_SAVE_BYTES)
            .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
        let needed = total - self.text.len() - 2;
        if self.text.capacity() - self.text.len() >= needed {
            return Ok(());
        }
        let available = crate::MAX_INFLATED_SAVE_BYTES - self.text.len();
        let growth = self.text.capacity().max(64 * 1024);
        self.text
            .try_reserve_exact(needed.max(growth).min(available))
            .map_err(|_| CodecError::Invalid("legacy text allocation failed".into()))
    }

    fn push_line(&mut self, value: &str) {
        if !self.text.is_empty() {
            self.text.push_str("\r\n");
        }
        self.text.push_str(value);
    }

    fn push_line_parts(&mut self, parts: &[&str], suffix: &str) {
        if !self.text.is_empty() {
            self.text.push_str("\r\n");
        }
        for part in parts {
            self.text.push_str(part);
        }
        self.text.push_str(suffix);
    }

    fn finish(mut self) -> Result<String, CodecError> {
        self.text
            .try_reserve_exact(2)
            .map_err(|_| CodecError::Invalid("legacy text allocation failed".into()))?;
        self.text.push_str("\r\n");
        Ok(self.text)
    }
}

#[derive(Default)]
struct DecodeBudget {
    elements: usize,
    string_bytes: usize,
}

impl DecodeBudget {
    fn reserve_elements(&mut self, count: usize) -> Result<(), CodecError> {
        if reserve_array_elements(&mut self.elements, count) {
            Ok(())
        } else {
            Err(CodecError::Invalid(
                "legacy save array elements exceed size limit".into(),
            ))
        }
    }

    fn reserve_string(&mut self, bytes: usize) -> Result<(), CodecError> {
        self.string_bytes = self
            .string_bytes
            .checked_add(bytes)
            .filter(|total| *total <= crate::MAX_INFLATED_SAVE_BYTES)
            .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
        Ok(())
    }
}

#[derive(Clone)]
struct Reader<'a> {
    lines: std::iter::Peekable<std::str::SplitTerminator<'a, char>>,
    position: usize,
    elements: usize,
    string_bytes: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Result<Self, CodecError> {
        Ok(Self {
            lines: text.split_terminator('\n').peekable(),
            position: 0,
            elements: 0,
            string_bytes: 0,
        })
    }

    fn peek(&mut self) -> Result<&'a str, CodecError> {
        self.lines
            .peek()
            .copied()
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .ok_or_else(|| CodecError::Invalid("legacy text save ended unexpectedly".into()))
    }

    fn line(&mut self, label: &str) -> Result<&'a str, CodecError> {
        if self.position == MAX_TEXT_LINES {
            return Err(CodecError::Invalid(
                "legacy text save contains too many lines".into(),
            ));
        }
        let value = self
            .lines
            .next()
            .ok_or_else(|| CodecError::Invalid(format!("legacy save is missing {label}")))?;
        self.position += 1;
        Ok(value.strip_suffix('\r').unwrap_or(value))
    }

    fn expect(&mut self, expected: &str) -> Result<(), CodecError> {
        let actual = self.line(expected)?;
        if actual == expected {
            Ok(())
        } else {
            Err(CodecError::Invalid(format!(
                "expected {expected}, found {actual}"
            )))
        }
    }

    fn integer(&mut self, label: &str) -> Result<i64, CodecError> {
        self.line(label)?
            .parse()
            .map_err(|_| CodecError::Invalid(format!("legacy {label} is not an integer")))
    }

    fn length(&mut self, label: &str) -> Result<usize, CodecError> {
        usize::try_from(self.integer(label)?)
            .map_err(|_| CodecError::Invalid(format!("legacy {label} is negative or too large")))
    }

    fn string(&mut self, label: &str) -> Result<String, CodecError> {
        let value = self.line(label)?;
        copy_string(value)
    }

    fn reserve_array_value(&mut self, value: &str) -> Result<(), CodecError> {
        if !reserve_array_elements(&mut self.elements, 1) {
            return Err(CodecError::Invalid(
                "legacy save array elements exceed size limit".into(),
            ));
        }
        self.string_bytes = self
            .string_bytes
            .checked_add(value.len())
            .filter(|total| *total <= crate::MAX_INFLATED_SAVE_BYTES)
            .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
        Ok(())
    }

    fn reserve_array_string(&mut self, value: &str) -> Result<(), CodecError> {
        self.string_bytes = self
            .string_bytes
            .checked_add(value.len())
            .filter(|total| *total <= crate::MAX_INFLATED_SAVE_BYTES)
            .ok_or_else(|| CodecError::Invalid("legacy text save exceeds size limit".into()))?;
        Ok(())
    }

    fn visit_cell(
        &mut self,
        indices: [usize; 3],
        value: &str,
        visit: &mut impl FnMut([usize; 3], &str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        if !reserve_array_elements(&mut self.elements, 1) {
            return Err(CodecError::Invalid(
                "legacy save array elements exceed size limit".into(),
            ));
        }
        visit(indices, value)
    }

    fn skip_extended_array(&mut self, rank: usize) -> Result<(), CodecError> {
        self.extended_array(rank, |_, _| Ok(()))
    }

    fn raw_array(
        &mut self,
        limit: Option<usize>,
    ) -> Result<Vec<brera_core::EraString>, CodecError> {
        let mut values = Vec::new();
        while self.peek()? != FINISHER {
            let value = self.line("array value")?;
            self.reserve_array_value(value)?;
            let Some(limit) = limit else {
                continue;
            };
            if values.len() < limit {
                reserve_array_slot(&mut values)?;
                values.push(copy_string(value)?.into());
            }
        }
        self.expect(FINISHER)?;
        Ok(values)
    }

    fn integer_array(&mut self, label: &str, limit: Option<usize>) -> Result<Vec<i64>, CodecError> {
        let mut values = Vec::new();
        while self.peek()? != FINISHER {
            let value = self.line("array value")?;
            self.reserve_array_value(value)?;
            if limit.is_some_and(|limit| values.len() >= limit) {
                continue;
            }
            let value = value.parse().map_err(|_| {
                CodecError::Invalid(format!("legacy {label} contains an invalid integer"))
            })?;
            if limit.is_none() {
                continue;
            }
            reserve_array_slot(&mut values)?;
            values.push(value);
        }
        self.expect(FINISHER)?;
        Ok(values)
    }

    fn seek_extension(&mut self) -> Result<Option<u16>, CodecError> {
        let mut skipped = false;
        while let Some(line) = self.next_line()? {
            let version = match line {
                START_1700 => 1700,
                START_1708 => 1708,
                START_1729 => 1729,
                START_1803 => 1803,
                START_1808 => 1808,
                _ => {
                    skipped = true;
                    continue;
                }
            };
            return Ok(Some(version));
        }
        if skipped {
            return Err(CodecError::Invalid(
                "legacy text save has trailing data".into(),
            ));
        }
        Ok(None)
    }

    fn next_line(&mut self) -> Result<Option<&'a str>, CodecError> {
        if self.lines.peek().is_none() {
            return Ok(None);
        }
        if self.position == MAX_TEXT_LINES {
            return Err(CodecError::Invalid(
                "legacy text save contains too many lines".into(),
            ));
        }
        let line = self.lines.next().expect("line was peeked");
        self.position += 1;
        Ok(Some(line.strip_suffix('\r').unwrap_or(line)))
    }

    fn finish(&mut self) -> Result<(), CodecError> {
        if self.lines.peek().is_none() {
            Ok(())
        } else {
            Err(CodecError::Invalid(
                "legacy text save has trailing data".into(),
            ))
        }
    }

    fn extended_integer_array(
        &mut self,
        rank: usize,
        mut visit: impl FnMut([usize; 3], Option<&str>, usize) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.extended_rows(rank, |reader, mut indices, line| {
            let bytes = line.as_bytes();
            let count = bytes.len() / 2 + 1;
            if bytes.len() % 2 == 1
                && bytes.last() == Some(&b'0')
                && bytes.chunks_exact(2).all(|pair| pair == b"0,")
                && reserve_array_elements(&mut reader.elements, count)
            {
                return visit(indices, None, count);
            }
            for (column, value) in line.split(',').enumerate() {
                indices[rank - 1] = column;
                reader.visit_cell(indices, value, &mut |indices, value| {
                    visit(indices, Some(value), 1)
                })?;
            }
            Ok(())
        })
    }

    fn extended_array(
        &mut self,
        rank: usize,
        mut visit: impl FnMut([usize; 3], &str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match rank {
            1 => {
                let mut index = 0;
                while self.peek()? != FINISHER {
                    let value = self.line("array value")?;
                    self.reserve_array_string(value)?;
                    self.visit_cell([index, 0, 0], value, &mut visit)?;
                    index += 1;
                }
                self.expect(FINISHER)?;
                Ok(())
            }
            2 | 3 => self.extended_rows(rank, |reader, mut indices, line| {
                for (column, value) in line.split(',').enumerate() {
                    indices[rank - 1] = column;
                    reader.visit_cell(indices, value, &mut visit)?;
                }
                Ok(())
            }),
            _ => unreachable!(),
        }
    }

    fn extended_rows(
        &mut self,
        rank: usize,
        mut visit: impl FnMut(&mut Self, [usize; 3], &str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let mut indices = [0; 3];
        while self.peek()? != FINISHER {
            if rank == 3 {
                indices[0] = self
                    .line("3D array plane")?
                    .strip_suffix('{')
                    .and_then(|value| value.parse::<usize>().ok())
                    .ok_or_else(|| CodecError::Invalid("invalid 3D array plane header".into()))?;
            }
            indices[rank - 2] = 0;
            while self.peek()? != if rank == 3 { "}" } else { FINISHER } {
                let line = self.line(if rank == 3 {
                    "3D array row"
                } else {
                    "2D array row"
                })?;
                self.reserve_array_string(line)?;
                if !line.is_empty() {
                    visit(self, indices, line)?;
                }
                indices[rank - 2] += 1;
            }
            if rank == 3 {
                self.expect("}")?;
            }
        }
        self.expect(FINISHER)
    }
}

fn copy_string(value: &str) -> Result<String, CodecError> {
    let mut output = String::new();
    output
        .try_reserve_exact(value.len())
        .map_err(|_| CodecError::Invalid("legacy text allocation failed".into()))?;
    output.push_str(value);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use brera_core::EraString;
    use brera_vm::{LegacySaveField, LegacySaveLayout, SavePayload};

    use crate::CodecError;

    use super::{
        CHARACTER_INT_ARRAYS, DecodeBudget, MAX_ARRAY_ELEMENTS, MAX_CHARACTERS, MAX_TEXT_LINES,
        MAX_TOTAL_ARRAY_ELEMENTS, Reader, SEPARATOR, START_1700, START_1708, START_1729,
        START_1808, VARIABLE_INT_ARRAYS, Writer, decode_game, decode_global, decode_shift_jis,
        decode_text, encode_game, encode_global, encode_text, read_array_section,
        reserve_array_elements, reserve_string_bytes, valid_array_length, validate_input_size,
        validate_output_size,
    };

    #[test]
    fn reads_legacy_header_in_both_encodings_without_parsing_body() {
        let text = "77\n1234\n保存\ninvalid body\n";
        for utf8 in [false, true] {
            let bytes = encode_text(text, utf8).unwrap();
            let header = super::decode_game_header(&bytes, super::LegacyEncoding::Auto).unwrap();
            assert_eq!(
                (header.code, header.version, header.description.as_str()),
                (77, 1234, "保存")
            );
        }
    }

    #[test]
    fn rejects_string_array_framing_collision() {
        let mut writer = Writer::default();
        assert!(
            writer
                .string_array(&[EraString::from("__FINISHED")])
                .is_err()
        );
        let mut writer = Writer::default();
        assert!(writer.array_name("__EMU_SEPARATOR__").is_err());
        assert!(writer.array_name("__FINISHED").is_err());
        assert!(
            Writer::default()
                .extended_string_array("CUSTOM", &[1], &[EraString::from("__EMU_SEPARATOR__")])
                .is_err()
        );
        assert!(
            Writer::default()
                .extended_sparse_string_array(
                    "CUSTOM",
                    &[1],
                    &EraString::from("__EMU_SEPARATOR__"),
                    &[],
                    &[]
                )
                .is_err()
        );
        let mut writer = Writer::default();
        assert!(
            writer
                .string_array(&[EraString::from("__EMU_SEPARATOR__")])
                .is_ok()
        );
    }

    #[test]
    fn explicit_legacy_encoding_is_strict() {
        use super::{LegacyEncoding, decode_text_with_encoding};
        assert_eq!(
            decode_text_with_encoding(&[0xc2, 0xa1], LegacyEncoding::Auto).unwrap(),
            "¡"
        );
        assert_ne!(
            decode_text_with_encoding(&[0xc2, 0xa1], LegacyEncoding::Cp932).unwrap(),
            "¡"
        );
        assert!(decode_text_with_encoding(&[0x82, 0xa0], LegacyEncoding::Utf8).is_err());
        assert!(
            decode_text_with_encoding(&[0xef, 0xbb, 0xbf, 0x82, 0xa0], LegacyEncoding::Auto)
                .is_err()
        );
        let bytes = [0xa0, 0xfd, 0xfe, 0xff];
        let text = "\u{f8f0}\u{f8f1}\u{f8f2}\u{f8f3}";
        assert_eq!(
            decode_text_with_encoding(&bytes, LegacyEncoding::Auto).unwrap(),
            text
        );
        assert_eq!(
            decode_text_with_encoding(&bytes, LegacyEncoding::Cp932).unwrap(),
            text
        );
        assert_eq!(encode_text(text, false).unwrap(), bytes);
        let private_bytes = [0xf0, 0x40, 0xf9, 0xfc];
        let private_text = "\u{e000}\u{e757}";
        assert_eq!(
            decode_text_with_encoding(&private_bytes, LegacyEncoding::Cp932).unwrap(),
            private_text
        );
        assert_eq!(encode_text(private_text, false).unwrap(), private_bytes);
    }

    #[test]
    fn multidimensional_integer_rows_keep_explicit_zero_coverage() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field("CUSTOM", false, false, &[3, 3])],
        };
        let mut reader = Reader::new("CUSTOM\n1,0\n\n5\n__FINISHED\n__EMU_SEPARATOR__\n").unwrap();
        let mut entries = Vec::new();
        read_array_section(
            &mut reader,
            &layout,
            &mut entries,
            false,
            false,
            2,
            &mut DecodeBudget::default(),
        )
        .unwrap();
        let SavePayload::LegacyIntArray { dimensions, rows } = &entries[0].value else {
            panic!("expected partial integer array")
        };
        assert_eq!(dimensions, &[3, 3]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].coordinates, &[0]);
        assert_eq!(rows[0].values, &[1, 0]);
        assert_eq!(rows[1].coordinates, &[2]);
        assert_eq!(rows[1].values, &[5]);
        let mut writer = Writer::default();
        writer.extended("CUSTOM", &entries[0].value).unwrap();
        assert_eq!(
            writer.finish().unwrap(),
            "CUSTOM\r\n1,0\r\n\r\n5\r\n__FINISHED\r\n"
        );
    }

    #[test]
    fn zero_rows_preserve_partial_and_repeated_planes() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field("CUSTOM", false, false, &[2, 2, 4])],
        };
        let mut reader = Reader::new(
            "CUSTOM\n0{\n1,2,3,4\n0,0,0,0,0\n}\n0{\n0,0\n\n}\n1{\n0,0,0\n}\n__FINISHED\n__EMU_SEPARATOR__\n",
        )
        .unwrap();
        let mut entries = Vec::new();
        read_array_section(
            &mut reader,
            &layout,
            &mut entries,
            false,
            false,
            3,
            &mut DecodeBudget::default(),
        )
        .unwrap();
        let SavePayload::LegacyIntArray { rows, .. } = &entries[0].value else {
            panic!("expected integer rows")
        };
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].coordinates, &[0, 0]);
        assert_eq!(rows[0].values, &[0, 0, 3, 4]);
        assert_eq!(rows[1].coordinates, &[0, 1]);
        assert_eq!(rows[1].values, &[0, 0, 0, 0]);
        assert_eq!(rows[2].coordinates, &[1, 0]);
        assert_eq!(rows[2].values, &[0, 0, 0]);
    }

    #[test]
    fn zero_rows_keep_their_text_representation() {
        let mut writer = Writer::default();
        writer
            .extended_int_array("CUSTOM", &[2, 3], &[0, 0, 0, 0, 7, 0])
            .unwrap();
        assert_eq!(writer.stored_array_values, 6);
        assert_eq!(
            writer.finish().unwrap(),
            "CUSTOM\r\n0,0,0\r\n0,7,0\r\n__FINISHED\r\n"
        );
    }

    #[test]
    fn registered_multidimensional_builtins_are_game_sections() {
        let names = ["DITEMTYPE", "DA", "DB", "DC", "DD", "DE", "TA", "TB"];
        let fields = names
            .iter()
            .map(|name| {
                field(
                    name,
                    false,
                    false,
                    if name.starts_with('T') {
                        &[1, 1, 1]
                    } else {
                        &[1, 1]
                    },
                )
            })
            .collect();
        let variables = names
            .iter()
            .map(|name| {
                int_array(
                    name,
                    if name.starts_with('T') {
                        &[1, 1, 1]
                    } else {
                        &[1, 1]
                    },
                    &[1],
                )
            })
            .collect();
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields,
        };
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: vec![],
            variables,
            user_character_variables: vec![],
        };
        let encoded = encode_game(&document, &layout, true).unwrap();
        let decoded = decode_game(&encoded, &layout).unwrap();
        for name in names {
            assert!(decoded.variables.iter().any(|entry| entry.key == name && matches!(&entry.value, SavePayload::LegacyIntArray { rows, .. } if rows[0].values == [1])));
        }
    }

    #[test]
    fn complete_arrays_check_the_stored_value_budget_before_writing() {
        let mut writer = Writer {
            stored_array_values: brera_vm::MAX_SAVE_ARRAY_STORED_VALUES,
            ..Writer::default()
        };
        assert!(
            writer
                .extended_sparse_int_array("ZERO", &[1, 1], 0, &[], &[])
                .is_err()
        );
        assert!(writer.text.is_empty());
    }

    #[test]
    fn case_sensitive_user_array_does_not_become_builtin() {
        let layout = LegacySaveLayout {
            ignore_case: false,
            fields: vec![field("da", false, false, &[1, 1])],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 0,
            version: 0,
            description: String::new(),
            characters: vec![],
            variables: vec![int_array("da", &[1, 1], &[3])],
            user_character_variables: vec![],
        };
        let decoded =
            decode_global(&encode_global(&document, &layout, true).unwrap(), &layout).unwrap();
        assert!(decoded.variables.iter().any(|entry| entry.key == "da" && matches!(&entry.value, SavePayload::LegacyIntArray { rows, .. } if rows[0].values == [3])));
    }

    fn array(lines: &mut Vec<String>, values: &[&str]) {
        lines.extend(values.iter().map(|value| (*value).to_owned()));
        lines.push("__FINISHED".into());
    }

    #[test]
    fn rejects_oversized_character_count_before_allocation() {
        let data = format!("0\n0\nslot\n{}\n", MAX_CHARACTERS + 1);
        assert!(matches!(
            decode_game(
                data.as_bytes(),
                &LegacySaveLayout {
                    ignore_case: true,
                    fields: vec![]
                }
            ),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn encoder_rejects_oversized_character_count_before_writing() {
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 0,
            version: 0,
            description: String::new(),
            characters: vec![Vec::new(); MAX_CHARACTERS + 1],
            variables: Vec::new(),
            user_character_variables: Vec::new(),
        };
        assert_invalid(encode_game(
            &document,
            &LegacySaveLayout {
                ignore_case: true,
                fields: vec![],
            },
            true,
        ));
    }

    #[test]
    fn accepts_array_limit_with_required_structural_lines() {
        let mut text = String::with_capacity(MAX_ARRAY_ELEMENTS * 2 + 32);
        text.push_str("0\n0\n");
        for _ in 0..MAX_ARRAY_ELEMENTS {
            text.push_str("0\n");
        }
        text.push_str("__FINISHED\n__FINISHED\n");
        assert!(Reader::new(&text).is_ok());

        let mut array = Reader::new("1\n__FINISHED\n").unwrap();
        array.elements = MAX_ARRAY_ELEMENTS - 1;
        assert_eq!(
            array.raw_array(Some(MAX_ARRAY_ELEMENTS)).unwrap(),
            ["1".into()]
        );
    }

    #[test]
    fn rejects_too_many_lines_without_an_eager_line_index() {
        let text = "x\n".repeat(MAX_TEXT_LINES + 1);
        let mut reader = Reader::new(&text).unwrap();
        assert!(matches!(
            reader.seek_extension(),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_oversized_legacy_text_input() {
        assert!(matches!(
            validate_input_size(crate::MAX_INFLATED_SAVE_BYTES + 1),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn bounds_shift_jis_output_without_rejecting_larger_input() {
        let input = b"ascii";
        let limit = 5;
        assert!(input.len() > limit / 3);
        assert_eq!(decode_shift_jis(input, limit).unwrap(), "ascii");
        assert!(matches!(
            decode_shift_jis(b"ascii", 4),
            Err(CodecError::Invalid(_))
        ));
        assert!(matches!(
            decode_shift_jis(&[0xa1], 2),
            Err(CodecError::Invalid(_))
        ));
        assert!(matches!(
            decode_shift_jis(&[0x82], 16),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn prefers_utf8_without_bom_and_keeps_shift_jis_fallback() {
        assert_eq!(decode_text(&[0xc2, 0xa1]).unwrap(), "¡");
        assert_eq!(decode_text(&[0x82, 0xa0]).unwrap(), "あ");
        assert_eq!(
            decode_text(&[0xe3, 0x81, 0x82, 0xe3, 0x81, 0x84]).unwrap(),
            "あい"
        );
        assert!(matches!(
            decode_text(&[0xef, 0xbb, 0xbf, 0x82, 0xa0]),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_non_round_trippable_shift_jis_text() {
        for value in ["¥", "‾"] {
            assert!(matches!(
                encode_text(value, false),
                Err(CodecError::Invalid(_))
            ));
        }
    }

    #[test]
    fn limits_aggregate_raw_and_extended_array_values() {
        let mut raw_boundary = Reader::new("1\n__FINISHED\n").unwrap();
        raw_boundary.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        assert_eq!(
            raw_boundary.raw_array(Some(MAX_ARRAY_ELEMENTS)).unwrap(),
            ["1".into()]
        );

        let mut raw = Reader::new("1\n2\n__FINISHED\n").unwrap();
        raw.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        assert!(matches!(
            raw.raw_array(Some(MAX_ARRAY_ELEMENTS)),
            Err(CodecError::Invalid(_))
        ));

        let mut one_dimensional_boundary = Reader::new("1\n__FINISHED\n").unwrap();
        one_dimensional_boundary.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        one_dimensional_boundary
            .extended_array(1, |_, _| Ok(()))
            .unwrap();

        let mut one_dimensional = Reader::new("1\n2\n__FINISHED\n").unwrap();
        one_dimensional.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        assert!(matches!(
            one_dimensional.extended_array(1, |_, _| Ok(())),
            Err(CodecError::Invalid(_))
        ));

        let mut two_dimensional_boundary = Reader::new("1\n__FINISHED\n").unwrap();
        two_dimensional_boundary.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        two_dimensional_boundary
            .extended_array(2, |_, _| Ok(()))
            .unwrap();

        let mut two_dimensional = Reader::new("1,2\n__FINISHED\n").unwrap();
        two_dimensional.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        assert!(matches!(
            two_dimensional.extended_array(2, |_, _| Ok(())),
            Err(CodecError::Invalid(_))
        ));

        let mut three_dimensional_boundary = Reader::new("0{\n1\n}\n__FINISHED\n").unwrap();
        three_dimensional_boundary.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        three_dimensional_boundary
            .extended_array(3, |_, _| Ok(()))
            .unwrap();

        let mut three_dimensional = Reader::new("0{\n1,2\n}\n__FINISHED\n").unwrap();
        three_dimensional.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        assert!(matches!(
            three_dimensional.extended_array(3, |_, _| Ok(())),
            Err(CodecError::Invalid(_))
        ));

        let mut strings = Reader::new("xx\n__FINISHED\n").unwrap();
        strings.string_bytes = crate::MAX_INFLATED_SAVE_BYTES - 1;
        assert!(matches!(
            strings.raw_array(Some(MAX_ARRAY_ELEMENTS)),
            Err(CodecError::Invalid(_))
        ));

        for (rank, text) in [
            (1, "x\n__FINISHED\n"),
            (2, "x\n__FINISHED\n"),
            (3, "0{\nx\n}\n__FINISHED\n"),
        ] {
            let mut reader = Reader::new(text).unwrap();
            reader.string_bytes = crate::MAX_INFLATED_SAVE_BYTES;
            assert!(matches!(
                reader.extended_array(rank, |_, _| unreachable!()),
                Err(CodecError::Invalid(_))
            ));
        }
    }

    #[test]
    fn skips_unknown_extended_arrays_with_budgets() {
        let mut reader = Reader::new("UNKNOWN\n1,2\n__FINISHED\n__EMU_SEPARATOR__\n").unwrap();
        let mut entries = Vec::new();
        read_array_section(
            &mut reader,
            &LegacySaveLayout {
                ignore_case: true,
                fields: vec![],
            },
            &mut entries,
            false,
            false,
            2,
            &mut DecodeBudget::default(),
        )
        .unwrap();
        assert!(entries.is_empty());
        assert_eq!(reader.position, 4);

        let mut limited = Reader::new("UNKNOWN\n1,2\n__FINISHED\n").unwrap();
        limited.elements = MAX_TOTAL_ARRAY_ELEMENTS - 1;
        assert!(matches!(
            limited.skip_extended_array(2),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn preflights_known_extended_array_capacity() {
        for (dimensions, rank, text) in [
            (vec![1], 1, "KNOWN\n1\n__FINISHED\n__EMU_SEPARATOR__\n"),
            (vec![1, 1], 2, "KNOWN\n1\n__FINISHED\n__EMU_SEPARATOR__\n"),
            (
                vec![1, 1, 1],
                3,
                "KNOWN\n0{\n1\n}\n__FINISHED\n__EMU_SEPARATOR__\n",
            ),
        ] {
            let layout = LegacySaveLayout {
                ignore_case: true,
                fields: vec![field("KNOWN", false, false, &dimensions)],
            };
            let mut reader = Reader::new(text).unwrap();
            let mut entries = Vec::new();
            let mut budget = DecodeBudget {
                elements: MAX_TOTAL_ARRAY_ELEMENTS,
                string_bytes: 0,
            };
            assert!(matches!(
                read_array_section(
                    &mut reader,
                    &layout,
                    &mut entries,
                    false,
                    false,
                    rank,
                    &mut budget,
                ),
                Err(CodecError::Invalid(_))
            ));
        }

        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field(
                "KNOWN",
                true,
                false,
                &[MAX_ARRAY_ELEMENTS as u32, 1, 1],
            )],
        };
        let mut reader = Reader::new("KNOWN\n__FINISHED\n__EMU_SEPARATOR__\n").unwrap();
        let mut entries = Vec::new();
        read_array_section(
            &mut reader,
            &layout,
            &mut entries,
            false,
            true,
            3,
            &mut DecodeBudget::default(),
        )
        .unwrap();
        assert!(matches!(
            entries.first().map(|entry| &entry.value),
            Some(SavePayload::SparseStringArray { dimensions, values, .. })
                if dimensions == &vec![MAX_ARRAY_ELEMENTS as u32, 1, 1] && values.is_empty()
        ));
    }

    #[test]
    fn streams_known_extended_arrays_into_the_output() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field("KNOWN", false, false, &[2, 2])],
        };
        let mut reader = Reader::new("KNOWN\n1,2\n__FINISHED\n__EMU_SEPARATOR__\n").unwrap();
        let mut entries = Vec::new();
        read_array_section(
            &mut reader,
            &layout,
            &mut entries,
            false,
            false,
            2,
            &mut DecodeBudget::default(),
        )
        .unwrap();
        assert_eq!(
            entries[0].value,
            SavePayload::LegacyIntArray {
                dimensions: vec![2, 2],
                rows: vec![brera_vm::LegacyIntRow {
                    coordinates: vec![0],
                    values: vec![1, 2]
                }],
            }
        );
    }

    #[test]
    fn rejects_payloads_that_do_not_match_legacy_layouts() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("CUSTOM", false, false, &[2, 2]),
                field("SCALAR", false, false, &[]),
                field("CUSTOM_STRING", true, false, &[]),
            ],
        };
        for entry in [
            int_array("CUSTOM", &[1, 4], &[1, 2, 3, 4]),
            scalar_string("SCALAR", "1"),
            scalar_string("CUSTOM_STRING", "value"),
        ] {
            let document = brera_vm::SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: Vec::new(),
                variables: vec![entry],
                user_character_variables: Vec::new(),
            };
            assert_invalid(encode_global(&document, &layout, true));
        }
        assert!(!valid_array_length(
            &[(MAX_ARRAY_ELEMENTS + 1) as u32],
            MAX_ARRAY_ELEMENTS + 1
        ));
        assert!(!valid_array_length(&[0], 0));
        assert!(valid_array_length(&[1], 1));
        assert!(!valid_array_length(&[u32::MAX, u32::MAX], 0));

        let day = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![int_array("DAY", &[1], &[1])],
            user_character_variables: Vec::new(),
        };
        assert_invalid(encode_game(
            &day,
            &LegacySaveLayout {
                ignore_case: true,
                fields: vec![],
            },
            true,
        ));
        assert_invalid(encode_global(
            &day,
            &LegacySaveLayout {
                ignore_case: true,
                fields: vec![field("DAY", false, false, &[1])],
            },
            true,
        ));
        let scalar_array = brera_vm::SaveDocument {
            legacy_text: false,
            variables: vec![int_array("DAY", &[], &[1])],
            ..day.clone()
        };
        assert_invalid(encode_game(
            &scalar_array,
            &LegacySaveLayout {
                ignore_case: true,
                fields: vec![field("DAY", false, false, &[])],
            },
            true,
        ));

        let mut elements = MAX_TOTAL_ARRAY_ELEMENTS;
        assert!(!reserve_array_elements(&mut elements, 1));
        let mut string_bytes = crate::MAX_INFLATED_SAVE_BYTES;
        assert!(reserve_string_bytes(&mut string_bytes, &"x".into()).is_err());
        assert!(validate_output_size(crate::MAX_INFLATED_SAVE_BYTES).is_ok());
        assert!(validate_output_size(crate::MAX_INFLATED_SAVE_BYTES + 1).is_err());
    }

    #[test]
    fn decodes_utf8_emuera_1808_game_save() {
        let mut lines = vec![
            "77".into(),
            "1234".into(),
            "slot".into(),
            "1".into(),
            "Subject".into(),
            "Subject".into(),
            "0".into(),
            "1".into(),
        ];
        for (index, _) in CHARACTER_INT_ARRAYS.iter().enumerate() {
            array(&mut lines, if index == 0 { &["10", "20"] } else { &[] });
        }
        for (index, _) in VARIABLE_INT_ARRAYS.iter().enumerate() {
            array(&mut lines, if index == 0 { &["3"] } else { &[] });
        }
        array(&mut lines, &["memo"]);
        lines.push("__EMUERA_1808_STRAT__".into());
        for _ in 0..6 + 14 {
            lines.push("__EMU_SEPARATOR__".into());
        }
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("NAME", true, true, &[]),
                field("CALLNAME", true, true, &[]),
                field("NO", false, true, &[]),
                field("BASE", false, true, &[3]),
                field("DAY", false, false, &[2]),
                field("SAVESTR", true, false, &[2]),
            ],
        };
        let data = format!("\u{feff}{}\r\n", lines.join("\r\n"));
        let document = decode_game(data.as_bytes(), &layout).unwrap();
        assert_eq!(document.code, 77);
        assert_eq!(document.description, "slot");
        assert_eq!(document.characters.len(), 1);
        assert!(document.characters[0].iter().any(|entry| {
            entry.key == "BASE"
                && entry.value
                    == SavePayload::IntArray {
                        dimensions: vec![3],
                        values: vec![10, 20, 0],
                    }
        }));
        assert!(document.variables.iter().any(|entry| {
            entry.key == "DAY"
                && entry.value
                    == SavePayload::IntArray {
                        dimensions: vec![2],
                        values: vec![3, 0],
                    }
        }));
    }

    #[test]
    fn decodes_shift_jis_emuera_1808_global_save() {
        let mut lines = vec!["77".into(), "1234".into()];
        array(&mut lines, &["9"]);
        array(&mut lines, &["共有"]);
        lines.push("__EMUERA_1808_STRAT__".into());
        for _ in 0..6 {
            lines.push("__EMU_SEPARATOR__".into());
        }
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("GLOBAL", false, false, &[2]),
                field("GLOBALS", true, false, &[2]),
            ],
        };
        let text = format!("{}\r\n", lines.join("\r\n"));
        let (data, _, malformed) = encoding_rs::SHIFT_JIS.encode(&text);
        assert!(!malformed);
        let document = decode_global(&data, &layout).unwrap();
        assert!(document.variables.iter().any(|entry| {
            entry.key == "GLOBAL"
                && entry.value
                    == SavePayload::IntArray {
                        dimensions: vec![2],
                        values: vec![9, 0],
                    }
        }));
        assert!(document.variables.iter().any(|entry| {
            entry.key == "GLOBALS"
                && entry.value
                    == SavePayload::StringArray {
                        dimensions: vec![2],
                        values: vec!["共有".into(), String::new().into()],
                    }
        }));
    }

    #[test]
    fn decodes_eramaker_only_game_save_without_extension_marker() {
        let mut lines = vec![
            "77".into(),
            "1234".into(),
            "old slot".into(),
            "1".into(),
            "Subject".into(),
            "Subject".into(),
            "0".into(),
            "1".into(),
        ];
        for (index, _) in CHARACTER_INT_ARRAYS.iter().enumerate() {
            array(&mut lines, if index == 0 { &["10"] } else { &[] });
        }
        for (index, _) in VARIABLE_INT_ARRAYS.iter().enumerate() {
            array(&mut lines, if index == 0 { &["3"] } else { &[] });
        }
        array(&mut lines, &["memo"]);
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("NAME", true, true, &[]),
                field("BASE", false, true, &[2]),
                field("DAY", false, false, &[2]),
                field("SAVESTR", true, false, &[2]),
            ],
        };

        let document = decode_game(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout)
            .expect("eramaker-only saves are valid legacy saves");
        assert_eq!(document.description, "old slot");
        assert!(document.characters[0].iter().any(|entry| {
            entry.key == "BASE"
                && entry.value
                    == SavePayload::IntArray {
                        dimensions: vec![2],
                        values: vec![10, 0],
                    }
        }));
    }

    #[test]
    fn truncates_legacy_base_arrays_to_current_dimensions() {
        let mut lines = vec!["77".into(), "1234".into(), "old slot".into(), "0".into()];
        for (index, _) in VARIABLE_INT_ARRAYS.iter().enumerate() {
            array(&mut lines, if index == 0 { &["3", "4"] } else { &[] });
        }
        array(&mut lines, &["old", "new"]);
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("DAY", false, false, &[1]),
                field("SAVESTR", true, false, &[1]),
            ],
        };

        let document = decode_game(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout)
            .expect("oversized legacy arrays are truncated like Emuera");
        assert!(document.variables.iter().any(|entry| {
            entry.key == "DAY"
                && entry.value
                    == SavePayload::IntArray {
                        dimensions: vec![1],
                        values: vec![3],
                    }
        }));
        assert!(document.variables.iter().any(|entry| {
            entry.key == "SAVESTR"
                && entry.value
                    == SavePayload::StringArray {
                        dimensions: vec![1],
                        values: vec!["old".into()],
                    }
        }));
    }

    #[test]
    fn rejects_trailing_data_after_eramaker_only_game_save() {
        let mut lines = vec!["77".into(), "1234".into(), "old slot".into(), "0".into()];
        for _ in CHARACTER_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        for _ in VARIABLE_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        array(&mut lines, &[]);
        lines.push("trailing".into());
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![],
        };

        assert!(decode_game(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout).is_err());
    }

    #[test]
    fn decodes_pre_1803_extended_game_save() {
        let mut lines = vec![
            "77".into(),
            "1234".into(),
            "old extension".into(),
            "1".into(),
            "Subject".into(),
            "Subject".into(),
            "0".into(),
            "1".into(),
        ];
        for _ in CHARACTER_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        for _ in VARIABLE_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        array(&mut lines, &[]);
        lines.extend([
            "__EMUERA_1729_STRAT__".into(),
            "NICKNAME:Alias".into(),
            "__EMU_SEPARATOR__".into(),
            "__EMU_SEPARATOR__".into(),
            "__EMU_SEPARATOR__".into(),
            "__EMU_SEPARATOR__".into(),
        ]);
        for _ in 0..8 {
            lines.push("__EMU_SEPARATOR__".into());
        }
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field("NICKNAME", true, true, &[])],
        };

        let document = decode_game(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout)
            .expect("pre-1803 extensions use four character sections");
        assert!(document.characters[0].iter().any(|entry| {
            entry.key == "NICKNAME" && entry.value == SavePayload::String("Alias".into())
        }));
    }

    #[test]
    fn keeps_first_duplicate_extended_game_fields() {
        let mut lines = vec!["77".into(), "1234".into(), "slot".into(), "0".into()];
        for _ in CHARACTER_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        for _ in VARIABLE_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        array(&mut lines, &[]);
        lines.push(START_1808.into());
        lines.extend([
            "CUSTOM_STRING:first".into(),
            "CUSTOM_STRING:second".into(),
            SEPARATOR.into(),
            "CUSTOM_INT:1".into(),
            "CUSTOM_INT:2".into(),
            SEPARATOR.into(),
            "CUSTOM_STRING_ARRAY".into(),
            "first".into(),
            "__FINISHED".into(),
            "CUSTOM_STRING_ARRAY".into(),
            "second".into(),
            "__FINISHED".into(),
            SEPARATOR.into(),
            "CUSTOM_INT_ARRAY".into(),
            "1".into(),
            "__FINISHED".into(),
            "CUSTOM_INT_ARRAY".into(),
            "2".into(),
            "__FINISHED".into(),
            SEPARATOR.into(),
        ]);
        lines.extend((0..10).map(|_| SEPARATOR.into()));
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("CUSTOM_STRING", true, false, &[]),
                field("CUSTOM_INT", false, false, &[]),
                field("CUSTOM_STRING_ARRAY", true, false, &[1]),
                field("CUSTOM_INT_ARRAY", false, false, &[1]),
            ],
        };

        let document = decode_game(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout)
            .expect("duplicate extended fields are valid legacy saves");
        assert!(document.variables.iter().any(|entry| {
            entry.key == "CUSTOM_STRING" && entry.value == SavePayload::String("first".into())
        }));
        assert!(
            document
                .variables
                .iter()
                .any(|entry| { entry.key == "CUSTOM_INT" && entry.value == SavePayload::Int(1) })
        );
        assert!(document.variables.iter().any(|entry| {
            entry.key == "CUSTOM_STRING_ARRAY"
                && entry.value
                    == SavePayload::StringArray {
                        dimensions: vec![1],
                        values: vec!["first".into()],
                    }
        }));
        assert!(document.variables.iter().any(|entry| {
            entry.key == "CUSTOM_INT_ARRAY"
                && entry.value
                    == SavePayload::IntArray {
                        dimensions: vec![1],
                        values: vec![1],
                    }
        }));
    }

    #[test]
    fn gates_legacy_extended_sections_by_marker_version() {
        for (marker, sections) in [(START_1700, 4_usize), (START_1708, 6)] {
            let mut game = vec!["77".into(), "1234".into(), "slot".into(), "0".into()];
            for _ in CHARACTER_INT_ARRAYS {
                array(&mut game, &[]);
            }
            for _ in VARIABLE_INT_ARRAYS {
                array(&mut game, &[]);
            }
            array(&mut game, &[]);
            game.push(marker.into());
            game.extend((0..sections).map(|_| SEPARATOR.into()));
            decode_game(
                format!("{}\r\n", game.join("\r\n")).as_bytes(),
                &LegacySaveLayout {
                    ignore_case: true,
                    fields: vec![],
                },
            )
            .expect("old game extensions omit newer array sections");

            let mut global = vec!["77".into(), "1234".into()];
            array(&mut global, &[]);
            array(&mut global, &[]);
            global.push(marker.into());
            global.extend((0..sections.saturating_sub(2)).map(|_| SEPARATOR.into()));
            decode_global(
                format!("{}\r\n", global.join("\r\n")).as_bytes(),
                &LegacySaveLayout {
                    ignore_case: true,
                    fields: vec![],
                },
            )
            .expect("old global extensions omit newer array sections");
        }
    }

    #[test]
    fn truncates_legacy_extended_arrays_to_current_dimensions() {
        let mut lines = vec!["77".into(), "1234".into(), "slot".into(), "0".into()];
        for _ in CHARACTER_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        for _ in VARIABLE_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        array(&mut lines, &[]);
        lines.push(START_1808.into());
        lines.extend((0..8).map(|_| SEPARATOR.into()));
        lines.push(SEPARATOR.into());
        lines.push("CUSTOM".into());
        array(&mut lines, &["10", "20"]);
        lines.push(SEPARATOR.into());
        lines.push(SEPARATOR.into());
        lines.push("CUSTOM2".into());
        lines.extend(["30,40".into(), "50,60".into(), "__FINISHED".into()]);
        lines.push(SEPARATOR.into());
        lines.extend((0..2).map(|_| SEPARATOR.into()));
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("CUSTOM", false, false, &[1]),
                field("CUSTOM2", false, false, &[1, 1]),
            ],
        };

        let document = decode_game(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout)
            .expect("oversized extended arrays are truncated like Emuera");
        assert!(document.variables.iter().any(|entry| {
            entry.key == "CUSTOM"
                && entry.value
                    == SavePayload::IntArray {
                        dimensions: vec![1],
                        values: vec![10],
                    }
        }));
        assert!(document.variables.iter().any(|entry| {
            entry.key == "CUSTOM2"
                && entry.value
                    == SavePayload::LegacyIntArray {
                        dimensions: vec![1, 1],
                        rows: vec![brera_vm::LegacyIntRow {
                            coordinates: vec![0],
                            values: vec![30],
                        }],
                    }
        }));
    }

    #[test]
    fn drops_legacy_game_save_metadata_from_the_document() {
        let mut lines = vec!["77".into(), "1234".into(), "slot".into(), "0".into()];
        for _ in CHARACTER_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        for _ in VARIABLE_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        array(&mut lines, &[]);
        lines.push(START_1729.into());
        lines.push("SAVEDATA_TEXT:legacy summary".into());
        lines.push(SEPARATOR.into());
        for _ in 0..7 {
            lines.push(SEPARATOR.into());
        }

        let document = decode_game(
            format!("{}\r\n", lines.join("\r\n")).as_bytes(),
            &LegacySaveLayout {
                ignore_case: true,
                fields: vec![field("SAVEDATA_TEXT", true, false, &[])],
            },
        )
        .expect("legacy save metadata is compatibility-only");
        assert!(
            document
                .variables
                .iter()
                .all(|entry| !entry.key.eq_ignore_ascii_case("SAVEDATA_TEXT"))
        );
        assert_eq!(document.description, "slot");
    }

    #[test]
    fn rejects_duplicate_or_mistyped_legacy_game_metadata() {
        let base = || {
            let mut lines = vec!["77".into(), "1234".into(), "slot".into(), "0".into()];
            for _ in CHARACTER_INT_ARRAYS {
                array(&mut lines, &[]);
            }
            for _ in VARIABLE_INT_ARRAYS {
                array(&mut lines, &[]);
            }
            array(&mut lines, &[]);
            lines.push(START_1729.into());
            lines
        };

        let mut duplicate = base();
        duplicate.extend([
            "SAVEDATA_TEXT:first".into(),
            "SAVEDATA_TEXT:second".into(),
            SEPARATOR.into(),
        ]);
        for _ in 0..7 {
            duplicate.push(SEPARATOR.into());
        }
        assert!(matches!(
            decode_game(
                format!("{}\r\n", duplicate.join("\r\n")).as_bytes(),
                &LegacySaveLayout { ignore_case: true, fields: vec![] },
            ),
            Err(CodecError::Invalid(message)) if message.contains("duplicate SAVEDATA_TEXT")
        ));

        let mut wrong_type = base();
        wrong_type.push(SEPARATOR.into());
        wrong_type.push("SAVEDATA_TEXT:42".into());
        wrong_type.push(SEPARATOR.into());
        for _ in 0..6 {
            wrong_type.push(SEPARATOR.into());
        }
        assert!(matches!(
            decode_game(
                format!("{}\r\n", wrong_type.join("\r\n")).as_bytes(),
                &LegacySaveLayout { ignore_case: true,
                    fields: vec![field("SAVEDATA_TEXT", false, false, &[])],
                },
            ),
            Err(CodecError::Invalid(message)) if message.contains("SAVEDATA_TEXT")
        ));
    }

    #[test]
    fn legacy_game_save_preserves_empty_and_unicode_descriptions() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![],
        };
        for description in ["", "セーブ😀"] {
            let document = brera_vm::SaveDocument {
                legacy_text: true,
                code: 77,
                version: 1234,
                description: description.into(),
                characters: Vec::new(),
                variables: Vec::new(),
                user_character_variables: Vec::new(),
            };
            let bytes = encode_game(&document, &layout, true).unwrap();
            assert_eq!(decode_game(&bytes, &layout).unwrap(), document);
        }
    }

    #[test]
    fn generic_extended_array_reader_keeps_savedata_text_as_unknown_data() {
        let mut reader =
            Reader::new("SAVEDATA_TEXT\nsummary\n__FINISHED\n__EMU_SEPARATOR__\n").unwrap();
        read_array_section(
            &mut reader,
            &LegacySaveLayout {
                ignore_case: true,
                fields: vec![],
            },
            &mut Vec::new(),
            false,
            true,
            1,
            &mut DecodeBudget::default(),
        )
        .unwrap();
    }

    #[test]
    fn decodes_eramaker_only_global_save_without_extension_marker() {
        let mut lines = vec!["77".into(), "1234".into()];
        array(&mut lines, &["9"]);
        array(&mut lines, &["shared"]);
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("GLOBAL", false, false, &[2]),
                field("GLOBALS", true, false, &[2]),
            ],
        };

        let document = decode_global(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout)
            .expect("eramaker-only global saves are valid legacy saves");
        assert!(document.variables.iter().any(|entry| {
            entry.key == "GLOBAL"
                && entry.value
                    == SavePayload::IntArray {
                        dimensions: vec![2],
                        values: vec![9, 0],
                    }
        }));
    }

    #[test]
    fn rejects_trailing_data_after_eramaker_only_global_save() {
        let mut lines = vec!["77".into(), "1234".into()];
        array(&mut lines, &[]);
        array(&mut lines, &[]);
        lines.push("trailing".into());
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![],
        };

        assert!(decode_global(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout).is_err());
    }

    #[test]
    fn rejects_zero_array_dimensions_in_legacy_game_saves() {
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![int_array("DAY", &[0], &[])],
            user_character_variables: Vec::new(),
        };
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field("DAY", false, false, &[0])],
        };
        assert_invalid(encode_game(&document, &layout, true));

        let mut lines = vec!["1".into(), "1".into(), String::new(), "0".into()];
        for _ in CHARACTER_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        for _ in VARIABLE_INT_ARRAYS {
            array(&mut lines, &[]);
        }
        array(&mut lines, &[]);
        assert!(matches!(
            decode_game(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_zero_array_dimensions_in_legacy_global_saves() {
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![int_array("GLOBAL", &[0], &[])],
            user_character_variables: Vec::new(),
        };
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field("GLOBAL", false, false, &[0])],
        };
        assert_invalid(encode_global(&document, &layout, true));

        let mut lines = vec!["1".into(), "1".into()];
        array(&mut lines, &[]);
        array(&mut lines, &[]);
        assert!(matches!(
            decode_global(format!("{}\r\n", lines.join("\r\n")).as_bytes(), &layout),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn encodes_utf8_game_save_in_emuera_1808_layout() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("NAME", true, true, &[]),
                field("NO", false, true, &[]),
                field("BASE", false, true, &[3]),
                field("NICKNAME", true, true, &[]),
                field("DAY", false, false, &[2]),
                field("SAVESTR", true, false, &[2]),
                field("RANDDATA", false, false, &[2]),
                field("CUSTOM", false, false, &[2]),
                field("CUSTOM2", false, false, &[2, 2]),
            ],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: true,
            code: 77,
            version: 1234,
            description: "slot".into(),
            characters: vec![vec![
                scalar_string("NAME", "Subject"),
                scalar_int("NO", 1),
                int_array("BASE", &[3], &[10, 0, 20]),
                scalar_string("NICKNAME", "Alias"),
            ]],
            variables: vec![
                int_array("DAY", &[2], &[3, 0]),
                string_array("SAVESTR", &[2], &["memo", ""]),
                int_array("RANDDATA", &[2], &[4, 0]),
                int_array("CUSTOM", &[2], &[5, 0]),
                int_array("CUSTOM2", &[2, 2], &[0, 0, 3, 0]),
            ],
            user_character_variables: Vec::new(),
        };
        let bytes = encode_game(&document, &layout, true).unwrap();
        assert!(bytes.starts_with(&[0xef, 0xbb, 0xbf]));
        let decoded = decode_game(&bytes, &layout).unwrap();
        let mut expected = document.clone();
        expected.variables[4].value = SavePayload::LegacyIntArray {
            dimensions: vec![2, 2],
            rows: vec![
                brera_vm::LegacyIntRow {
                    coordinates: vec![0],
                    values: vec![0, 0],
                },
                brera_vm::LegacyIntRow {
                    coordinates: vec![1],
                    values: vec![3, 0],
                },
            ],
        };
        assert_eq!(decoded, expected);
        assert_eq!(encode_game(&decoded, &layout, true).unwrap(), bytes);
    }

    #[test]
    fn legacy_dense_and_sparse_writers_match_for_supported_arrays() {
        for dimensions in [vec![3], vec![2, 3], vec![2, 2, 2]] {
            let length = brera_vm::save_array_length(&dimensions).unwrap();
            let mut dense = vec![0_i64; length];
            dense[1] = 7;
            dense[length - 1] = -2;
            let sparse = vec![(1, 7), ((length - 1) as u32, -2)];
            let mut dense_writer = Writer::default();
            dense_writer
                .extended_int_array("A", &dimensions, &dense)
                .unwrap();
            let mut sparse_writer = Writer::default();
            sparse_writer
                .extended_sparse_int_array("A", &dimensions, 0, &[], &sparse)
                .unwrap();
            assert_eq!(
                dense_writer.finish().unwrap(),
                sparse_writer.finish().unwrap()
            );

            dense.fill(7);
            dense[1] = -2;
            let sparse = vec![(1, -2)];
            let mut dense_writer = Writer::default();
            dense_writer
                .extended_int_array("A", &dimensions, &dense)
                .unwrap();
            let mut sparse_writer = Writer::default();
            sparse_writer
                .extended_sparse_int_array("A", &dimensions, 7, &[], &sparse)
                .unwrap();
            assert_eq!(
                dense_writer.finish().unwrap(),
                sparse_writer.finish().unwrap()
            );
        }

        let dense = vec![
            EraString::from("base"),
            EraString::from("actual"),
            EraString::from("base"),
        ];
        let sparse = vec![(1, EraString::from("actual"))];
        let mut dense_writer = Writer::default();
        dense_writer.string_array(&dense).unwrap();
        let mut sparse_writer = Writer::default();
        sparse_writer
            .string_sparse_array(&[3], &EraString::from("base"), &[], &sparse)
            .unwrap();
        assert_eq!(
            dense_writer.finish().unwrap(),
            sparse_writer.finish().unwrap()
        );
    }

    #[test]
    fn rejects_line_breaks_in_all_game_string_paths() {
        let bad = "first\r\nsecond";
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("NICKNAME", true, true, &[]),
                field("CUSTOM", true, false, &[1]),
            ],
        };
        let documents = [
            brera_vm::SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: bad.into(),
                characters: vec![],
                variables: vec![],
                user_character_variables: Vec::new(),
            },
            brera_vm::SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: vec![vec![scalar_string("NAME", bad)]],
                variables: vec![],
                user_character_variables: Vec::new(),
            },
            brera_vm::SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: vec![],
                variables: vec![string_array("SAVESTR", &[1], &[bad])],
                user_character_variables: Vec::new(),
            },
            brera_vm::SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: vec![vec![scalar_string("NICKNAME", bad)]],
                variables: vec![],
                user_character_variables: Vec::new(),
            },
            brera_vm::SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: vec![],
                variables: vec![string_array("CUSTOM", &[1], &[bad])],
                user_character_variables: Vec::new(),
            },
        ];
        for document in documents {
            assert_invalid(encode_game(&document, &layout, true));
        }
    }

    #[test]
    fn rejects_line_breaks_in_global_string_paths() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field("CUSTOM", true, false, &[1])],
        };
        for entry in [
            string_array("GLOBALS", &[1], &["first\nsecond"]),
            string_array("CUSTOM", &[1], &["first\rsecond"]),
        ] {
            let document = brera_vm::SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: vec![],
                variables: vec![entry],
                user_character_variables: Vec::new(),
            };
            assert_invalid(encode_global(&document, &layout, true));
        }
    }

    #[test]
    fn rejects_shift_jis_data_loss() {
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: "😀".into(),
            characters: vec![],
            variables: vec![],
            user_character_variables: Vec::new(),
        };
        assert_invalid(encode_game(
            &document,
            &LegacySaveLayout {
                ignore_case: true,
                fields: vec![],
            },
            false,
        ));
    }

    #[test]
    fn rejects_distinct_names_that_resolve_to_one_legacy_field() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("GLOBAL", false, false, &[1]),
                field("GLOBALS", true, false, &[1]),
            ],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![
                int_array("GLOBAL", &[1], &[1]),
                int_array("global", &[1], &[2]),
                string_array("GLOBALS", &[1], &[""]),
            ],
            user_character_variables: Vec::new(),
        };
        assert_invalid(encode_global(&document, &layout, true));
    }

    #[test]
    fn legacy_global_saves_preserve_case_distinct_fields() {
        let layout = LegacySaveLayout {
            ignore_case: false,
            fields: vec![
                field("GLOBAL", false, false, &[1]),
                field("global", false, false, &[1]),
            ],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![
                int_array("GLOBAL", &[1], &[3]),
                int_array("global", &[1], &[8]),
            ],
            user_character_variables: Vec::new(),
        };

        let decoded =
            decode_global(&encode_global(&document, &layout, true).unwrap(), &layout).unwrap();
        assert_eq!(decoded.variables.len(), 2);
        assert_eq!(decoded.variables[0].key, "GLOBAL");
        assert_eq!(decoded.variables[1].key, "global");
        assert!(
            matches!(&decoded.variables[0].value, SavePayload::IntArray { values, .. } if values == &[3])
        );
        assert!(
            matches!(&decoded.variables[1].value, SavePayload::IntArray { values, .. } if values == &[8])
        );
    }

    #[test]
    fn case_sensitive_legacy_layout_rejects_casefolded_builtin_aliases() {
        let layout = LegacySaveLayout {
            ignore_case: false,
            fields: vec![field("CFLAG", false, true, &[1])],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: vec![vec![int_array("cflag", &[1], &[8])]],
            variables: Vec::new(),
            user_character_variables: vec!["cflag".into()],
        };

        assert_invalid(encode_game(&document, &layout, true));
    }

    #[test]
    fn rejects_trailing_data_after_recognized_extension() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("GLOBAL", false, false, &[1]),
                field("GLOBALS", true, false, &[1]),
            ],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![
                int_array("GLOBAL", &[1], &[1]),
                string_array("GLOBALS", &[1], &[""]),
            ],
            user_character_variables: Vec::new(),
        };
        let mut bytes = encode_global(&document, &layout, true).unwrap();
        bytes.extend_from_slice(b"trailing\r\n");
        assert!(matches!(
            decode_global(&bytes, &layout),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn truncates_known_extended_cells_outside_layout() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![field("KNOWN", false, false, &[1])],
        };
        let mut reader = Reader::new("KNOWN\n1\n2\n__FINISHED\n__EMU_SEPARATOR__\n").unwrap();
        let mut entries = Vec::new();
        read_array_section(
            &mut reader,
            &layout,
            &mut entries,
            false,
            false,
            1,
            &mut DecodeBudget::default(),
        )
        .unwrap();
        reader.finish().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(matches!(
            &entries[0].value,
            SavePayload::IntArray { dimensions, values }
                if dimensions == &[1] && values == &[1]
        ));
    }

    #[test]
    fn rejects_global_descriptions_that_cannot_be_represented() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("GLOBAL", false, false, &[1]),
                field("GLOBALS", true, false, &[1]),
            ],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: "lost".into(),
            characters: Vec::new(),
            variables: vec![
                int_array("GLOBAL", &[1], &[0]),
                string_array("GLOBALS", &[1], &[""]),
            ],
            user_character_variables: Vec::new(),
        };
        assert_invalid(encode_global(&document, &layout, true));
    }

    #[test]
    fn encodes_shift_jis_global_save() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("GLOBAL", false, false, &[2]),
                field("GLOBALS", true, false, &[2]),
                field("CUSTOM", true, false, &[2]),
            ],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: true,
            code: 77,
            version: 1234,
            description: String::new(),
            characters: vec![],
            variables: vec![
                int_array("GLOBAL", &[2], &[9, 0]),
                string_array("GLOBALS", &[2], &["共有", ""]),
                string_array("CUSTOM", &[2], &["文字", ""]),
            ],
            user_character_variables: Vec::new(),
        };
        let bytes = encode_global(&document, &layout, false).unwrap();
        assert!(!bytes.starts_with(&[0xef, 0xbb, 0xbf]));
        let decoded = decode_global(&bytes, &layout).unwrap();
        assert_eq!(decoded, document);
        assert_eq!(encode_global(&decoded, &layout, false).unwrap(), bytes);
    }

    #[test]
    fn legacy_global_decode_retains_saved_array_extent() {
        let old_layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("GLOBAL", false, false, &[1000]),
                field("GLOBALS", true, false, &[100]),
                field("CURRENT", false, false, &[1]),
            ],
        };
        let current_layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                field("GLOBAL", false, false, &[1000]),
                field("GLOBALS", true, false, &[100]),
                field("CURRENT", false, false, &[2]),
            ],
        };
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 0,
            version: 0,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![
                int_array("GLOBAL", &[1000], &vec![0; 1000]),
                string_array("GLOBALS", &[100], &vec![""; 100]),
                int_array("CURRENT", &[1], &[42]),
            ],
            user_character_variables: Vec::new(),
        };
        let bytes = encode_global(&document, &old_layout, true).unwrap();
        let decoded = decode_global(&bytes, &current_layout).unwrap();
        assert!(matches!(
            decoded
                .variables
                .iter()
                .find(|entry| entry.key == "CURRENT")
                .map(|entry| &entry.value),
            Some(SavePayload::IntArray { dimensions, values })
                if dimensions == &[1] && values == &[42]
        ));
        assert!(encode_global(&decoded, &current_layout, true).is_ok());
    }

    #[test]
    fn omits_binary_only_extended_state_from_text_saves() {
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: String::new(),
            characters: vec![],
            variables: vec![
                brera_vm::SaveEntry {
                    key: "MAP".into(),
                    value: SavePayload::Map(vec![("key".into(), "value".into())]),
                },
                brera_vm::SaveEntry {
                    key: "XML".into(),
                    value: SavePayload::Xml("<root/>".into()),
                },
                brera_vm::SaveEntry {
                    key: "TABLE".into(),
                    value: SavePayload::DataTable {
                        schema: "<schema/>".into(),
                        data: "<data/>".into(),
                    },
                },
            ],
            user_character_variables: Vec::new(),
        };
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![],
        };
        let bytes = encode_game(&document, &layout, true).unwrap();
        assert!(decode_game(&bytes, &layout).unwrap().variables.is_empty());
    }

    fn field(name: &str, string: bool, character: bool, dimensions: &[u32]) -> LegacySaveField {
        LegacySaveField {
            name: name.into(),
            string,
            character,
            dimensions: dimensions.to_vec(),
        }
    }

    fn scalar_int(name: &str, value: i64) -> brera_vm::SaveEntry {
        brera_vm::SaveEntry {
            key: name.into(),
            value: SavePayload::Int(value),
        }
    }

    fn scalar_string(name: &str, value: &str) -> brera_vm::SaveEntry {
        brera_vm::SaveEntry {
            key: name.into(),
            value: SavePayload::String(value.into()),
        }
    }

    fn assert_invalid(result: Result<Vec<u8>, CodecError>) {
        assert!(matches!(result, Err(CodecError::Invalid(_))));
    }

    fn int_array(name: &str, dimensions: &[u32], values: &[i64]) -> brera_vm::SaveEntry {
        brera_vm::SaveEntry {
            key: name.into(),
            value: SavePayload::IntArray {
                dimensions: dimensions.to_vec(),
                values: values.to_vec(),
            },
        }
    }

    fn string_array(name: &str, dimensions: &[u32], values: &[&str]) -> brera_vm::SaveEntry {
        brera_vm::SaveEntry {
            key: name.into(),
            value: SavePayload::StringArray {
                dimensions: dimensions.to_vec(),
                values: values.iter().map(|value| (*value).into()).collect(),
            },
        }
    }
}
