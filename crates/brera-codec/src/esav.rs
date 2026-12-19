use std::{
    collections::HashSet,
    io::{Read, Write},
};

use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};

use crate::{CodecError, MAX_COMPRESSED_SAVE_BYTES, MAX_INFLATED_SAVE_BYTES};
use brera_core::EraString;
use brera_vm::{MAX_SAVE_ARRAY_STORED_VALUES, MAX_SAVE_ARRAY_TOTAL_ELEMENTS};

const HEADER: u64 = 0x0a1a_0a0d_4152_4589;
const ZIP_HEADER: u64 = 0x0a50_495a_4152_4589;
const VERSION: u32 = 1808;
const HEADER_SIZE: usize = 16;

const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;
const MAX_CHARACTERS: usize = brera_vm::MAX_CHARACTERS;
const MAX_ENTRIES: usize = 100_000;
const MAX_TOTAL_ENTRIES: usize = 1_000_000;
const MAX_MAP_ENTRIES: usize = 100_000;
const MAX_TOTAL_MAP_ENTRIES: usize = 1_000_000;
const MAX_ARRAY_ELEMENTS: usize = brera_vm::MAX_SAVE_ARRAY_ELEMENTS;
const MAX_ARRAY_ALLOCATION_BYTES: usize = brera_vm::MAX_SAVE_ARRAY_ALLOCATION_BYTES;

const BYTE: u8 = 0xcf;
const INT16: u8 = 0xd0;
const INT32: u8 = 0xd1;
const INT64: u8 = 0xd2;
const STRING: u8 = 0xd8;
const EOA1: u8 = 0xe0;
const EOA2: u8 = 0xe1;
const ZERO: u8 = 0xf0;
const ZERO_A1: u8 = 0xf1;
const ZERO_A2: u8 = 0xf2;
const EOD: u8 = 0xff;

pub const SLOT: u8 = 0;
pub const GLOBAL: u8 = 1;
pub const VAR: u8 = 2;
pub const CHAR_VAR: u8 = 3;

const INT_VALUE: u8 = 0x00;
const INT_ARRAY: u8 = 0x01;
const INT_ARRAY_2D: u8 = 0x02;
const INT_ARRAY_3D: u8 = 0x03;
const STR_VALUE: u8 = 0x10;
const STR_ARRAY: u8 = 0x11;
const STR_ARRAY_2D: u8 = 0x12;
const STR_ARRAY_3D: u8 = 0x13;
const MAP: u8 = 0x20;
const XML: u8 = 0x21;
const DATA_TABLE: u8 = 0x22;
const SEPARATOR: u8 = 0xfd;
const EOC: u8 = 0xfe;
const EOF: u8 = 0xff;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Payload {
    Int(i64),
    IntArray {
        dimensions: Vec<u32>,
        values: Vec<i64>,
    },
    SparseIntArray {
        dimensions: Vec<u32>,
        default: i64,
        values: Vec<(u32, i64)>,
    },
    SparseIntArrayRange {
        dimensions: Vec<u32>,
        #[serde(rename = "defaultRanges")]
        default_ranges: Vec<brera_vm::SparseIntDefaultRange>,
        #[serde(rename = "default")]
        outside_default: i64,
        values: Vec<(u32, i64)>,
    },
    String(String),
    StringArray {
        dimensions: Vec<u32>,
        values: Vec<String>,
    },
    SparseStringArray {
        dimensions: Vec<u32>,
        default: String,
        values: Vec<(u32, String)>,
    },
    SparseStringArrayRange {
        dimensions: Vec<u32>,
        #[serde(rename = "defaultRanges")]
        default_ranges: Vec<brera_vm::SparseStringDefaultRange>,
        #[serde(rename = "default")]
        outside_default: String,
        values: Vec<(u32, String)>,
    },
    Map(Vec<(EraString, EraString)>),
    Xml(String),
    DataTable {
        schema: String,
        data: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub key: String,
    pub value: Payload,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    #[serde(default, skip_serializing_if = "is_false")]
    pub legacy_text: bool,
    pub file_type: u8,
    pub code: i64,
    pub version: i64,
    pub description: String,
    pub characters: Vec<Vec<Entry>>,
    pub variables: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_character_variables: Vec<String>,
}

fn is_false(value: &bool) -> bool {
    !value
}

pub fn decode_header(bytes: &[u8]) -> Result<brera_vm::SaveDocument, CodecError> {
    if bytes.len() < HEADER_SIZE {
        return Err(CodecError::Invalid("ESAV header is truncated".into()));
    }
    let header = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    if !matches!(header, HEADER | ZIP_HEADER) {
        return Err(CodecError::Invalid("invalid ESAV magic".into()));
    }
    if u32::from_le_bytes(bytes[8..12].try_into().unwrap()) != VERSION {
        return Err(CodecError::Unsupported("unsupported ESAV version"));
    }
    let offset = usize::try_from(u32::from_le_bytes(bytes[12..16].try_into().unwrap()))
        .ok()
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| HEADER_SIZE.checked_add(n))
        .filter(|n| *n <= bytes.len())
        .ok_or_else(|| CodecError::Invalid("ESAV header data is truncated".into()))?;
    if header == ZIP_HEADER && bytes.len() > MAX_COMPRESSED_SAVE_BYTES {
        return Err(CodecError::Invalid(
            "compressed ESAV input exceeds size limit".into(),
        ));
    }
    if header == HEADER && bytes.len() - offset > MAX_INFLATED_SAVE_BYTES {
        return Err(CodecError::Invalid(
            "ESAV payload exceeds size limit".into(),
        ));
    }
    let mut input: Box<dyn Read + '_> = if header == ZIP_HEADER {
        Box::new(GzDecoder::new(&bytes[offset..]))
    } else {
        Box::new(&bytes[offset..])
    };
    let mut prefix = [0u8; 17];
    input
        .read_exact(&mut prefix)
        .map_err(|_| CodecError::Invalid("ESAV payload is truncated".into()))?;
    if prefix[0] != SLOT {
        return Err(CodecError::Invalid("save file type mismatch".into()));
    }
    let mut length = 0usize;
    for shift in (0..=28).step_by(7) {
        let mut byte = [0];
        input
            .read_exact(&mut byte)
            .map_err(|_| CodecError::Invalid("ESAV payload is truncated".into()))?;
        if shift == 28 && byte[0] & 0xf0 != 0 {
            return Err(CodecError::Invalid(
                "ESAV 7-bit integer is too large".into(),
            ));
        }
        length |= usize::from(byte[0] & 0x7f) << shift;
        if byte[0] & 0x80 == 0 {
            break;
        }
    }
    if length > MAX_STRING_BYTES {
        return Err(CodecError::Invalid("ESAV string exceeds size limit".into()));
    }
    let mut description = vec![0; length];
    input
        .read_exact(&mut description)
        .map_err(|_| CodecError::Invalid("ESAV payload is truncated".into()))?;
    if !length.is_multiple_of(2) {
        return Err(CodecError::Invalid(
            "ESAV UTF-16 string has an odd byte length".into(),
        ));
    }
    let description = String::from_utf16(
        &description
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect::<Vec<_>>(),
    )
    .map_err(|_| CodecError::Invalid("ESAV string contains invalid UTF-16".into()))?;
    Ok(brera_vm::SaveDocument {
        legacy_text: false,
        code: i64::from_le_bytes(prefix[1..9].try_into().unwrap()),
        version: i64::from_le_bytes(prefix[9..17].try_into().unwrap()),
        description,
        characters: Vec::new(),
        variables: Vec::new(),
        user_character_variables: Vec::new(),
    })
}

pub fn decode(bytes: &[u8]) -> Result<Document, CodecError> {
    let inner = unwrap(bytes)?;
    let mut reader = Reader::new(&inner);
    let file_type = reader.u8()?;
    let code = reader.i64()?;
    let version = reader.i64()?;
    let description = reader.string()?;
    let mut characters = Vec::new();
    let mut user_character_variables = Vec::new();
    let mut base_keys = HashSet::new();
    let mut user_keys = HashSet::new();
    let mut variables = match file_type {
        SLOT | CHAR_VAR => {
            let raw_count = reader.i64()?;
            let count = reader.non_negative_len(raw_count, "character count", MAX_CHARACTERS)?;
            characters
                .try_reserve_exact(count)
                .map_err(|_| CodecError::Invalid("ESAV character allocation failed".into()))?;
            for _ in 0..count {
                characters
                    .try_reserve(1)
                    .map_err(|_| CodecError::Invalid("ESAV character allocation failed".into()))?;
                let (entries, separator) = reader.character_section(EOC)?;
                let split = separator.unwrap_or(entries.len());
                for entry in &entries[..split] {
                    let key = entry.key.clone();
                    if user_keys.contains(&key) {
                        return Err(CodecError::Invalid(format!(
                            "ESAV character variable {} has conflicting classification",
                            entry.key
                        )));
                    }
                    base_keys.insert(key);
                }
                for entry in &entries[split..] {
                    let key = entry.key.clone();
                    if base_keys.contains(&key) {
                        return Err(CodecError::Invalid(format!(
                            "ESAV character variable {} has conflicting classification",
                            entry.key
                        )));
                    }
                    if user_keys.insert(key) {
                        user_character_variables.push(entry.key.clone());
                    }
                }
                characters.push(entries);
            }
            if file_type == SLOT {
                reader.section(EOF)?
            } else {
                Vec::new()
            }
        }
        GLOBAL | VAR => reader.section(EOF)?,
        value => {
            return Err(CodecError::Invalid(format!(
                "unsupported ESAV file type {value}"
            )));
        }
    };
    if matches!(file_type, SLOT | GLOBAL) && reader.position < reader.bytes.len() {
        variables.extend(reader.section(EOF)?);
    }
    if file_type == CHAR_VAR {
        reader.expect(EOF)?;
    }
    reader.finish()?;
    Ok(Document {
        legacy_text: false,
        file_type,
        code,
        version,
        description,
        characters,
        variables,
        user_character_variables,
    })
}

pub fn encode(document: &Document, zip: bool) -> Result<Vec<u8>, CodecError> {
    if !matches!(document.file_type, SLOT | GLOBAL | VAR | CHAR_VAR) {
        return Err(CodecError::Invalid(format!(
            "unsupported ESAV file type {}",
            document.file_type
        )));
    }
    if matches!(document.file_type, GLOBAL | VAR) && !document.characters.is_empty() {
        return Err(CodecError::Invalid(format!(
            "ESAV file type {} cannot contain characters",
            document.file_type
        )));
    }
    if document.file_type == CHAR_VAR && !document.variables.is_empty() {
        return Err(CodecError::Invalid(
            "CHAR_VAR ESAV cannot contain ordinary variables".into(),
        ));
    }
    let user_character_variables =
        user_character_variable_set(document.file_type, &document.user_character_variables)?;
    if document.characters.len() > MAX_CHARACTERS {
        return Err(CodecError::Invalid(
            "ESAV character count exceeds size limit".into(),
        ));
    }
    let mut writer = Writer::default();
    writer.u8(document.file_type);
    writer.i64(document.code);
    writer.i64(document.version);
    writer.string(&document.description)?;
    if matches!(document.file_type, SLOT | CHAR_VAR) {
        writer.i64(
            i64::try_from(document.characters.len())
                .map_err(|_| CodecError::Invalid("too many characters".into()))?,
        );
        for character in &document.characters {
            writer.character_section(character, &user_character_variables)?;
            writer.u8(EOC);
        }
    }
    match document.file_type {
        SLOT | GLOBAL => {
            writer.section_iter(
                document
                    .variables
                    .iter()
                    .filter(|entry| payload_namespace(&entry.value) == 0),
            )?;
            writer.u8(EOF);
            writer.section_iter(
                document
                    .variables
                    .iter()
                    .filter(|entry| payload_namespace(&entry.value) != 0),
            )?;
            writer.u8(EOF);
        }
        VAR => {
            writer.section(&document.variables)?;
            writer.u8(EOF);
        }
        CHAR_VAR => writer.u8(EOF),
        _ => unreachable!("file type checked above"),
    }
    wrap(&writer.bytes, zip)
}

pub(crate) fn user_character_variable_set(
    file_type: u8,
    names: &[String],
) -> Result<HashSet<String>, CodecError> {
    if !matches!(file_type, SLOT | CHAR_VAR) && !names.is_empty() {
        return Err(CodecError::Invalid(
            "ESAV user character variables require a character file type".into(),
        ));
    }
    let mut variables = HashSet::with_capacity(names.len());
    for name in names {
        if name.is_empty() || !variables.insert(name.clone()) {
            return Err(CodecError::Invalid(
                "ESAV user character variable classification is malformed".into(),
            ));
        }
    }
    Ok(variables)
}

pub fn is_esav(bytes: &[u8]) -> bool {
    bytes
        .get(..8)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u64::from_le_bytes)
        .is_some_and(|header| matches!(header, HEADER | ZIP_HEADER))
}

fn unwrap(bytes: &[u8]) -> Result<Vec<u8>, CodecError> {
    if bytes.len() < HEADER_SIZE {
        return Err(CodecError::Invalid("ESAV header is truncated".into()));
    }
    let header = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    if !matches!(header, HEADER | ZIP_HEADER) {
        return Err(CodecError::Invalid("invalid ESAV magic".into()));
    }
    let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    if version != VERSION {
        return Err(CodecError::Unsupported("unsupported ESAV version"));
    }
    let data_count = usize::try_from(u32::from_le_bytes(bytes[12..16].try_into().unwrap()))
        .map_err(|_| CodecError::Invalid("ESAV header data count is too large".into()))?;
    let data_bytes = data_count
        .checked_mul(4)
        .and_then(|length| HEADER_SIZE.checked_add(length))
        .ok_or_else(|| CodecError::Invalid("ESAV header data count is too large".into()))?;
    if data_bytes > bytes.len() {
        return Err(CodecError::Invalid("ESAV header data is truncated".into()));
    }
    if header == HEADER {
        if bytes.len() - data_bytes > MAX_INFLATED_SAVE_BYTES {
            return Err(CodecError::Invalid(
                "ESAV payload exceeds size limit".into(),
            ));
        }
        return copy_bytes(&bytes[data_bytes..], "ESAV payload");
    }
    if bytes.len() > MAX_COMPRESSED_SAVE_BYTES {
        return Err(CodecError::Invalid(
            "compressed ESAV input exceeds size limit".into(),
        ));
    }
    inflate(&bytes[data_bytes..], MAX_INFLATED_SAVE_BYTES)
}

fn copy_bytes(bytes: &[u8], label: &str) -> Result<Vec<u8>, CodecError> {
    let mut output = Vec::new();
    output
        .try_reserve_exact(bytes.len())
        .map_err(|_| CodecError::Invalid(format!("{label} allocation failed")))?;
    output.extend_from_slice(bytes);
    Ok(output)
}

fn inflate(bytes: &[u8], limit: usize) -> Result<Vec<u8>, CodecError> {
    let mut reader = GzDecoder::new(bytes);
    let mut output = Vec::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            if !reader.into_inner().is_empty() {
                return Err(CodecError::Invalid(
                    "compressed ESAV input has trailing data".into(),
                ));
            }
            return Ok(output);
        }
        let length = output
            .len()
            .checked_add(count)
            .filter(|length| *length <= limit)
            .ok_or_else(|| {
                CodecError::Invalid("ESAV inflated payload exceeds size limit".into())
            })?;
        output
            .try_reserve(length - output.len())
            .map_err(|_| CodecError::Invalid("ESAV inflated payload allocation failed".into()))?;
        output.extend_from_slice(&buffer[..count]);
    }
}

fn wrap(inner: &[u8], zip: bool) -> Result<Vec<u8>, CodecError> {
    if inner.len() > MAX_INFLATED_SAVE_BYTES {
        return Err(CodecError::Invalid(
            "ESAV payload exceeds size limit".into(),
        ));
    }
    let body = if zip {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(inner)?;
        encoder.finish()?
    } else {
        inner.to_vec()
    };
    if zip && HEADER_SIZE.saturating_add(body.len()) > MAX_COMPRESSED_SAVE_BYTES {
        return Err(CodecError::Invalid(
            "compressed ESAV output exceeds size limit".into(),
        ));
    }
    let mut output = Vec::with_capacity(HEADER_SIZE + body.len());
    output.extend_from_slice(&(if zip { ZIP_HEADER } else { HEADER }).to_le_bytes());
    output.extend_from_slice(&VERSION.to_le_bytes());
    output.extend_from_slice(&0_u32.to_le_bytes());
    output.extend_from_slice(&body);
    Ok(output)
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
    array_elements: usize,
    stored_array_values: usize,
    array_allocation_bytes: usize,
    entries: usize,
    map_entries: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            position: 0,
            array_elements: 0,
            stored_array_values: 0,
            array_allocation_bytes: 0,
            entries: 0,
            map_entries: 0,
        }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], CodecError> {
        let end = self
            .position
            .checked_add(count)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| CodecError::Invalid("ESAV payload is truncated".into()))?;
        let value = &self.bytes[self.position..end];
        self.position = end;
        Ok(value)
    }

    fn u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.take(1)?[0])
    }

    fn expect(&mut self, expected: u8) -> Result<(), CodecError> {
        let actual = self.u8()?;
        if actual == expected {
            Ok(())
        } else {
            Err(CodecError::Invalid(format!(
                "expected ESAV marker {expected:#04x}, found {actual:#04x}"
            )))
        }
    }

    fn finish(&self) -> Result<(), CodecError> {
        if self.position == self.bytes.len() {
            Ok(())
        } else {
            Err(CodecError::Invalid("ESAV payload has trailing data".into()))
        }
    }

    fn i16(&mut self) -> Result<i16, CodecError> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, CodecError> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, CodecError> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn len32(&mut self, label: &str, maximum: usize) -> Result<usize, CodecError> {
        let value = self.i32()?;
        self.non_negative_len(i64::from(value), label, maximum)
    }

    fn non_negative_len(
        &self,
        value: i64,
        label: &str,
        maximum: usize,
    ) -> Result<usize, CodecError> {
        let value = usize::try_from(value)
            .map_err(|_| CodecError::Invalid(format!("negative or oversized ESAV {label}")))?;
        if value > maximum {
            return Err(CodecError::Invalid(format!(
                "ESAV {label} exceeds size limit"
            )));
        }
        Ok(value)
    }

    fn seven_bit(&mut self) -> Result<usize, CodecError> {
        let mut value = 0_usize;
        for shift in (0..=28).step_by(7) {
            let byte = self.u8()?;
            if shift == 28 && byte & 0xf0 != 0 {
                return Err(CodecError::Invalid(
                    "ESAV 7-bit integer is too large".into(),
                ));
            }
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(CodecError::Invalid(
            "ESAV 7-bit integer is too large".into(),
        ))
    }

    fn era_string(&mut self) -> Result<EraString, CodecError> {
        let byte_len = self.seven_bit()?;
        if byte_len > MAX_STRING_BYTES {
            return Err(CodecError::Invalid("ESAV string exceeds size limit".into()));
        }
        if byte_len % 2 != 0 {
            return Err(CodecError::Invalid(
                "ESAV UTF-16 string has an odd byte length".into(),
            ));
        }
        let units = self
            .take(byte_len)?
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]));
        Ok(EraString::from_utf16(units))
    }

    fn string(&mut self) -> Result<String, CodecError> {
        self.era_string()?
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| CodecError::Invalid("ESAV string contains invalid UTF-16".into()))
    }

    fn compressed_int(&mut self) -> Result<i64, CodecError> {
        let tag = self.u8()?;
        match tag {
            0..=BYTE => Ok(i64::from(tag)),
            INT16 => Ok(i64::from(self.i16()?)),
            INT32 => Ok(i64::from(self.i32()?)),
            INT64 => self.i64(),
            _ => Err(CodecError::Invalid(format!(
                "invalid ESAV integer tag {tag:#04x}"
            ))),
        }
    }

    fn dimensions(&mut self, rank: usize) -> Result<(Vec<u32>, usize), CodecError> {
        let mut dimensions = Vec::with_capacity(rank);
        for _ in 0..rank {
            let dimension = self.len32("array dimension", MAX_ARRAY_ELEMENTS)?;
            dimensions
                .push(u32::try_from(dimension).map_err(|_| {
                    CodecError::Invalid("ESAV array dimension is too large".into())
                })?);
        }
        let length = brera_vm::save_array_length(&dimensions)
            .ok_or_else(|| CodecError::Invalid("ESAV array elements exceed size limit".into()))?;
        if !brera_vm::valid_save_array(&dimensions, length, rank) {
            return Err(CodecError::Invalid(
                "ESAV array dimensions do not match values".into(),
            ));
        }
        Ok((dimensions, length))
    }

    fn int_array(&mut self, rank: usize, character: bool) -> Result<Payload, CodecError> {
        let (dimensions, length) = self.dimensions(rank)?;
        self.reserve_array_elements(length)?;
        let mut values = Vec::new();
        self.sparse_array(&dimensions, |reader, index| {
            reader.reserve_stored_array_value()?;
            if values.len() == values.capacity() {
                let previous_capacity = values.capacity();
                values.try_reserve_exact(1).map_err(|_| {
                    CodecError::Invalid("ESAV integer array allocation failed".into())
                })?;
                reader.reserve_array_allocation(
                    (values.capacity() - previous_capacity).saturating_mul(std::mem::size_of::<(
                        usize,
                        i64,
                    )>(
                    )),
                )?;
            }
            values.push((index, reader.compressed_value()?));
            Ok(())
        })?;
        let sparse_bytes = values
            .capacity()
            .saturating_mul(std::mem::size_of::<(usize, i64)>());
        let dense_bytes = length.saturating_mul(std::mem::size_of::<i64>());
        if length <= 2_000_000
            && !crate::sparse_decode_worthwhile(length, values.len(), character)
            && self
                .array_allocation_bytes
                .checked_add(dense_bytes)
                .is_some_and(|bytes| bytes <= MAX_ARRAY_ALLOCATION_BYTES)
        {
            self.array_allocation_bytes = self
                .array_allocation_bytes
                .saturating_sub(sparse_bytes)
                .saturating_add(dense_bytes);
            let mut dense = vec![0; length];
            for (index, value) in values {
                dense[index] = value;
            }
            return Ok(Payload::IntArray {
                dimensions,
                values: dense,
            });
        }
        values.retain(|(_, value)| *value != 0);
        Ok(Payload::SparseIntArray {
            dimensions,
            default: 0,
            values: values
                .into_iter()
                .map(|(index, value)| {
                    u32::try_from(index)
                        .map(|index| (index, value))
                        .map_err(|_| CodecError::Invalid("ESAV array index is too large".into()))
                })
                .collect::<Result<_, _>>()?,
        })
    }

    fn string_array(&mut self, rank: usize, character: bool) -> Result<Payload, CodecError> {
        let (dimensions, length) = self.dimensions(rank)?;
        self.reserve_array_elements(length)?;
        let mut values = Vec::new();
        self.sparse_array(&dimensions, |reader, index| {
            reader.reserve_stored_array_value()?;
            if values.len() == values.capacity() {
                let previous_capacity = values.capacity();
                values.try_reserve_exact(1).map_err(|_| {
                    CodecError::Invalid("ESAV string array allocation failed".into())
                })?;
                reader.reserve_array_allocation(
                    (values.capacity() - previous_capacity).saturating_mul(std::mem::size_of::<(
                        u32,
                        String,
                    )>(
                    )),
                )?;
            }
            if reader.u8()? != STRING {
                return Err(CodecError::Invalid("invalid ESAV string-array tag".into()));
            }
            values.push((
                u32::try_from(index)
                    .map_err(|_| CodecError::Invalid("ESAV array index is too large".into()))?,
                reader.string()?,
            ));
            Ok(())
        })?;
        let sparse_bytes = values
            .capacity()
            .saturating_mul(std::mem::size_of::<(u32, String)>());
        let dense_bytes = length.saturating_mul(std::mem::size_of::<String>());
        if length <= 2_000_000
            && !crate::sparse_decode_worthwhile(length, values.len(), character)
            && self
                .array_allocation_bytes
                .checked_add(dense_bytes)
                .is_some_and(|bytes| bytes <= MAX_ARRAY_ALLOCATION_BYTES)
        {
            self.array_allocation_bytes = self
                .array_allocation_bytes
                .saturating_sub(sparse_bytes)
                .saturating_add(dense_bytes);
            let mut dense = vec![String::new(); length];
            for (index, value) in values {
                dense[index as usize] = value;
            }
            return Ok(Payload::StringArray {
                dimensions,
                values: dense,
            });
        }
        values.retain(|(_, value)| !value.is_empty());
        Ok(Payload::SparseStringArray {
            dimensions,
            default: String::new(),
            values,
        })
    }

    fn compressed_value(&mut self) -> Result<i64, CodecError> {
        self.compressed_int()
    }

    fn sparse_array(
        &mut self,
        dimensions: &[u32],
        mut read_value: impl FnMut(&mut Self, usize) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let rank = dimensions.len();
        let mut coordinates = vec![0_usize; rank];
        let mut previous_value = None;
        loop {
            let tag = self.u8()?;
            match tag {
                EOD => return Ok(()),
                ZERO => {
                    let raw_count = self.compressed_int()?;
                    let count = self.non_negative_len(raw_count, "zero run", MAX_ARRAY_ELEMENTS)?;
                    if count == 0 {
                        return Err(CodecError::Invalid(
                            "ESAV zero run must advance the array".into(),
                        ));
                    }
                    Self::advance_coordinate(&mut coordinates, dimensions, rank - 1, count)?;
                }
                ZERO_A1 if rank >= 2 => {
                    let raw_count = self.compressed_int()?;
                    let count = self.non_negative_len(raw_count, "row run", MAX_ARRAY_ELEMENTS)?;
                    if count == 0 {
                        return Err(CodecError::Invalid(
                            "ESAV row run must advance the array".into(),
                        ));
                    }
                    Self::advance_coordinate(&mut coordinates, dimensions, rank - 2, count)?;
                    coordinates[rank - 1] = 0;
                }
                EOA1 if rank >= 2 => {
                    Self::advance_coordinate(&mut coordinates, dimensions, rank - 2, 1)?;
                    coordinates[rank - 1] = 0;
                }
                ZERO_A2 if rank >= 3 => {
                    let raw_count = self.compressed_int()?;
                    let count =
                        self.non_negative_len(raw_count, "plane run", MAX_ARRAY_ELEMENTS)?;
                    if count == 0 {
                        return Err(CodecError::Invalid(
                            "ESAV plane run must advance the array".into(),
                        ));
                    }
                    Self::advance_coordinate(&mut coordinates, dimensions, rank - 3, count)?;
                    coordinates[rank - 2] = 0;
                    coordinates[rank - 1] = 0;
                }
                EOA2 if rank >= 3 => {
                    Self::advance_coordinate(&mut coordinates, dimensions, rank - 3, 1)?;
                    coordinates[rank - 2] = 0;
                    coordinates[rank - 1] = 0;
                }
                value_tag => {
                    self.position -= 1;
                    let index = flatten(&coordinates, dimensions).ok_or_else(|| {
                        CodecError::Invalid(format!(
                            "ESAV array write outside dimensions at tag {value_tag:#04x}"
                        ))
                    })?;
                    if previous_value.is_some_and(|previous| index <= previous) {
                        return Err(CodecError::Invalid(
                            "ESAV array contains duplicate value index".into(),
                        ));
                    }
                    read_value(self, index)?;
                    previous_value = Some(index);
                    Self::advance_coordinate(&mut coordinates, dimensions, rank - 1, 1)?;
                }
            }
        }
    }

    fn reserve_array_elements(&mut self, count: usize) -> Result<(), CodecError> {
        self.array_elements = self
            .array_elements
            .checked_add(count)
            .filter(|total| *total <= MAX_SAVE_ARRAY_TOTAL_ELEMENTS)
            .ok_or_else(|| CodecError::Invalid("ESAV array elements exceed size limit".into()))?;
        Ok(())
    }

    fn reserve_stored_array_value(&mut self) -> Result<(), CodecError> {
        self.stored_array_values = self
            .stored_array_values
            .checked_add(1)
            .filter(|count| *count <= MAX_SAVE_ARRAY_STORED_VALUES)
            .ok_or_else(|| {
                CodecError::Invalid("ESAV stored array values exceed size limit".into())
            })?;
        Ok(())
    }

    fn reserve_array_allocation(&mut self, bytes: usize) -> Result<(), CodecError> {
        self.array_allocation_bytes = self
            .array_allocation_bytes
            .checked_add(bytes)
            .filter(|bytes| *bytes <= MAX_ARRAY_ALLOCATION_BYTES)
            .ok_or_else(|| {
                CodecError::Invalid("ESAV array allocation exceeds size limit".into())
            })?;
        Ok(())
    }

    fn advance_coordinate(
        coordinates: &mut [usize],
        dimensions: &[u32],
        axis: usize,
        count: usize,
    ) -> Result<(), CodecError> {
        coordinates[axis] = coordinates[axis]
            .checked_add(count)
            .filter(|coordinate| *coordinate <= dimensions[axis] as usize)
            .ok_or_else(|| CodecError::Invalid("ESAV array run exceeds dimensions".into()))?;
        Ok(())
    }

    fn entry(&mut self, character: bool) -> Result<Option<Result<Entry, u8>>, CodecError> {
        let kind = self.u8()?;
        if matches!(kind, EOC | EOF | SEPARATOR) {
            return Ok(Some(Err(kind)));
        }
        let key = self.string()?;
        let value = match kind {
            INT_VALUE => Payload::Int(self.compressed_int()?),
            INT_ARRAY => self.int_array(1, character)?,
            INT_ARRAY_2D => self.int_array(2, character)?,
            INT_ARRAY_3D => self.int_array(3, character)?,
            STR_VALUE => Payload::String(self.string()?),
            STR_ARRAY => self.string_array(1, character)?,
            STR_ARRAY_2D => self.string_array(2, character)?,
            STR_ARRAY_3D => self.string_array(3, character)?,
            MAP => {
                let count = self.len32("map length", MAX_MAP_ENTRIES)?;
                self.reserve_map_entries(count)?;
                let mut values = Vec::new();
                values
                    .try_reserve_exact(count)
                    .map_err(|_| CodecError::Invalid("ESAV map allocation failed".into()))?;
                for _ in 0..count {
                    values.push((self.era_string()?, self.era_string()?));
                }
                validate_map_keys(&values)?;
                Payload::Map(values)
            }
            XML => Payload::Xml(self.string()?),
            DATA_TABLE => Payload::DataTable {
                schema: self.string()?,
                data: self.string()?,
            },
            _ => {
                return Err(CodecError::Invalid(format!(
                    "unknown ESAV value type {kind:#04x}"
                )));
            }
        };
        Ok(Some(Ok(Entry { key, value })))
    }

    fn reserve_map_entries(&mut self, count: usize) -> Result<(), CodecError> {
        self.map_entries = self
            .map_entries
            .checked_add(count)
            .filter(|total| *total <= MAX_TOTAL_MAP_ENTRIES)
            .ok_or_else(|| CodecError::Invalid("ESAV map entries exceed size limit".into()))?;
        Ok(())
    }

    fn section(&mut self, stop: u8) -> Result<Vec<Entry>, CodecError> {
        self.read_section(stop, false).map(|(entries, _)| entries)
    }

    fn character_section(&mut self, stop: u8) -> Result<(Vec<Entry>, Option<usize>), CodecError> {
        self.read_section(stop, true)
    }

    fn read_section(
        &mut self,
        stop: u8,
        allow_separator: bool,
    ) -> Result<(Vec<Entry>, Option<usize>), CodecError> {
        let mut entries = Vec::new();
        let mut keys = HashSet::new();
        let mut separator = None;
        while self.position < self.bytes.len() {
            match self.entry(allow_separator)? {
                Some(Ok(entry)) => {
                    if !keys.insert((entry.key.clone(), payload_namespace(&entry.value))) {
                        return Err(CodecError::Invalid(format!(
                            "ESAV section contains duplicate entry {}",
                            entry.key
                        )));
                    }
                    if entries.len() == MAX_ENTRIES {
                        return Err(CodecError::Invalid(
                            "ESAV section exceeds entry limit".into(),
                        ));
                    }
                    self.entries = self
                        .entries
                        .checked_add(1)
                        .filter(|entries| *entries <= MAX_TOTAL_ENTRIES)
                        .ok_or_else(|| {
                            CodecError::Invalid("ESAV aggregate entries exceed size limit".into())
                        })?;
                    entries
                        .try_reserve(1)
                        .map_err(|_| CodecError::Invalid("ESAV entry allocation failed".into()))?;
                    entries.push(entry);
                }
                Some(Err(kind)) if kind == stop => return Ok((entries, separator)),
                Some(Err(SEPARATOR)) if allow_separator => {
                    separator.get_or_insert(entries.len());
                }
                Some(Err(SEPARATOR)) => {
                    return Err(CodecError::Invalid(
                        "unexpected ESAV variable separator".into(),
                    ));
                }
                Some(Err(kind)) => {
                    return Err(CodecError::Invalid(format!(
                        "unexpected ESAV section marker {kind:#04x}"
                    )));
                }
                None => unreachable!(),
            }
        }
        Err(CodecError::Invalid(
            "ESAV section terminator is missing".into(),
        ))
    }
}

fn dimensions_length(dimensions: &[u32]) -> Result<usize, CodecError> {
    if !(1..=3).contains(&dimensions.len()) {
        return Err(CodecError::Invalid("unsupported ESAV array rank".into()));
    }
    brera_vm::save_array_length(dimensions)
        .ok_or_else(|| CodecError::Invalid("ESAV array dimensions exceed size limit".into()))
}

fn payload_namespace(payload: &Payload) -> u8 {
    match payload {
        Payload::Map(_) => MAP,
        Payload::Xml(_) => XML,
        Payload::DataTable { .. } => DATA_TABLE,
        _ => 0,
    }
}

fn validate_map_keys(values: &[(EraString, EraString)]) -> Result<(), CodecError> {
    let mut keys = HashSet::new();
    for (key, _) in values {
        if !keys.insert(key.to_utf16()) {
            return Err(CodecError::Invalid(
                "ESAV map contains duplicate keys".into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_sparse_values<T>(
    values: &[(u32, T)],
    length: usize,
    is_default: impl Fn(&T) -> bool,
) -> Result<(), CodecError> {
    if values.len() > MAX_SAVE_ARRAY_STORED_VALUES {
        return Err(CodecError::Invalid(
            "ESAV stored array values exceed size limit".into(),
        ));
    }
    let mut previous = None;
    for (index, value) in values {
        let index = usize::try_from(*index)
            .map_err(|_| CodecError::Invalid("ESAV sparse array index is too large".into()))?;
        if index >= length || previous.is_some_and(|previous| index <= previous) {
            return Err(CodecError::Invalid(
                "ESAV sparse array contains duplicate or out-of-range index".into(),
            ));
        }
        if is_default(value) {
            return Err(CodecError::Invalid(
                "ESAV sparse array stores its default value".into(),
            ));
        }
        previous = Some(index);
    }
    Ok(())
}

#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    array_elements: usize,
    stored_array_values: usize,
    entries: usize,
    map_entries: usize,
}

impl Writer {
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn i16(&mut self, value: i16) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn i32(&mut self, value: i32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn i64(&mut self, value: i64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn seven_bit(&mut self, mut value: usize) {
        while value >= 0x80 {
            self.u8((value as u8 & 0x7f) | 0x80);
            value >>= 7;
        }
        self.u8(value as u8);
    }

    fn string(&mut self, value: &str) -> Result<(), CodecError> {
        self.era_string(&EraString::from(value))
    }

    fn era_string(&mut self, value: &EraString) -> Result<(), CodecError> {
        let units = value.to_utf16();
        let byte_len = units
            .len()
            .checked_mul(2)
            .ok_or_else(|| CodecError::Invalid("ESAV string is too large".into()))?;
        if byte_len > MAX_STRING_BYTES {
            return Err(CodecError::Invalid("ESAV string exceeds size limit".into()));
        }
        if self
            .bytes
            .len()
            .checked_add(byte_len)
            .and_then(|len| len.checked_add(5))
            .is_none_or(|len| len > MAX_INFLATED_SAVE_BYTES)
        {
            return Err(CodecError::Invalid("ESAV output exceeds size limit".into()));
        }
        self.seven_bit(byte_len);
        for unit in units {
            self.bytes.extend_from_slice(&unit.to_le_bytes());
        }
        Ok(())
    }

    fn compressed_int(&mut self, value: i64) {
        if (0..=i64::from(BYTE)).contains(&value) {
            self.u8(value as u8);
        } else if let Ok(value) = i16::try_from(value) {
            self.u8(INT16);
            self.i16(value);
        } else if let Ok(value) = i32::try_from(value) {
            self.u8(INT32);
            self.i32(value);
        } else {
            self.u8(INT64);
            self.i64(value);
        }
    }

    fn dimensions(&mut self, dimensions: &[u32], values: usize) -> Result<(), CodecError> {
        if !brera_vm::valid_save_array(dimensions, values, dimensions.len()) {
            return Err(CodecError::Invalid(
                "ESAV array dimensions do not match values".into(),
            ));
        }
        if brera_vm::save_array_length(dimensions) != Some(values)
            || !(1..=3).contains(&dimensions.len())
        {
            return Err(CodecError::Invalid(
                "ESAV array dimensions do not match values".into(),
            ));
        }
        if values > MAX_ARRAY_ELEMENTS
            || dimensions
                .iter()
                .any(|dimension| *dimension as usize > MAX_ARRAY_ELEMENTS)
        {
            return Err(CodecError::Invalid(
                "ESAV array elements exceed size limit".into(),
            ));
        }
        self.array_elements = self
            .array_elements
            .checked_add(values)
            .filter(|elements| *elements <= MAX_SAVE_ARRAY_TOTAL_ELEMENTS)
            .ok_or_else(|| {
                CodecError::Invalid("ESAV aggregate array elements exceed size limit".into())
            })?;
        for dimension in dimensions {
            self.i32(
                i32::try_from(*dimension)
                    .map_err(|_| CodecError::Invalid("ESAV dimension is too large".into()))?,
            );
        }
        Ok(())
    }

    fn int_array(&mut self, dimensions: &[u32], values: &[i64]) -> Result<(), CodecError> {
        self.dimensions(dimensions, values.len())?;
        if values
            .len()
            .checked_mul(std::mem::size_of::<i64>())
            .is_none_or(|bytes| bytes > MAX_ARRAY_ALLOCATION_BYTES)
        {
            return Err(CodecError::Invalid(
                "ESAV integer array allocation exceeds size limit".into(),
            ));
        }
        self.array_values(dimensions, values.iter(), |writer, value| {
            writer.compressed_int(*value);
            Ok(())
        })
    }

    fn string_array(&mut self, dimensions: &[u32], values: &[String]) -> Result<(), CodecError> {
        self.dimensions(dimensions, values.len())?;
        if values
            .len()
            .checked_mul(std::mem::size_of::<String>())
            .is_none_or(|bytes| bytes > MAX_ARRAY_ALLOCATION_BYTES)
        {
            return Err(CodecError::Invalid(
                "ESAV string array allocation exceeds size limit".into(),
            ));
        }
        self.array_values(dimensions, values.iter(), |writer, value| {
            writer.u8(STRING);
            writer.string(value)
        })
    }

    fn sparse_int_array(
        &mut self,
        dimensions: &[u32],
        default: i64,
        values: &[(u32, i64)],
    ) -> Result<(), CodecError> {
        let length = dimensions_length(dimensions)?;
        self.reserve_dimensions(dimensions, length)?;
        for dimension in dimensions {
            self.i32(
                i32::try_from(*dimension)
                    .map_err(|_| CodecError::Invalid("ESAV dimension is too large".into()))?,
            );
        }
        validate_sparse_values(values, length, |value| *value == default)?;
        self.sparse_array_values(dimensions, default, values, |writer, value| {
            writer.compressed_int(*value);
            Ok(())
        })
    }

    fn sparse_int_array_range(
        &mut self,
        dimensions: &[u32],
        default_ranges: &[brera_vm::SparseIntDefaultRange],
        outside_default: i64,
        values: &[(u32, i64)],
    ) -> Result<(), CodecError> {
        let length = dimensions_length(dimensions)?;
        self.dimensions(dimensions, length)?;
        let ranges = default_ranges
            .iter()
            .map(|range| (range.dimensions.as_slice(), &range.value))
            .collect::<Vec<_>>();
        self.sparse_array_values_range(
            dimensions,
            &ranges,
            &outside_default,
            values,
            |writer, value| {
                writer.compressed_int(*value);
                Ok(())
            },
        )
    }

    fn sparse_string_array(
        &mut self,
        dimensions: &[u32],
        default: &str,
        values: &[(u32, String)],
    ) -> Result<(), CodecError> {
        let length = dimensions_length(dimensions)?;
        self.reserve_dimensions(dimensions, length)?;
        for dimension in dimensions {
            self.i32(
                i32::try_from(*dimension)
                    .map_err(|_| CodecError::Invalid("ESAV dimension is too large".into()))?,
            );
        }
        validate_sparse_values(values, length, |value| value == default)?;
        self.sparse_array_values(dimensions, default.to_owned(), values, |writer, value| {
            writer.u8(STRING);
            writer.string(value)
        })
    }

    fn sparse_string_array_range(
        &mut self,
        dimensions: &[u32],
        default_ranges: &[brera_vm::SparseStringDefaultRange],
        outside_default: &str,
        values: &[(u32, String)],
    ) -> Result<(), CodecError> {
        let length = dimensions_length(dimensions)?;
        self.dimensions(dimensions, length)?;
        let strings = default_ranges
            .iter()
            .map(|range| {
                range.value.as_str().map(str::to_owned).ok_or_else(|| {
                    CodecError::Invalid(
                        "ESAV saves cannot represent isolated UTF-16 surrogates".into(),
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let ranges = default_ranges
            .iter()
            .zip(&strings)
            .map(|(range, value)| (range.dimensions.as_slice(), value))
            .collect::<Vec<_>>();
        let outside_default = outside_default.to_owned();
        self.sparse_array_values_range(
            dimensions,
            &ranges,
            &outside_default,
            values,
            |writer, value| {
                writer.u8(STRING);
                writer.string(value)
            },
        )
    }

    fn reserve_dimensions(&mut self, dimensions: &[u32], length: usize) -> Result<(), CodecError> {
        if !(1..=3).contains(&dimensions.len()) {
            return Err(CodecError::Invalid("unsupported ESAV array rank".into()));
        }
        self.array_elements = self
            .array_elements
            .checked_add(length)
            .filter(|elements| *elements <= MAX_SAVE_ARRAY_TOTAL_ELEMENTS)
            .ok_or_else(|| {
                CodecError::Invalid("ESAV aggregate array elements exceed size limit".into())
            })?;
        Ok(())
    }

    fn sparse_array_values<T: PartialEq + Default>(
        &mut self,
        dimensions: &[u32],
        default: T,
        values: &[(u32, T)],
        write: impl FnMut(&mut Self, &T) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.sparse_array_values_range(dimensions, &[], &default, values, write)
    }

    fn sparse_array_values_range<T: PartialEq + Default>(
        &mut self,
        dimensions: &[u32],
        default_ranges: &[(&[u32], &T)],
        outside_default: &T,
        values: &[(u32, T)],
        write: impl FnMut(&mut Self, &T) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let length = dimensions_length(dimensions)?;
        if default_ranges.len() > 1_000_000
            || length
                .checked_mul(default_ranges.len())
                .is_none_or(|work| work > brera_vm::MAX_SAVE_DEFAULT_RANGE_WORK)
            || default_ranges.iter().any(|(range, _)| {
                range.len() != dimensions.len()
                    || range
                        .iter()
                        .zip(dimensions)
                        .any(|(size, bound)| *size == 0 || size > bound)
            })
        {
            return Err(CodecError::Invalid(
                "invalid sparse default dimensions".into(),
            ));
        }
        validate_sparse_values(values, length, |_| false)?;
        let zero = T::default();
        if outside_default == &zero && default_ranges.iter().all(|(_, value)| *value == &zero) {
            return self.array_nonzero_values(
                dimensions,
                values
                    .iter()
                    .filter(|(_, value)| value != &zero)
                    .map(|(index, value)| (*index as usize, value)),
                write,
            );
        }
        let mut value_index = 0;
        let effective = (0..length).map(|index| {
            if let Some((stored_index, value)) = values.get(value_index)
                && *stored_index as usize == index
            {
                value_index += 1;
                return value;
            }
            default_ranges
                .iter()
                .rev()
                .find_map(|(range, value)| {
                    let mut flat = index;
                    let covered = dimensions.iter().zip(*range).rev().all(|(size, bound)| {
                        let coordinate = flat % *size as usize;
                        flat /= *size as usize;
                        coordinate < *bound as usize
                    });
                    covered.then_some(*value)
                })
                .unwrap_or(outside_default)
        });
        self.array_values(dimensions, effective, write)
    }

    fn array_values<'a, T, I>(
        &mut self,
        dimensions: &[u32],
        values: I,
        write: impl FnMut(&mut Self, &T) -> Result<(), CodecError>,
    ) -> Result<(), CodecError>
    where
        T: Default + PartialEq + 'a,
        I: ExactSizeIterator<Item = &'a T>,
    {
        if dimensions_length(dimensions)? != values.len() {
            return Err(CodecError::Invalid(
                "ESAV array dimensions do not match values".into(),
            ));
        }
        let zero = T::default();
        self.array_nonzero_values(
            dimensions,
            values.enumerate().filter(|(_, value)| *value != &zero),
            write,
        )
    }

    fn array_nonzero_values<'a, T: 'a>(
        &mut self,
        dimensions: &[u32],
        values: impl Iterator<Item = (usize, &'a T)>,
        mut write: impl FnMut(&mut Self, &T) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let width = *dimensions.last().unwrap() as usize;
        let height = dimensions
            .get(dimensions.len().saturating_sub(2))
            .copied()
            .unwrap_or(1) as usize;
        let mut plane = 0;
        let mut row = 0;
        let mut column = 0;
        for (index, value) in values {
            let next_plane = if dimensions.len() == 3 {
                index / (width * height)
            } else {
                0
            };
            let next_row = if dimensions.len() >= 2 {
                (index / width) % height
            } else {
                0
            };
            let next_column = index % width;
            if next_plane != plane {
                self.array_axis_advance(next_plane - plane, column != 0, EOA2, ZERO_A2);
                plane = next_plane;
                row = 0;
                column = 0;
            }
            if next_row != row {
                self.array_axis_advance(next_row - row, column != 0, EOA1, ZERO_A1);
                row = next_row;
                column = 0;
            }
            let zeros = next_column - column;
            if zeros != 0 {
                self.u8(ZERO);
                self.compressed_int(zeros as i64);
            }
            self.stored_array_values = self
                .stored_array_values
                .checked_add(1)
                .filter(|count| *count <= MAX_SAVE_ARRAY_STORED_VALUES)
                .ok_or_else(|| {
                    CodecError::Invalid("ESAV stored array values exceed size limit".into())
                })?;
            write(self, value)?;
            column = next_column + 1;
            if self.bytes.len() > MAX_INFLATED_SAVE_BYTES {
                return Err(CodecError::Invalid("ESAV output exceeds size limit".into()));
            }
        }
        self.u8(EOD);
        Ok(())
    }

    fn array_axis_advance(&mut self, mut count: usize, populated: bool, end: u8, zero: u8) {
        if populated && count > 1 {
            self.u8(end);
            count -= 1;
        }
        if count == 1 {
            self.u8(end);
        } else {
            self.u8(zero);
            self.compressed_int(count as i64);
        }
    }

    fn entry(&mut self, entry: &Entry) -> Result<(), CodecError> {
        let kind = match &entry.value {
            Payload::Int(_) => INT_VALUE,
            Payload::IntArray { dimensions, .. }
            | Payload::SparseIntArray { dimensions, .. }
            | Payload::SparseIntArrayRange { dimensions, .. } => match dimensions.len() {
                1 => INT_ARRAY,
                2 => INT_ARRAY_2D,
                3 => INT_ARRAY_3D,
                _ => return Err(CodecError::Invalid("unsupported ESAV array rank".into())),
            },
            Payload::String(_) => STR_VALUE,
            Payload::StringArray { dimensions, .. }
            | Payload::SparseStringArray { dimensions, .. }
            | Payload::SparseStringArrayRange { dimensions, .. } => match dimensions.len() {
                1 => STR_ARRAY,
                2 => STR_ARRAY_2D,
                3 => STR_ARRAY_3D,
                _ => return Err(CodecError::Invalid("unsupported ESAV array rank".into())),
            },
            Payload::Map(_) => MAP,
            Payload::Xml(_) => XML,
            Payload::DataTable { .. } => DATA_TABLE,
        };
        self.u8(kind);
        self.string(&entry.key)?;
        match &entry.value {
            Payload::Int(value) => self.compressed_int(*value),
            Payload::IntArray { dimensions, values } => self.int_array(dimensions, values)?,
            Payload::SparseIntArray {
                dimensions,
                default,
                values,
            } => self.sparse_int_array(dimensions, *default, values)?,
            Payload::SparseIntArrayRange {
                dimensions,
                default_ranges,
                outside_default,
                values,
            } => {
                self.sparse_int_array_range(dimensions, default_ranges, *outside_default, values)?
            }
            Payload::String(value) => self.string(value)?,
            Payload::StringArray { dimensions, values } => {
                self.string_array(dimensions, values)?;
            }
            Payload::SparseStringArray {
                dimensions,
                default,
                values,
            } => self.sparse_string_array(dimensions, default, values)?,
            Payload::SparseStringArrayRange {
                dimensions,
                default_ranges,
                outside_default,
                values,
            } => {
                self.sparse_string_array_range(dimensions, default_ranges, outside_default, values)?
            }
            Payload::Map(values) => {
                if values.len() > MAX_MAP_ENTRIES {
                    return Err(CodecError::Invalid(
                        "ESAV map length exceeds size limit".into(),
                    ));
                }
                validate_map_keys(values)?;
                self.map_entries = self
                    .map_entries
                    .checked_add(values.len())
                    .filter(|total| *total <= MAX_TOTAL_MAP_ENTRIES)
                    .ok_or_else(|| {
                        CodecError::Invalid("ESAV map entries exceed size limit".into())
                    })?;
                self.i32(
                    i32::try_from(values.len())
                        .map_err(|_| CodecError::Invalid("ESAV map is too large".into()))?,
                );
                for (key, value) in values {
                    self.era_string(key)?;
                    self.era_string(value)?;
                }
            }
            Payload::Xml(value) => self.string(value)?,
            Payload::DataTable { schema, data } => {
                self.string(schema)?;
                self.string(data)?;
            }
        }
        Ok(())
    }

    fn section(&mut self, entries: &[Entry]) -> Result<(), CodecError> {
        self.section_iter(entries.iter())
    }

    fn section_iter<'a, I>(&mut self, entries: I) -> Result<(), CodecError>
    where
        I: Iterator<Item = &'a Entry> + Clone,
    {
        self.validate_section_iter(entries.clone())?;
        for entry in entries {
            self.entry(entry)?;
        }
        Ok(())
    }

    fn character_section(
        &mut self,
        entries: &[Entry],
        user_variables: &HashSet<String>,
    ) -> Result<(), CodecError> {
        self.validate_section(entries)?;
        let has_user_variables = entries
            .iter()
            .any(|entry| user_variables.contains(&entry.key));
        for entry in entries
            .iter()
            .filter(|entry| !user_variables.contains(&entry.key))
        {
            self.entry(entry)?;
        }
        if has_user_variables {
            self.u8(SEPARATOR);
            for entry in entries
                .iter()
                .filter(|entry| user_variables.contains(&entry.key))
            {
                self.entry(entry)?;
            }
        }
        Ok(())
    }

    fn validate_section(&mut self, entries: &[Entry]) -> Result<(), CodecError> {
        self.validate_section_iter(entries.iter())
    }

    fn validate_section_iter<'a, I>(&mut self, entries: I) -> Result<(), CodecError>
    where
        I: Iterator<Item = &'a Entry> + Clone,
    {
        let mut count = 0;
        let mut keys = HashSet::new();
        for entry in entries.clone() {
            count += 1;
            if count > MAX_ENTRIES {
                return Err(CodecError::Invalid(
                    "ESAV section exceeds entry limit".into(),
                ));
            }
            if !keys.insert((entry.key.clone(), payload_namespace(&entry.value))) {
                return Err(CodecError::Invalid(format!(
                    "ESAV section contains duplicate entry {}",
                    entry.key
                )));
            }
        }
        self.entries = self
            .entries
            .checked_add(count)
            .filter(|entries| *entries <= MAX_TOTAL_ENTRIES)
            .ok_or_else(|| {
                CodecError::Invalid("ESAV aggregate entries exceed size limit".into())
            })?;
        Ok(())
    }
}

fn flatten(coordinates: &[usize], dimensions: &[u32]) -> Option<usize> {
    if coordinates.len() != dimensions.len() {
        return None;
    }
    let mut index = 0_usize;
    for (coordinate, dimension) in coordinates.iter().zip(dimensions) {
        if *coordinate >= *dimension as usize {
            return None;
        }
        index = index
            .checked_mul(*dimension as usize)?
            .checked_add(*coordinate)?;
    }
    Some(index)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{Compression, write::GzEncoder};

    use super::{
        Document, EOA1, EOA2, EOC, EOD, EOF, Entry, EraString, GLOBAL, HEADER, HEADER_SIZE,
        INT_ARRAY, INT_VALUE, INT64, MAP, MAX_ARRAY_ELEMENTS, MAX_CHARACTERS, MAX_ENTRIES,
        MAX_MAP_ENTRIES, MAX_STRING_BYTES, MAX_TOTAL_ENTRIES, MAX_TOTAL_MAP_ENTRIES, Payload,
        Reader, SEPARATOR, STRING, VERSION, Writer, ZERO, ZERO_A1, ZERO_A2, decode, encode,
        inflate, wrap,
    };
    use crate::CodecError;
    use brera_vm::MAX_SAVE_ARRAY_TOTAL_ELEMENTS;

    #[test]
    fn reads_slot_header_without_decoding_body() {
        let document = Document {
            legacy_text: false,
            file_type: super::SLOT,
            code: 42,
            version: 7,
            description: "保存 🐈".into(),
            characters: Vec::new(),
            variables: Vec::new(),
            user_character_variables: Vec::new(),
        };
        for compressed in [false, true] {
            let bytes = encode(&document, compressed).unwrap();
            let header = super::decode_header(&bytes).unwrap();
            assert_eq!(
                (header.code, header.version, header.description),
                (42, 7, document.description.clone())
            );
            assert!(header.variables.is_empty());
        }
        let mut wrong_type = document.clone();
        wrong_type.file_type = GLOBAL;
        assert!(super::decode_header(&encode(&wrong_type, false).unwrap()).is_err());
    }

    #[test]
    fn rejects_oversized_lengths_before_allocation() {
        let cases = [
            payload_with_string_length(MAX_STRING_BYTES + 2),
            payload_with_character_count(MAX_CHARACTERS + 1),
            payload_with_array_length(MAX_ARRAY_ELEMENTS + 1),
            payload_with_map_length(MAX_MAP_ENTRIES + 1),
        ];
        for bytes in cases {
            assert!(matches!(decode(&bytes), Err(CodecError::Invalid(_))));
        }
    }

    #[test]
    fn rejects_invalid_fifth_seven_bit_length_byte() {
        let mut payload = global_prefix();
        payload.extend_from_slice(&[0; 14]);
        payload.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0x10]);
        assert!(matches!(
            decode(&raw(payload)),
            Err(CodecError::Invalid(message)) if message.contains("7-bit integer")
        ));
    }

    #[test]
    fn skips_header_data_words_for_raw_and_compressed_saves() {
        for zip in [false, true] {
            let bytes = encode(&empty_global(), zip).unwrap();
            let mut with_data = bytes[..12].to_vec();
            with_data.extend_from_slice(&1_u32.to_le_bytes());
            with_data.extend_from_slice(&0x1234_5678_u32.to_le_bytes());
            with_data.extend_from_slice(&bytes[16..]);
            assert_eq!(decode(&with_data).unwrap(), empty_global());
        }
    }

    #[test]
    fn rejects_truncated_header_data_words() {
        let bytes = encode(&empty_global(), false).unwrap();
        let mut truncated = bytes[..12].to_vec();
        truncated.extend_from_slice(&1_u32.to_le_bytes());
        assert!(matches!(
            decode(&truncated),
            Err(CodecError::Invalid(message)) if message.contains("header data")
        ));
    }

    #[test]
    fn rejects_inflated_data_beyond_limit() {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&[0; 9]).unwrap();
        let bytes = encoder.finish().unwrap();
        assert!(matches!(inflate(&bytes, 8), Err(CodecError::Invalid(_))));
    }

    #[test]
    fn rejects_trailing_raw_and_compressed_data() {
        for zip in [false, true] {
            let mut bytes = encode(&empty_global(), zip).unwrap();
            bytes.push(0);
            assert!(matches!(decode(&bytes), Err(CodecError::Invalid(_))));
        }
        for zip in [false, true] {
            let bytes = encode(&empty_global(), zip).unwrap();
            assert_eq!(decode(&bytes).unwrap(), empty_global());
        }
    }

    #[test]
    fn rejects_duplicate_map_keys_without_merging_distinct_utf16() {
        for key in [EraString::from("same"), EraString::from_utf16([0xd800])] {
            let pairs = vec![(key.clone(), "first".into()), (key, "last".into())];
            let mut document = empty_global();
            document.variables.push(Entry {
                key: "map".into(),
                value: Payload::Map(pairs.clone()),
            });
            assert!(encode(&document, false).is_err());

            let mut writer = Writer::default();
            writer.u8(GLOBAL);
            writer.i64(0);
            writer.i64(0);
            writer.string("").unwrap();
            writer.u8(EOF);
            writer.u8(MAP);
            writer.string("map").unwrap();
            writer.i32(2);
            for (key, value) in pairs {
                writer.era_string(&key).unwrap();
                writer.era_string(&value).unwrap();
            }
            writer.u8(EOF);
            for zip in [false, true] {
                let bytes = wrap(&writer.bytes, zip).unwrap();
                assert!(
                    matches!(decode(&bytes), Err(CodecError::Invalid(message)) if message.contains("duplicate keys"))
                );
            }
        }

        let mut document = empty_global();
        document.variables.push(Entry {
            key: "map".into(),
            value: Payload::Map(vec![
                (EraString::from_utf16([0xd800]), "raw".into()),
                ("�".into(), "replacement".into()),
            ]),
        });
        assert_eq!(
            decode(&encode(&document, false).unwrap()).unwrap(),
            document
        );
        document.variables[0].value = Payload::Map(vec![
            ("same".into(), "first".into()),
            (
                EraString::Utf16("same".encode_utf16().collect()),
                "last".into(),
            ),
        ]);
        assert!(encode(&document, false).is_err());
    }

    #[test]
    fn character_entries_round_trip_the_explicit_user_variable_section() {
        let document = Document {
            legacy_text: false,
            file_type: super::SLOT,
            code: 1,
            version: 1,
            description: String::new(),
            characters: vec![vec![
                Entry {
                    key: "SCORE".into(),
                    value: Payload::Int(7),
                },
                Entry {
                    key: "NAME".into(),
                    value: Payload::String("Miko".into()),
                },
            ]],
            variables: Vec::new(),
            user_character_variables: vec!["SCORE".into()],
        };
        let bytes = encode(&document, false).unwrap();
        assert!(super::unwrap(&bytes).unwrap().contains(&super::SEPARATOR));
        let decoded = decode(&bytes).unwrap();
        assert_eq!(decoded.user_character_variables, ["SCORE"]);
        assert_eq!(decoded.characters[0][0].key, "NAME");
        assert_eq!(decoded.characters[0][1].key, "SCORE");

        let mut unmarked = document;
        unmarked.user_character_variables.clear();
        assert!(
            decode(&encode(&unmarked, false).unwrap())
                .unwrap()
                .user_character_variables
                .is_empty()
        );
    }

    #[test]
    fn rejects_duplicate_user_character_classifications() {
        let mut document = empty_global();
        document.file_type = super::SLOT;
        document.user_character_variables = vec!["SCORE".into(), "SCORE".into()];
        assert!(matches!(
            encode(&document, false),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn character_classification_preserves_case_distinct_variables() {
        let mut document = empty_global();
        document.file_type = super::SLOT;
        document.characters = vec![vec![
            Entry {
                key: "CFLAG".into(),
                value: Payload::Int(7),
            },
            Entry {
                key: "cflag".into(),
                value: Payload::Int(11),
            },
        ]];
        document.user_character_variables = vec!["cflag".into()];

        let decoded = decode(&encode(&document, false).unwrap()).unwrap();
        assert_eq!(decoded.user_character_variables, ["cflag"]);
        assert_eq!(
            decoded.characters[0]
                .iter()
                .map(|entry| entry.key.as_str())
                .collect::<Vec<_>>(),
            ["CFLAG", "cflag"]
        );
    }

    #[test]
    fn rejects_conflicting_character_section_classification() {
        let mut writer = Writer::default();
        writer.u8(super::SLOT);
        writer.i64(1);
        writer.i64(1);
        writer.string("").unwrap();
        writer.i64(2);
        for separator in [false, true] {
            if separator {
                writer.u8(SEPARATOR);
            }
            writer
                .entry(&Entry {
                    key: "SCORE".into(),
                    value: Payload::Int(7),
                })
                .unwrap();
            writer.u8(EOC);
        }
        writer.u8(EOF);
        writer.u8(EOF);
        assert!(matches!(
            decode(&wrap(&writer.bytes, false).unwrap()),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn encoder_enforces_decoder_collection_limits() {
        let mut writer = Writer::default();
        let oversized_string = "a".repeat(MAX_STRING_BYTES / 2 + 1);
        assert!(matches!(
            writer.string(&oversized_string),
            Err(CodecError::Invalid(_))
        ));
        assert!(matches!(
            writer.dimensions(&[0, (MAX_ARRAY_ELEMENTS + 1) as u32], 0),
            Err(CodecError::Invalid(_))
        ));
        assert!(writer.dimensions(&[0], 0).is_ok());
        assert!(writer.dimensions(&[1], 1).is_ok());

        let entries = vec![
            Entry {
                key: String::new(),
                value: Payload::Int(0),
            };
            MAX_ENTRIES + 1
        ];
        assert!(matches!(
            writer.section(&entries),
            Err(CodecError::Invalid(_))
        ));

        let map = vec![(EraString::new(), EraString::new()); MAX_MAP_ENTRIES + 1];
        assert!(matches!(
            writer.entry(&Entry {
                key: String::new(),
                value: Payload::Map(map),
            }),
            Err(CodecError::Invalid(_))
        ));

        let mut document = empty_global();
        document.file_type = super::SLOT;
        document.characters = vec![Vec::new(); MAX_CHARACTERS + 1];
        assert!(matches!(
            encode(&document, false),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn zero_array_dimensions_round_trip_without_values() {
        for dimensions in [
            vec![0],
            vec![0, 2],
            vec![2, 0],
            vec![0, 2, 3],
            vec![2, 0, 3],
            vec![2, 3, 0],
            vec![MAX_ARRAY_ELEMENTS as u32, MAX_ARRAY_ELEMENTS as u32, 0],
        ] {
            for value in [
                Payload::IntArray {
                    dimensions: dimensions.clone(),
                    values: Vec::new(),
                },
                Payload::StringArray {
                    dimensions: dimensions.clone(),
                    values: Vec::new(),
                },
            ] {
                let document = array_document(value);
                assert_eq!(
                    decode(&encode(&document, false).unwrap()).unwrap(),
                    document
                );
            }
        }
    }

    #[test]
    fn rejects_duplicate_entry_names() {
        let mut document = empty_global();
        document.variables = vec![
            Entry {
                key: "DUP".into(),
                value: Payload::Int(1),
            },
            Entry {
                key: "DUP".into(),
                value: Payload::Int(2),
            },
        ];
        assert!(matches!(
            encode(&document, false),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn limits_aggregate_array_elements_before_allocation() {
        let mut reader = Reader::new(&[]);
        reader.array_elements = MAX_SAVE_ARRAY_TOTAL_ELEMENTS - 1;
        reader.reserve_array_elements(1).unwrap();
        assert!(matches!(
            reader.reserve_array_elements(1),
            Err(CodecError::Invalid(_))
        ));

        let mut writer = Writer {
            array_elements: MAX_SAVE_ARRAY_TOTAL_ELEMENTS,
            ..Writer::default()
        };
        assert!(matches!(
            writer.dimensions(&[1], 1),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn limits_aggregate_map_entries_before_allocation() {
        let mut reader = Reader::new(&[]);
        reader.map_entries = MAX_TOTAL_MAP_ENTRIES - 1;
        reader.reserve_map_entries(1).unwrap();
        assert!(matches!(
            reader.reserve_map_entries(1),
            Err(CodecError::Invalid(_))
        ));

        let mut writer = Writer {
            map_entries: MAX_TOTAL_MAP_ENTRIES,
            ..Writer::default()
        };
        assert!(matches!(
            writer.entry(&Entry {
                key: String::new(),
                value: Payload::Map(vec![(EraString::new(), EraString::new())]),
            }),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn limits_entries_across_sections() {
        let mut reader = Reader::new(&[INT_VALUE, 0, 0, EOC]);
        reader.entries = MAX_TOTAL_ENTRIES;
        assert!(matches!(reader.section(EOC), Err(CodecError::Invalid(_))));

        let mut writer = Writer {
            entries: MAX_TOTAL_ENTRIES,
            ..Writer::default()
        };
        assert!(matches!(
            writer.section(&[Entry {
                key: String::new(),
                value: Payload::Int(0),
            }]),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_sparse_runs_past_array_dimensions() {
        let mut payload = vec![GLOBAL];
        payload.extend_from_slice(&0_i64.to_le_bytes());
        payload.extend_from_slice(&0_i64.to_le_bytes());
        payload.push(0);
        payload.extend_from_slice(&[INT_ARRAY, 0]);
        payload.extend_from_slice(&1_i32.to_le_bytes());
        payload.extend_from_slice(&[ZERO, 2, EOD, EOF, EOF]);
        assert!(matches!(decode(&raw(payload)), Err(CodecError::Invalid(_))));
    }

    #[test]
    fn decodes_large_sparse_arrays_without_dense_allocation() {
        let mut payload = global_prefix();
        payload.extend_from_slice(&[0; 15]);
        payload.extend_from_slice(&[INT_ARRAY, 0]);
        payload.extend_from_slice(&(MAX_ARRAY_ELEMENTS as i32).to_le_bytes());
        payload.push(ZERO);
        payload.push(super::INT32);
        payload.extend_from_slice(&((MAX_ARRAY_ELEMENTS - 1) as i32).to_le_bytes());
        payload.push(7);
        payload.extend_from_slice(&[EOD, EOF, EOF]);
        let document = decode(&raw(payload)).unwrap_or_else(|error| panic!("{error:?}"));
        assert!(matches!(
            &document.variables[0].value,
            Payload::SparseIntArray {
                dimensions,
                default: 0,
                values,
            } if dimensions == &vec![MAX_ARRAY_ELEMENTS as u32]
                && values == &vec![(MAX_ARRAY_ELEMENTS as u32 - 1, 7)]
        ));
    }

    #[test]
    fn decodes_large_sparse_string_arrays_without_dense_allocation() {
        let mut payload = global_prefix();
        payload.extend_from_slice(&[0; 15]);
        payload.extend_from_slice(&[super::STR_ARRAY, 0]);
        payload.extend_from_slice(&(MAX_ARRAY_ELEMENTS as i32).to_le_bytes());
        payload.push(ZERO);
        payload.push(super::INT32);
        payload.extend_from_slice(&((MAX_ARRAY_ELEMENTS - 1) as i32).to_le_bytes());
        payload.extend_from_slice(&[STRING, 2, b'x', 0, EOD, EOF, EOF]);
        let document = decode(&raw(payload)).unwrap();
        assert!(matches!(
            &document.variables[0].value,
            Payload::SparseStringArray {
                dimensions,
                default,
                values,
            } if dimensions == &vec![MAX_ARRAY_ELEMENTS as u32]
                && default.is_empty()
                && values == &vec![(MAX_ARRAY_ELEMENTS as u32 - 1, "x".into())]
        ));
    }

    #[test]
    fn sparse_character_sized_arrays_stay_sparse_after_game_conversion() {
        let document = array_document(Payload::SparseStringArray {
            dimensions: vec![1_000_000],
            default: String::new(),
            values: vec![(999_999, "x".into())],
        });
        let bytes = encode(&document, true).unwrap();
        let decoded = decode(&bytes).unwrap();
        assert_eq!(decoded, document);
        let save = crate::game::document_to_save(decoded).unwrap();
        assert!(matches!(
            &save.variables[0].value,
            brera_vm::SavePayload::SparseStringArray { dimensions, default, values, .. }
                if dimensions == &[1_000_000] && default.is_empty()
                    && values.len() == 1 && values[0].0 == 999_999 && values[0].1.as_str() == Some("x")
        ));
    }

    #[test]
    fn sparse_decoding_discards_explicit_default_strings() {
        let mut payload = global_prefix();
        payload.extend_from_slice(&[0; 15]);
        payload.extend_from_slice(&[super::STR_ARRAY, 0]);
        payload.extend_from_slice(&5_000_i32.to_le_bytes());
        payload.extend_from_slice(&[STRING, 0, EOD, EOF, EOF]);
        let decoded = decode(&raw(payload)).unwrap();
        assert!(matches!(
            &decoded.variables[0].value,
            Payload::SparseStringArray { dimensions, default, values }
                if dimensions == &[5_000] && default.is_empty() && values.is_empty()
        ));
        assert!(crate::game::document_to_save(decoded).is_ok());
    }

    #[test]
    fn zero_arrays_omit_all_trailing_structure_for_both_shapes() {
        for dimensions in [vec![1, 1, 1_000_000], vec![1_000_000, 1, 1]] {
            let mut writer = Writer::default();
            writer
                .sparse_array_values(&dimensions, 0_i64, &[], |writer, value| {
                    writer.compressed_int(*value);
                    Ok(())
                })
                .unwrap();
            assert_eq!(writer.bytes, [EOD]);
            let mut document = array_document(Payload::Int(0));
            document.variables = (0..70)
                .map(|index| Entry {
                    key: format!("GRID{index}"),
                    value: Payload::SparseIntArray {
                        dimensions: dimensions.clone(),
                        default: 0,
                        values: vec![],
                    },
                })
                .collect();
            let encoded = encode(&document, true).unwrap();
            assert!(encoded.len() < 4096);
        }
    }

    #[test]
    fn nonzero_cells_after_empty_rows_and_planes_round_trip() {
        for (dimensions, indices) in [
            (vec![4, 4], vec![1_usize, 9, 15]),
            (vec![4, 3, 4], vec![1_usize, 9, 28, 46]),
        ] {
            let length = dimensions.iter().product::<u32>() as usize;
            let mut values = vec![0; length];
            for (index, position) in indices.iter().enumerate() {
                values[*position] = index as i64 + 1;
            }
            let sparse = array_document(Payload::SparseIntArray {
                dimensions: dimensions.clone(),
                default: 0,
                values: indices
                    .iter()
                    .map(|index| (*index as u32, values[*index]))
                    .collect(),
            });
            let document = array_document(Payload::IntArray { dimensions, values });
            let encoded = encode(&document, false).unwrap();
            assert_eq!(encode(&sparse, false).unwrap(), encoded);
            assert_eq!(decode(&encoded).unwrap(), document);
        }
    }

    #[test]
    fn closes_populated_axes_before_empty_runs() {
        for (dimensions, values, expected) in [
            (
                vec![5, 1],
                vec![(0, 7), (4, 9)],
                vec![7, EOA1, ZERO_A1, 3, 9, EOD],
            ),
            (
                vec![5, 1],
                vec![(2, 7), (4, 9)],
                vec![ZERO_A1, 2, 7, EOA1, EOA1, 9, EOD],
            ),
            (
                vec![2, 5, 1],
                vec![(0, 7), (4, 9)],
                vec![7, EOA1, ZERO_A1, 3, 9, EOD],
            ),
            (
                vec![5, 1, 1],
                vec![(0, 7), (4, 9)],
                vec![7, EOA2, ZERO_A2, 3, 9, EOD],
            ),
            (
                vec![4, 4, 3],
                vec![(1, 7), (9, 8), (44, 9)],
                vec![
                    ZERO, 1, 7, EOA1, ZERO_A1, 2, 8, EOA2, ZERO_A2, 2, ZERO_A1, 2, ZERO, 2, 9, EOD,
                ],
            ),
            (vec![4, 1], vec![(1, 7)], vec![EOA1, 7, EOD]),
        ] {
            let mut writer = Writer::default();
            writer
                .sparse_array_values(&dimensions, 0_i64, &values, |writer, value| {
                    writer.compressed_int(*value);
                    Ok(())
                })
                .unwrap();
            assert_eq!(writer.bytes, expected, "dimensions: {dimensions:?}");
        }
    }

    #[test]
    fn dense_and_sparse_array_encodings_are_identical() {
        for (dimensions, values) in [
            (vec![3], vec![0, 7, 0]),
            (vec![2, 3], vec![0, 7, 0, -2, 0, 0]),
            (vec![2, 2, 2], vec![0, 7, 0, -2, 0, 0, 0, 0]),
        ] {
            let sparse = values
                .iter()
                .enumerate()
                .filter_map(|(index, value)| (*value != 0).then_some((index as u32, *value)))
                .collect();
            let dense_document = array_document(Payload::IntArray {
                dimensions: dimensions.clone(),
                values,
            });
            let sparse_document = array_document(Payload::SparseIntArray {
                dimensions,
                default: 0,
                values: sparse,
            });
            assert_eq!(
                encode(&dense_document, false).unwrap(),
                encode(&sparse_document, false).unwrap()
            );
        }

        let dense_document = array_document(Payload::IntArray {
            dimensions: vec![3],
            values: vec![7, 2, 7],
        });
        let sparse_document = array_document(Payload::SparseIntArray {
            dimensions: vec![3],
            default: 7,
            values: vec![(1, 2)],
        });
        assert_eq!(
            encode(&dense_document, false).unwrap(),
            encode(&sparse_document, false).unwrap()
        );

        let dimensions = vec![2, 2, 2];
        let values = vec![
            "base".to_owned(),
            "actual".to_owned(),
            "base".to_owned(),
            "base".to_owned(),
            "base".to_owned(),
            "base".to_owned(),
            "last".to_owned(),
            "base".to_owned(),
        ];
        let sparse = values
            .iter()
            .enumerate()
            .filter_map(|(index, value)| (value != "base").then_some((index as u32, value.clone())))
            .collect();
        let dense_document = array_document(Payload::StringArray {
            dimensions: dimensions.clone(),
            values,
        });
        let sparse_document = array_document(Payload::SparseStringArray {
            dimensions,
            default: "base".into(),
            values: sparse,
        });
        assert_eq!(
            encode(&dense_document, false).unwrap(),
            encode(&sparse_document, false).unwrap()
        );
    }

    #[test]
    fn rejects_invalid_sparse_array_order_and_duplicates() {
        for values in [vec![(2, 1), (1, 2)], vec![(1, 1), (1, 2)], vec![(3, 1)]] {
            let document = array_document(Payload::SparseIntArray {
                dimensions: vec![3],
                default: 0,
                values,
            });
            assert!(matches!(
                encode(&document, false),
                Err(CodecError::Invalid(_))
            ));
        }
    }

    fn array_document(value: Payload) -> Document {
        Document {
            legacy_text: false,
            file_type: GLOBAL,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![Entry {
                key: "ARRAY".into(),
                value,
            }],
            user_character_variables: Vec::new(),
        }
    }

    fn empty_global() -> Document {
        Document {
            legacy_text: false,
            file_type: GLOBAL,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: Vec::new(),
            user_character_variables: Vec::new(),
        }
    }

    fn raw(payload: Vec<u8>) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_SIZE + payload.len());
        bytes.extend_from_slice(&HEADER.to_le_bytes());
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&payload);
        bytes
    }

    fn global_prefix() -> Vec<u8> {
        vec![GLOBAL, 0, 0]
    }

    fn payload_with_string_length(length: usize) -> Vec<u8> {
        let mut payload = global_prefix();
        seven_bit(&mut payload, length);
        raw(payload)
    }

    fn payload_with_character_count(count: usize) -> Vec<u8> {
        let mut payload = vec![0, 0, 0, 0, INT64];
        payload.extend_from_slice(&(count as i64).to_le_bytes());
        raw(payload)
    }

    fn payload_with_array_length(length: usize) -> Vec<u8> {
        let mut payload = global_prefix();
        payload.extend_from_slice(&[INT_ARRAY, 0]);
        payload.extend_from_slice(&(length as i32).to_le_bytes());
        raw(payload)
    }

    fn payload_with_map_length(length: usize) -> Vec<u8> {
        let mut payload = global_prefix();
        payload.extend_from_slice(&[MAP, 0]);
        payload.extend_from_slice(&(length as i32).to_le_bytes());
        raw(payload)
    }

    fn seven_bit(output: &mut Vec<u8>, mut value: usize) {
        while value >= 0x80 {
            output.push((value as u8 & 0x7f) | 0x80);
            value >>= 7;
        }
        output.push(value as u8);
    }
}
