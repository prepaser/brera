#![forbid(unsafe_code)]

use std::io::Cursor;

use serde::{Serialize, de::DeserializeOwned};
use thiserror::Error;

pub(crate) const MAX_COMPRESSED_SAVE_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_INFLATED_SAVE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("MessagePack encode failed: {0}")]
    Encode(#[from] rmp_serde::encode::Error),
    #[error("MessagePack decode failed: {0}")]
    Decode(#[from] rmp_serde::decode::Error),
    #[error("unsupported save format: {0}")]
    Unsupported(&'static str),
    #[error("invalid save format: {0}")]
    Invalid(String),
    #[error("save compression failed: {0}")]
    Io(#[from] std::io::Error),
}

pub fn encode_packet<T: Serialize>(value: &T) -> Result<Vec<u8>, CodecError> {
    Ok(rmp_serde::to_vec_named(value)?)
}

pub fn decode_packet<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, CodecError> {
    let mut decoder = rmp_serde::Deserializer::new(Cursor::new(bytes));
    let value = serde::Deserialize::deserialize(&mut decoder)?;
    if decoder.position() != bytes.len() as u64 {
        return Err(CodecError::Invalid(
            "MessagePack packet has trailing data".into(),
        ));
    }
    Ok(value)
}

pub fn decode_packet_borrowed<'de, T: serde::Deserialize<'de>>(
    bytes: &'de [u8],
) -> Result<T, CodecError> {
    use serde::de::{Deserializer, Visitor};

    struct End;
    impl<'de> Visitor<'de> for End {
        type Value = ();

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("the end of a MessagePack packet")
        }
    }

    let mut decoder = rmp_serde::Deserializer::from_read_ref(bytes);
    let value = T::deserialize(&mut decoder)?;
    // An option reads one marker before invoking its visitor, so it detects any trailing byte.
    match (&mut decoder).deserialize_option(End) {
        Err(rmp_serde::decode::Error::InvalidMarkerRead(error))
            if error.kind() == std::io::ErrorKind::UnexpectedEof =>
        {
            Ok(value)
        }
        _ => Err(CodecError::Invalid(
            "MessagePack packet has trailing data".into(),
        )),
    }
}

pub mod esav;
pub mod legacy_text;
pub mod project;
pub mod translation;

fn sparse_decode_worthwhile(length: usize, stored: usize, character: bool) -> bool {
    (character || length >= 4_096) && stored.saturating_mul(4) < length
}

pub mod dat {
    use super::{CodecError, esav};

    pub fn decode(bytes: &[u8]) -> Result<esav::Document, CodecError> {
        let document = esav::decode(bytes)?;
        if !matches!(document.file_type, esav::VAR | esav::CHAR_VAR) {
            return Err(CodecError::Invalid("ESAV is not a DAT file".into()));
        }
        Ok(document)
    }

    pub fn encode(document: &esav::Document, zip: bool) -> Result<Vec<u8>, CodecError> {
        if !matches!(document.file_type, esav::VAR | esav::CHAR_VAR) {
            return Err(CodecError::Invalid(
                "DAT file type must be VAR or CHAR_VAR".into(),
            ));
        }
        esav::encode(document, zip)
    }
}

pub mod rsav {
    use std::io::{Read, Write};

    use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
    use rmpv::Value;

    use super::{
        CodecError, MAX_COMPRESSED_SAVE_BYTES, MAX_INFLATED_SAVE_BYTES, decode_packet,
        encode_packet,
    };

    const MAGIC: &[u8; 4] = &[0x01, 0x02, 0xff, 0xfe];
    const HEADER_SIZE: usize = 16;
    const GAME_BODY_KEYS: [&str; 4] =
        ["character_len", "rand_seed", "variables", "local_variables"];
    const GLOBAL_BODY_KEYS: [&str; 2] = ["variables", "local_variables"];

    #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Document {
        pub code: u32,
        pub version: u32,
        pub description: String,
        pub body: Value,
    }

    pub fn decode(bytes: &[u8]) -> Result<Document, CodecError> {
        let raw = if bytes.starts_with(&[0x1f, 0x8b]) {
            if bytes.len() > MAX_COMPRESSED_SAVE_BYTES {
                return Err(CodecError::Invalid(
                    "compressed rsav input exceeds size limit".into(),
                ));
            }
            inflate(bytes, MAX_INFLATED_SAVE_BYTES)?
        } else {
            if bytes.len() > MAX_INFLATED_SAVE_BYTES {
                return Err(CodecError::Invalid("rsav input exceeds size limit".into()));
            }
            copy_bytes(bytes)?
        };
        if raw.len() < HEADER_SIZE || &raw[..MAGIC.len()] != MAGIC {
            return Err(CodecError::Invalid("invalid rsav magic".into()));
        }
        let code = u32::from_le_bytes(raw[4..8].try_into().unwrap());
        let version = u32::from_le_bytes(raw[8..12].try_into().unwrap());
        let description_len = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;
        let body_start = HEADER_SIZE
            .checked_add(description_len)
            .ok_or_else(|| CodecError::Invalid("rsav description length overflow".into()))?;
        if body_start > raw.len() {
            return Err(CodecError::Invalid(
                "rsav description extends past end of file".into(),
            ));
        }
        let description = std::str::from_utf8(&raw[HEADER_SIZE..body_start])
            .map_err(|_| CodecError::Invalid("rsav description is not UTF-8".into()))?
            .to_owned();
        super::quick::validate_messagepack_structure(&raw[body_start..])?;
        let body = normalize_body(decode_packet(&raw[body_start..])?)?;
        Ok(Document {
            code,
            version,
            description,
            body,
        })
    }

    fn copy_bytes(bytes: &[u8]) -> Result<Vec<u8>, CodecError> {
        let mut output = Vec::new();
        output
            .try_reserve_exact(bytes.len())
            .map_err(|_| CodecError::Invalid("rsav payload allocation failed".into()))?;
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
                        "compressed rsav input has trailing data".into(),
                    ));
                }
                return Ok(output);
            }
            let length = output
                .len()
                .checked_add(count)
                .filter(|length| *length <= limit)
                .ok_or_else(|| {
                    CodecError::Invalid("rsav inflated payload exceeds size limit".into())
                })?;
            output
                .try_reserve(length - output.len())
                .map_err(|_| CodecError::Invalid("rsav payload allocation failed".into()))?;
            output.extend_from_slice(&buffer[..count]);
        }
    }

    pub fn encode(document: &Document, gzip: bool) -> Result<Vec<u8>, CodecError> {
        let description = document.description.as_bytes();
        let description_len = u32::try_from(description.len())
            .map_err(|_| CodecError::Invalid("rsav description is too large".into()))?;
        super::quick::validate_messagepack_value(&document.body)?;
        let canonical = canonical_body(&document.body)?;
        let body = encode_packet(&canonical)?;
        super::quick::validate_messagepack_structure(&body)?;
        let mut raw = Vec::with_capacity(HEADER_SIZE + description.len() + body.len());
        raw.extend_from_slice(MAGIC);
        raw.extend_from_slice(&document.code.to_le_bytes());
        raw.extend_from_slice(&document.version.to_le_bytes());
        raw.extend_from_slice(&description_len.to_le_bytes());
        raw.extend_from_slice(description);
        raw.extend_from_slice(&body);
        if raw.len() > MAX_INFLATED_SAVE_BYTES {
            return Err(CodecError::Invalid(
                "rsav payload exceeds size limit".into(),
            ));
        }
        if !gzip {
            return Ok(raw);
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&raw)?;
        let encoded = encoder.finish()?;
        if encoded.len() > MAX_COMPRESSED_SAVE_BYTES {
            return Err(CodecError::Invalid(
                "compressed rsav output exceeds size limit".into(),
            ));
        }
        Ok(encoded)
    }

    fn normalize_body(body: Value) -> Result<Value, CodecError> {
        let Value::Array(values) = body else {
            return Err(CodecError::Invalid("rsav body must be a tuple".into()));
        };
        let keys = match values.len() {
            2 => GLOBAL_BODY_KEYS.as_slice(),
            4 => GAME_BODY_KEYS.as_slice(),
            _ => {
                return Err(CodecError::Invalid(
                    "rsav canonical tuple must contain 2 or 4 fields".into(),
                ));
            }
        };
        Ok(Value::Map(
            keys.iter()
                .zip(values)
                .map(|(key, value)| (Value::from(*key), value))
                .collect(),
        ))
    }

    fn canonical_body(body: &Value) -> Result<Value, CodecError> {
        if let Value::Array(values) = body {
            return match values.len() {
                2 | 4 => Ok(body.clone()),
                _ => Err(CodecError::Invalid(
                    "rsav canonical tuple must contain 2 or 4 fields".into(),
                )),
            };
        }
        let Some(entries) = body.as_map() else {
            return Err(CodecError::Invalid(
                "rsav body must be a tuple or a game/global record".into(),
            ));
        };
        for keys in [GAME_BODY_KEYS.as_slice(), GLOBAL_BODY_KEYS.as_slice()] {
            if entries.len() != keys.len() {
                continue;
            }
            let values = keys
                .iter()
                .map(|key| {
                    entries
                        .iter()
                        .find(|(candidate, _)| candidate.as_str() == Some(*key))
                        .map(|(_, value)| value.clone())
                })
                .collect::<Option<Vec<_>>>();
            if let Some(values) = values {
                return Ok(Value::Array(values));
            }
        }
        Err(CodecError::Invalid(
            "rsav body must be a game/global record".into(),
        ))
    }

    #[cfg(test)]
    mod tests {
        use std::io::Write;

        use flate2::{Compression, write::GzEncoder};

        use super::{Document, decode, encode, inflate};
        use crate::CodecError;
        use rmpv::Value;

        #[test]
        fn rejects_inflated_data_beyond_limit() {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(&[0; 9]).unwrap();
            let bytes = encoder.finish().unwrap();
            assert!(matches!(inflate(&bytes, 8), Err(CodecError::Invalid(_))));
        }

        #[test]
        fn rejects_oversized_messagepack_structures_before_deserialization() {
            let mut bytes = vec![0x01, 0x02, 0xff, 0xfe];
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&[0x92, 0xdd, 0x00, 0x0f, 0x42, 0x41]);
            assert!(matches!(decode(&bytes), Err(CodecError::Invalid(_))));
        }

        #[test]
        fn rejects_deep_values_before_messagepack_serialization() {
            let mut value = Value::from(0);
            for _ in 0..65 {
                value = Value::Array(vec![value]);
            }
            let document = Document {
                code: 0,
                version: 0,
                description: String::new(),
                body: Value::Map(vec![(Value::from("x"), value)]),
            };
            assert!(matches!(
                encode(&document, false),
                Err(CodecError::Invalid(_))
            ));
        }
    }
}

pub mod quick {
    use brera_vm::VmSnapshot;
    use rmpv::Value;
    use std::io::{self, Write};

    use super::{CodecError, decode_packet};

    const MAGIC: &[u8; 8] = b"BRERAQ1\0";
    pub const MAX_QUICK_SAVE_BYTES: usize = 64 * 1024 * 1024;
    const MAX_MESSAGEPACK_DEPTH: usize = 64;
    // VM snapshot budgets cap independently allocated collections at one million entries.
    const MAX_MESSAGEPACK_CONTAINER_ITEMS: usize = 1_000_000;
    // Accommodate ten million table cells plus the remaining bounded snapshot collections.
    const MAX_MESSAGEPACK_ALLOCATION_ITEMS: usize = MAX_MESSAGEPACK_CONTAINER_ITEMS * 16;

    pub fn encode(snapshot: &VmSnapshot) -> Result<Vec<u8>, CodecError> {
        encode_with_limit(snapshot, MAX_QUICK_SAVE_BYTES, MAGIC)
    }

    pub fn encode_vm(vm: &brera_vm::Vm) -> Result<Vec<u8>, CodecError> {
        encode_with_limit(&vm.snapshot_view(), MAX_QUICK_SAVE_BYTES, MAGIC)
    }

    fn encode_with_limit<T: serde::Serialize>(
        value: &T,
        limit: usize,
        magic: &[u8; 8],
    ) -> Result<Vec<u8>, CodecError> {
        let mut writer = BoundedWriter::new(limit, magic);
        if let Err(error) = rmp_serde::encode::write_named(&mut writer, value) {
            if writer.exceeded_limit() {
                return Err(CodecError::Invalid("quick save exceeds size limit".into()));
            }
            return Err(CodecError::Encode(error));
        }
        let output = writer.into_inner();
        validate_messagepack_structure(&output[magic.len()..])?;
        Ok(output)
    }

    struct BoundedWriter {
        output: Vec<u8>,
        limit: usize,
        exceeded: bool,
    }

    impl BoundedWriter {
        fn new(limit: usize, magic: &[u8; 8]) -> Self {
            assert!(limit >= magic.len());
            let mut output = Vec::with_capacity(magic.len());
            output.extend_from_slice(magic);
            Self {
                output,
                limit,
                exceeded: false,
            }
        }

        fn exceeded_limit(&self) -> bool {
            self.exceeded
        }

        fn into_inner(self) -> Vec<u8> {
            self.output
        }
    }

    impl Write for BoundedWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let available = self.limit.saturating_sub(self.output.len());
            if bytes.len() > available {
                self.exceeded = true;
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "quick save exceeds size limit",
                ));
            }
            let length = self.output.len() + bytes.len();
            if length > self.output.capacity() {
                let target = self
                    .output
                    .capacity()
                    .saturating_mul(2)
                    .max(length)
                    .min(self.limit);
                self.output
                    .try_reserve_exact(target - self.output.len())
                    .map_err(|_| io::ErrorKind::OutOfMemory)?;
            }
            self.output.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<VmSnapshot, CodecError> {
        if bytes.len() > MAX_QUICK_SAVE_BYTES {
            return Err(CodecError::Invalid("quick save exceeds size limit".into()));
        }
        let payload = bytes
            .strip_prefix(MAGIC.as_slice())
            .ok_or(CodecError::Unsupported("invalid Brera quick save header"))?;
        validate_messagepack_structure(payload)?;
        decode_packet(payload)
    }

    pub(super) fn validate_messagepack_structure(bytes: &[u8]) -> Result<(), CodecError> {
        let mut offset = 0;
        let mut allocation_items = 0_usize;
        let mut remaining = vec![1_usize];
        while let Some(count) = remaining.last_mut() {
            if *count == 0 {
                remaining.pop();
                continue;
            }
            *count -= 1;
            let marker = take_u8(bytes, &mut offset)?;
            let children = match marker {
                0x00..=0x7f
                | 0xc0
                | 0xc2
                | 0xc3
                | 0xcc
                | 0xcd
                | 0xce
                | 0xcf
                | 0xd0
                | 0xd1
                | 0xd2
                | 0xd3
                | 0xe0..=0xff => {
                    if let Some(width) = scalar_width(marker) {
                        skip(bytes, &mut offset, width)?;
                    }
                    None
                }
                0x80..=0x8f => map_children(usize::from(marker & 0x0f), &mut allocation_items)?,
                0x90..=0x9f => array_children(usize::from(marker & 0x0f), &mut allocation_items)?,
                0xa0..=0xbf => {
                    skip(bytes, &mut offset, usize::from(marker & 0x1f))?;
                    None
                }
                0xc1 => return Err(invalid_structure()),
                0xc4 => bytes_width(bytes, &mut offset, 1)?,
                0xc5 => bytes_width(bytes, &mut offset, 2)?,
                0xc6 => bytes_width(bytes, &mut offset, 4)?,
                0xc7 => extension_width(bytes, &mut offset, 1)?,
                0xc8 => extension_width(bytes, &mut offset, 2)?,
                0xc9 => extension_width(bytes, &mut offset, 4)?,
                0xca => {
                    skip(bytes, &mut offset, 4)?;
                    None
                }
                0xcb => {
                    skip(bytes, &mut offset, 8)?;
                    None
                }
                0xd4 => fixed_extension_width(bytes, &mut offset, 1)?,
                0xd5 => fixed_extension_width(bytes, &mut offset, 2)?,
                0xd6 => fixed_extension_width(bytes, &mut offset, 4)?,
                0xd7 => fixed_extension_width(bytes, &mut offset, 8)?,
                0xd8 => fixed_extension_width(bytes, &mut offset, 16)?,
                0xd9 => bytes_width(bytes, &mut offset, 1)?,
                0xda => bytes_width(bytes, &mut offset, 2)?,
                0xdb => bytes_width(bytes, &mut offset, 4)?,
                0xdc => array_children(read_width(bytes, &mut offset, 2)?, &mut allocation_items)?,
                0xdd => array_children(read_width(bytes, &mut offset, 4)?, &mut allocation_items)?,
                0xde => map_children(read_width(bytes, &mut offset, 2)?, &mut allocation_items)?,
                0xdf => map_children(read_width(bytes, &mut offset, 4)?, &mut allocation_items)?,
            };
            if let Some(children) = children
                && children != 0
            {
                if remaining.len() >= MAX_MESSAGEPACK_DEPTH {
                    return Err(invalid_structure());
                }
                remaining.push(children);
            }
        }
        if offset != bytes.len() {
            return Err(invalid_structure());
        }
        Ok(())
    }

    pub(super) fn validate_messagepack_value(value: &Value) -> Result<(), CodecError> {
        let mut allocation_items = 0_usize;
        let mut remaining = vec![(value, 1_usize)];
        while let Some((value, depth)) = remaining.pop() {
            match value {
                Value::Array(values) => {
                    reserve_container_items(values.len(), &mut allocation_items)?;
                    reserve_value_children(&mut remaining, values.len(), depth)?;
                    remaining.extend(values.iter().rev().map(|value| (value, depth + 1)));
                }
                Value::Map(values) => {
                    reserve_container_items(values.len(), &mut allocation_items)?;
                    let children = values.len().checked_mul(2).ok_or_else(invalid_structure)?;
                    reserve_value_children(&mut remaining, children, depth)?;
                    for (key, value) in values.iter().rev() {
                        remaining.push((value, depth + 1));
                        remaining.push((key, depth + 1));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn reserve_value_children(
        remaining: &mut Vec<(&Value, usize)>,
        children: usize,
        depth: usize,
    ) -> Result<(), CodecError> {
        if children == 0 {
            return Ok(());
        }
        if depth >= MAX_MESSAGEPACK_DEPTH {
            return Err(invalid_structure());
        }
        remaining
            .try_reserve(children)
            .map_err(|_| invalid_structure())
    }

    fn scalar_width(marker: u8) -> Option<usize> {
        match marker {
            0xcc | 0xd0 => Some(1),
            0xcd | 0xd1 => Some(2),
            0xce | 0xd2 => Some(4),
            0xcf | 0xd3 => Some(8),
            _ => None,
        }
    }

    fn array_children(
        count: usize,
        allocation_items: &mut usize,
    ) -> Result<Option<usize>, CodecError> {
        reserve_container_items(count, allocation_items)?;
        Ok(Some(count))
    }

    fn map_children(
        count: usize,
        allocation_items: &mut usize,
    ) -> Result<Option<usize>, CodecError> {
        reserve_container_items(count, allocation_items)?;
        count.checked_mul(2).map(Some).ok_or_else(invalid_structure)
    }

    fn reserve_container_items(
        count: usize,
        allocation_items: &mut usize,
    ) -> Result<(), CodecError> {
        if count > MAX_MESSAGEPACK_CONTAINER_ITEMS {
            return Err(invalid_structure());
        }
        *allocation_items = allocation_items
            .checked_add(count)
            .filter(|count| *count <= MAX_MESSAGEPACK_ALLOCATION_ITEMS)
            .ok_or_else(invalid_structure)?;
        Ok(())
    }

    fn bytes_width(
        bytes: &[u8],
        offset: &mut usize,
        width: usize,
    ) -> Result<Option<usize>, CodecError> {
        let length = read_width(bytes, offset, width)?;
        skip(bytes, offset, length)?;
        Ok(None)
    }

    fn extension_width(
        bytes: &[u8],
        offset: &mut usize,
        width: usize,
    ) -> Result<Option<usize>, CodecError> {
        let length = read_width(bytes, offset, width)?;
        skip(bytes, offset, 1)?;
        skip(bytes, offset, length)?;
        Ok(None)
    }

    fn fixed_extension_width(
        bytes: &[u8],
        offset: &mut usize,
        length: usize,
    ) -> Result<Option<usize>, CodecError> {
        skip(bytes, offset, 1)?;
        skip(bytes, offset, length)?;
        Ok(None)
    }

    fn read_width(bytes: &[u8], offset: &mut usize, width: usize) -> Result<usize, CodecError> {
        let value = bytes
            .get(*offset..offset.checked_add(width).ok_or_else(invalid_structure)?)
            .ok_or_else(invalid_structure)?;
        *offset += width;
        Ok(value
            .iter()
            .fold(0_usize, |value, byte| (value << 8) | usize::from(*byte)))
    }

    fn take_u8(bytes: &[u8], offset: &mut usize) -> Result<u8, CodecError> {
        let value = *bytes.get(*offset).ok_or_else(invalid_structure)?;
        *offset += 1;
        Ok(value)
    }

    fn skip(bytes: &[u8], offset: &mut usize, length: usize) -> Result<(), CodecError> {
        *offset = offset
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(invalid_structure)?;
        Ok(())
    }

    fn invalid_structure() -> CodecError {
        CodecError::Invalid("quick save MessagePack structure exceeds limits".into())
    }

    #[cfg(test)]
    mod tests {
        use std::io::Write;

        use super::{BoundedWriter, MAGIC, validate_messagepack_structure};

        #[test]
        fn partial_array_larger_than_packet_container_round_trips() {
            let payload = brera_vm::SavePayload::LegacyIntArray {
                dimensions: vec![1, 1_000_001],
                rows: vec![brera_vm::LegacyIntRow {
                    coordinates: vec![0],
                    values: vec![0; 1_000_001],
                }],
            };
            let bytes = rmp_serde::to_vec_named(&payload).unwrap();
            validate_messagepack_structure(&bytes).unwrap();
            assert_eq!(
                rmp_serde::from_slice::<brera_vm::SavePayload>(&bytes).unwrap(),
                payload
            );
        }

        #[test]
        fn writer_keeps_the_magic_prefix_and_rejects_the_first_byte_over_limit() {
            let limit = MAGIC.len() + 3;
            let mut writer = BoundedWriter::new(limit, MAGIC);
            writer.write_all(&[1, 2, 3]).unwrap();
            assert_eq!(writer.output, [MAGIC.as_slice(), &[1, 2, 3]].concat());
            let error = writer.write(&[4]).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::WriteZero);
            assert!(writer.exceeded_limit());
            assert_eq!(writer.output.len(), limit);
        }

        #[test]
        fn writer_grows_in_bounded_steps_for_multiwrite_payloads() {
            let limit = 37;
            let mut writer = BoundedWriter::new(limit, MAGIC);
            for bytes in [
                &[1, 2, 3, 4][..],
                &[5, 6, 7],
                &[8, 9, 10, 11, 12],
                &[13; 17],
            ] {
                writer.write_all(bytes).unwrap();
                assert!(writer.output.capacity() <= limit);
            }
            assert_eq!(writer.output.len(), limit);
        }

        #[test]
        fn encoder_reports_size_limit_before_allocating_an_oversized_payload() {
            #[derive(serde::Serialize)]
            struct Packet {
                answer: i64,
            }

            let error = super::encode_with_limit(&Packet { answer: 42 }, MAGIC.len(), MAGIC)
                .expect_err("payload must exceed the header-only limit");
            assert!(
                matches!(error, crate::CodecError::Invalid(message) if message == "quick save exceeds size limit")
            );
        }

        #[test]
        fn named_writer_matches_messagepack_encoding() {
            #[derive(serde::Serialize)]
            struct Packet {
                answer: i64,
                text: &'static str,
            }

            let packet = Packet {
                answer: 42,
                text: "quick",
            };
            let expected = rmp_serde::to_vec_named(&packet).unwrap();
            let mut writer = BoundedWriter::new(MAGIC.len() + expected.len(), MAGIC);
            rmp_serde::encode::write_named(&mut writer, &packet).unwrap();
            assert_eq!(&writer.output[MAGIC.len()..], expected);
        }

        #[test]
        fn accepts_data_table_sized_cell_containers() {
            let mut packet = vec![0xdd, 0x00, 0x0f, 0x42, 0x40];
            for _ in 0..1_000_000 {
                packet.push(0x9a);
                packet.extend(std::iter::repeat_n(0, 10));
            }
            assert!(validate_messagepack_structure(&packet).is_ok());
        }

        #[test]
        fn rejects_repeated_bounded_arrays_that_exceed_the_allocation_budget() {
            let mut packet = vec![0xdc, 0x00, 0x11];
            for _ in 0..17 {
                packet.extend([0xdd, 0x00, 0x0f, 0x42, 0x40]);
                packet.extend(std::iter::repeat_n(0, 1_000_000));
            }
            assert!(validate_messagepack_structure(&packet).is_err());
        }
    }
}

pub mod game {
    use brera_vm::{
        MAX_SAVE_ARRAY_ALLOCATION_BYTES, SaveDocument, SaveEntry, SavePayload,
        SparseStringDefaultRange, save_array_length,
    };

    use super::{CodecError, esav};

    pub fn decode(bytes: &[u8]) -> Result<SaveDocument, CodecError> {
        let document = esav::decode(bytes)?;
        if document.file_type != esav::SLOT {
            return Err(CodecError::Invalid("ESAV is not a game slot".into()));
        }
        document_to_save(document)
    }

    pub fn document_to_save(document: esav::Document) -> Result<SaveDocument, CodecError> {
        let game_slot = document.file_type == esav::SLOT;
        esav::user_character_variable_set(document.file_type, &document.user_character_variables)?;
        let mut metadata_seen = false;
        let variables = document
            .variables
            .into_iter()
            .filter_map(|entry| {
                if !game_slot
                    || entry.key != "SAVEDATA_TEXT"
                    || matches!(
                        entry.value,
                        esav::Payload::Map(_)
                            | esav::Payload::Xml(_)
                            | esav::Payload::DataTable { .. }
                    )
                {
                    return Some(entry_from_esav(entry, false));
                }
                if metadata_seen {
                    return Some(Err(CodecError::Invalid(
                        "ESAV contains duplicate SAVEDATA_TEXT metadata".into(),
                    )));
                }
                metadata_seen = true;
                if !matches!(entry.value, esav::Payload::String(_)) {
                    return Some(Err(CodecError::Invalid(
                        "ESAV SAVEDATA_TEXT metadata must be a scalar string".into(),
                    )));
                }
                None
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(SaveDocument {
            legacy_text: document.legacy_text,
            code: document.code,
            version: document.version,
            description: document.description,
            characters: document
                .characters
                .into_iter()
                .map(|entries| {
                    entries
                        .into_iter()
                        .map(|entry| entry_from_esav(entry, true))
                        .collect()
                })
                .collect::<Result<_, _>>()?,
            variables,
            user_character_variables: document.user_character_variables,
        })
    }

    pub fn encode(document: &SaveDocument, zip: bool) -> Result<Vec<u8>, CodecError> {
        esav::encode(&document_from_save(document, esav::SLOT)?, zip)
    }

    pub fn document_from_save(
        document: &SaveDocument,
        file_type: u8,
    ) -> Result<esav::Document, CodecError> {
        validate_save_target(document, file_type)?;
        Ok(esav::Document {
            legacy_text: document.legacy_text,
            file_type,
            code: document.code,
            version: document.version,
            description: document.description.clone(),
            characters: document
                .characters
                .iter()
                .map(|entries| entries.iter().cloned().map(entry_to_esav).collect())
                .collect::<Result<_, _>>()?,
            variables: document
                .variables
                .iter()
                .cloned()
                .map(entry_to_esav)
                .collect::<Result<_, _>>()?,
            user_character_variables: document.user_character_variables.clone(),
        })
    }

    pub fn document_from_save_owned(
        document: SaveDocument,
        file_type: u8,
    ) -> Result<esav::Document, CodecError> {
        validate_save_target(&document, file_type)?;
        let SaveDocument {
            legacy_text,
            code,
            version,
            description,
            characters,
            variables,
            user_character_variables,
        } = document;
        Ok(esav::Document {
            legacy_text,
            file_type,
            code,
            version,
            description,
            characters: characters
                .into_iter()
                .map(|entries| entries.into_iter().map(entry_to_esav).collect())
                .collect::<Result<_, _>>()?,
            variables: variables
                .into_iter()
                .map(entry_to_esav)
                .collect::<Result<_, _>>()?,
            user_character_variables,
        })
    }

    fn validate_save_target(document: &SaveDocument, file_type: u8) -> Result<(), CodecError> {
        if !matches!(file_type, esav::SLOT | esav::GLOBAL | esav::CHAR_VAR) {
            return Err(CodecError::Unsupported(
                "save document conversion requires a slot, global, or character file type",
            ));
        }
        if file_type == esav::GLOBAL && !document.characters.is_empty() {
            return Err(CodecError::Invalid(
                "global ESAV cannot contain character entries".into(),
            ));
        }
        if file_type == esav::CHAR_VAR && !document.variables.is_empty() {
            return Err(CodecError::Invalid(
                "CHAR_VAR ESAV cannot contain ordinary variables".into(),
            ));
        }
        let user_character_variables =
            esav::user_character_variable_set(file_type, &document.user_character_variables)?;
        if document.variables.iter().any(|entry| {
            !matches!(
                entry.value,
                SavePayload::Map(_) | SavePayload::Xml(_) | SavePayload::DataTable { .. }
            ) && user_character_variables.contains(&entry.key)
        }) {
            return Err(CodecError::Invalid(
                "ESAV character variable classification conflicts with ordinary variables".into(),
            ));
        }
        Ok(())
    }

    fn entry_from_esav(entry: esav::Entry, character: bool) -> Result<SaveEntry, CodecError> {
        Ok(SaveEntry {
            key: entry.key,
            value: match entry.value {
                esav::Payload::Int(value) => SavePayload::Int(value),
                esav::Payload::IntArray { dimensions, values } => {
                    SavePayload::IntArray { dimensions, values }
                }
                esav::Payload::SparseIntArray {
                    dimensions,
                    default,
                    values,
                } => sparse_int_payload(dimensions, default, values, character)?,
                esav::Payload::SparseIntArrayRange {
                    dimensions,
                    default_ranges,
                    outside_default,
                    values,
                } => SavePayload::SparseIntArray {
                    dimensions,
                    default: outside_default,
                    default_ranges: default_ranges.into_iter().collect(),
                    values,
                },
                esav::Payload::String(value) => SavePayload::String(value.into()),
                esav::Payload::StringArray { dimensions, values } => SavePayload::StringArray {
                    dimensions,
                    values: values.into_iter().map(Into::into).collect(),
                },
                esav::Payload::SparseStringArray {
                    dimensions,
                    default,
                    values,
                } => sparse_string_payload(dimensions, default, values, character)?,
                esav::Payload::SparseStringArrayRange {
                    dimensions,
                    default_ranges,
                    outside_default,
                    values,
                } => SavePayload::SparseStringArray {
                    dimensions,
                    default: outside_default.into(),
                    default_ranges: default_ranges
                        .into_iter()
                        .map(|range| SparseStringDefaultRange {
                            dimensions: range.dimensions,
                            value: range.value,
                        })
                        .collect(),
                    values: values
                        .into_iter()
                        .map(|(index, value)| (index, value.into()))
                        .collect(),
                },
                esav::Payload::Map(value) => SavePayload::Map(value),
                esav::Payload::Xml(value) => SavePayload::Xml(value),
                esav::Payload::DataTable { schema, data } => {
                    SavePayload::DataTable { schema, data }
                }
            },
        })
    }

    fn entry_to_esav(entry: SaveEntry) -> Result<esav::Entry, CodecError> {
        Ok(esav::Entry {
            key: entry.key,
            value: match entry.value {
                SavePayload::LegacyIntArray { .. } => {
                    return Err(CodecError::Unsupported(
                        "partial legacy arrays require a VM base for binary encoding",
                    ));
                }
                SavePayload::Int(value) => esav::Payload::Int(value),
                SavePayload::IntArray { dimensions, values } => {
                    esav::Payload::IntArray { dimensions, values }
                }
                SavePayload::SparseIntArray {
                    dimensions,
                    default,
                    values,
                    default_ranges,
                } => {
                    if default_ranges.is_empty() {
                        esav::Payload::SparseIntArray {
                            dimensions,
                            default,
                            values,
                        }
                    } else {
                        esav::Payload::SparseIntArrayRange {
                            dimensions,
                            default_ranges: default_ranges.into_iter().collect(),
                            outside_default: default,
                            values,
                        }
                    }
                }
                SavePayload::String(value) => esav::Payload::String(utf8_string(value)?),
                SavePayload::StringArray { dimensions, values } => esav::Payload::StringArray {
                    dimensions,
                    values: values
                        .into_iter()
                        .map(utf8_string)
                        .collect::<Result<_, _>>()?,
                },
                SavePayload::SparseStringArray {
                    dimensions,
                    default,
                    values,
                    default_ranges,
                } => {
                    if default_ranges.is_empty() {
                        esav::Payload::SparseStringArray {
                            dimensions,
                            default: utf8_string(default)?,
                            values: values
                                .into_iter()
                                .map(|(index, value)| Ok((index, utf8_string(value)?)))
                                .collect::<Result<_, CodecError>>()?,
                        }
                    } else {
                        esav::Payload::SparseStringArrayRange {
                            dimensions,
                            default_ranges: default_ranges
                                .into_iter()
                                .map(|range| {
                                    Ok(SparseStringDefaultRange {
                                        dimensions: range.dimensions,
                                        value: utf8_string(range.value)?.into(),
                                    })
                                })
                                .collect::<Result<_, CodecError>>()?,
                            outside_default: utf8_string(default)?,
                            values: values
                                .into_iter()
                                .map(|(index, value)| Ok((index, utf8_string(value)?)))
                                .collect::<Result<_, CodecError>>()?,
                        }
                    }
                }
                SavePayload::Map(value) => esav::Payload::Map(value),
                SavePayload::Xml(value) => esav::Payload::Xml(value),
                SavePayload::DataTable { schema, data } => {
                    esav::Payload::DataTable { schema, data }
                }
            },
        })
    }

    const MAX_DENSE_DECODE_ELEMENTS: usize = 2_000_000;

    fn sparse_int_payload(
        dimensions: Vec<u32>,
        default: i64,
        values: Vec<(u32, i64)>,
        character: bool,
    ) -> Result<SavePayload, CodecError> {
        let length = save_array_length(&dimensions)
            .ok_or_else(|| CodecError::Invalid("ESAV array dimensions exceed size limit".into()))?;
        esav::validate_sparse_values(&values, length, |value| *value == default)?;
        if length > MAX_DENSE_DECODE_ELEMENTS
            || super::sparse_decode_worthwhile(length, values.len(), character)
            || length
                .checked_mul(std::mem::size_of::<i64>())
                .is_none_or(|bytes| bytes > MAX_SAVE_ARRAY_ALLOCATION_BYTES)
        {
            return Ok(SavePayload::SparseIntArray {
                dimensions,
                default,
                default_ranges: Vec::new(),
                values,
            });
        }
        let mut dense = vec![default; length];
        for (index, value) in values {
            let index = usize::try_from(index)
                .map_err(|_| CodecError::Invalid("ESAV array index is too large".into()))?;
            dense[index] = value;
        }
        Ok(SavePayload::IntArray {
            dimensions,
            values: dense,
        })
    }

    fn sparse_string_payload(
        dimensions: Vec<u32>,
        default: String,
        values: Vec<(u32, String)>,
        character: bool,
    ) -> Result<SavePayload, CodecError> {
        let length = save_array_length(&dimensions)
            .ok_or_else(|| CodecError::Invalid("ESAV array dimensions exceed size limit".into()))?;
        esav::validate_sparse_values(&values, length, |value| value == &default)?;
        if length > MAX_DENSE_DECODE_ELEMENTS
            || super::sparse_decode_worthwhile(length, values.len(), character)
            || length
                .checked_mul(std::mem::size_of::<brera_core::EraString>())
                .is_none_or(|bytes| bytes > MAX_SAVE_ARRAY_ALLOCATION_BYTES)
        {
            return Ok(SavePayload::SparseStringArray {
                dimensions,
                default: default.into(),
                default_ranges: Vec::new(),
                values: values
                    .into_iter()
                    .map(|(index, value)| (index, value.into()))
                    .collect(),
            });
        }
        let mut dense = vec![brera_core::EraString::from(default); length];
        for (index, value) in values {
            let index = usize::try_from(index)
                .map_err(|_| CodecError::Invalid("ESAV array index is too large".into()))?;
            dense[index] = value.into();
        }
        Ok(SavePayload::StringArray {
            dimensions,
            values: dense,
        })
    }

    fn utf8_string(value: brera_core::EraString) -> Result<String, CodecError> {
        value.as_str().map(str::to_owned).ok_or_else(|| {
            CodecError::Invalid("ESAV saves cannot represent isolated UTF-16 surrogates".into())
        })
    }
}

#[cfg(test)]
mod tests {
    use brera_core::{
        CompatibilityProfile, EraString, ProgramBundle, ProgramSource, compile_bundle,
    };
    use brera_vm::{OutputOp, SaveDocument, SaveEntry, SavePayload, Value as VmValue, Vm};
    use serde::{Deserialize, Serialize};

    use rmpv::Value as MsgValue;

    use super::{CodecError, dat, decode_packet, encode_packet, esav, game, quick, rsav};

    #[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
    struct Packet {
        value: i64,
    }

    #[test]
    fn round_trips_message_pack() {
        let packet = Packet { value: i64::MAX };
        let encoded = encode_packet(&packet).unwrap();
        assert_eq!(decode_packet::<Packet>(&encoded).unwrap(), packet);
        let mut trailing = encoded;
        trailing.push(0);
        assert!(matches!(
            decode_packet::<Packet>(&trailing),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn round_trips_quick_save_and_rejects_invalid_data() {
        let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            debug_mode: false,
            gamebase_version_defined: false,
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: Vec::new(),
            extended_data: brera_core::ExtendedDataConfig::default(),
            translations: brera_core::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            }],
        })
        .unwrap();
        let mut snapshot = Vm::new(program).snapshot();
        snapshot
            .variables
            .push(VmValue::Text(EraString::from_utf16([
                b'A' as u16,
                0xd83d,
                b'B' as u16,
            ])));
        let encoded = quick::encode(&snapshot).unwrap();
        let mut wire = b"BRERAQ1\0".to_vec();
        wire.extend(encode_packet(&snapshot).unwrap());
        assert_eq!(encoded, wire);
        assert_eq!(quick::decode(&encoded).unwrap(), snapshot);
        let mut trailing = encoded;
        trailing.push(0);
        assert!(matches!(
            quick::decode(&trailing),
            Err(CodecError::Invalid(_))
        ));
        assert!(matches!(
            quick::decode(b"invalid"),
            Err(CodecError::Unsupported(_))
        ));
    }

    #[test]
    fn round_trips_compact_quick_save_without_static_strings() {
        let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nRESULT = MAP_CREATE(UNICODE(0xD800))\nRESULT = MAP_SET(UNICODE(0xD800), UNICODE(0xD801), UNICODE(0xD802))\nINPUT\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap();
        let mut runtime = Vm::new(program.clone());
        loop {
            match runtime.run(1_000) {
                brera_vm::VmEvent::OutputBatch { .. } | brera_vm::VmEvent::Yield => {}
                brera_vm::VmEvent::NeedInput { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
        }
        let snapshot = runtime.snapshot_compact();
        assert!(snapshot.runtime_string_base.is_some());
        assert!(snapshot.runtime_strings.is_empty());
        let encoded = quick::encode(&snapshot).unwrap();
        assert!(encoded.starts_with(b"BRERAQ1\0"));
        assert_eq!(quick::decode(&encoded).unwrap(), snapshot);
        let restored = Vm::restore(program, quick::decode(&encoded).unwrap()).unwrap();
        assert_eq!(restored.snapshot().string_maps, snapshot.string_maps);
        assert!(
            restored
                .snapshot()
                .runtime_strings
                .starts_with(&restored.program().strings)
        );

        let mut malformed = snapshot;
        malformed.runtime_string_base.as_mut().unwrap().digest[0] ^= 1;
        let malformed = quick::encode(&malformed).unwrap();
        assert!(matches!(
            Vm::restore(
                restored.program().clone(),
                quick::decode(&malformed).unwrap()
            ),
            Err(brera_vm::SnapshotError::Malformed("runtime string table"))
        ));
    }

    #[test]
    fn quick_decode_rejects_oversized_container_headers_before_deserializing() {
        let mut bytes = b"BRERAQ1\0".to_vec();
        bytes.extend([0xdd, 0x00, 0x0f, 0x42, 0x41]);
        assert!(matches!(quick::decode(&bytes), Err(CodecError::Invalid(_))));
    }

    #[test]
    fn quick_round_trips_node_dense_snapshots_within_collection_budgets() {
        let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            debug_mode: false,
            gamebase_version_defined: false,
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: Vec::new(),
            extended_data: brera_core::ExtendedDataConfig::default(),
            translations: brera_core::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            }],
        })
        .unwrap();
        let mut snapshot = Vm::new(program).snapshot();
        snapshot.output.ops = vec![OutputOp::Newline; 700_000];
        let encoded = quick::encode(&snapshot).unwrap();
        assert!(encoded.len() <= quick::MAX_QUICK_SAVE_BYTES);
        assert_eq!(quick::decode(&encoded).unwrap(), snapshot);
    }

    #[test]
    fn game_and_legacy_saves_reject_isolated_utf16_surrogates() {
        let document = SaveDocument {
            legacy_text: false,
            code: 0,
            version: 0,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![SaveEntry {
                key: "SAVESTR".into(),
                value: SavePayload::StringArray {
                    dimensions: vec![1],
                    values: vec![EraString::from_utf16([0xd83d])],
                },
            }],
            user_character_variables: Vec::new(),
        };
        assert!(matches!(
            game::encode(&document, false),
            Err(CodecError::Invalid(_))
        ));
        assert!(matches!(
            crate::legacy_text::encode_game(
                &document,
                &brera_vm::LegacySaveLayout {
                    fields: Vec::new(),
                    ignore_case: true,
                },
                true,
            ),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_quick_saves_above_the_shared_web_limit() {
        let bytes = vec![0; quick::MAX_QUICK_SAVE_BYTES + 1];
        assert!(matches!(quick::decode(&bytes), Err(CodecError::Invalid(_))));
    }

    #[test]
    fn rejects_legacy_map_rsav_wire() {
        let mut bytes = vec![0x01, 0x02, 0xff, 0xfe];
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend(
            encode_packet(&MsgValue::Map(vec![(
                MsgValue::from("variables"),
                MsgValue::Map(Vec::new()),
            )]))
            .unwrap(),
        );
        assert!(matches!(rsav::decode(&bytes), Err(CodecError::Invalid(_))));
        let document = rsav::Document {
            code: 1,
            version: 1,
            description: String::new(),
            body: MsgValue::Map(Vec::new()),
        };
        assert!(matches!(
            rsav::encode(&document, false),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn round_trips_canonical_erars_tuple_rsav_documents() {
        let documents = [
            (
                rsav::Document {
                    code: 12_345,
                    version: 100,
                    description: String::new(),
                    body: MsgValue::Map(vec![
                        (MsgValue::from("character_len"), MsgValue::from(2)),
                        (
                            MsgValue::from("rand_seed"),
                            MsgValue::Array(vec![MsgValue::from(0); 32]),
                        ),
                        (MsgValue::from("variables"), MsgValue::Map(Vec::new())),
                        (MsgValue::from("local_variables"), MsgValue::Map(Vec::new())),
                    ]),
                },
                0x94,
            ),
            (
                rsav::Document {
                    code: 12_345,
                    version: 100,
                    description: String::new(),
                    body: MsgValue::Map(vec![
                        (MsgValue::from("variables"), MsgValue::Map(Vec::new())),
                        (MsgValue::from("local_variables"), MsgValue::Map(Vec::new())),
                    ]),
                },
                0x92,
            ),
        ];
        for (document, marker) in documents {
            for gzip in [false, true] {
                let encoded = rsav::encode(&document, gzip).unwrap();
                assert_eq!(rsav::decode(&encoded).unwrap(), document);
                if !gzip {
                    assert_eq!(encoded[16], marker);
                }
            }
        }
    }

    #[test]
    fn decodes_external_default_rmp_serde_rsav_tuples() {
        let empty = std::collections::BTreeMap::<String, i64>::new();
        let bodies = [
            rmp_serde::to_vec(&(2_u32, [0_u8; 32], &empty, &empty)).unwrap(),
            rmp_serde::to_vec(&(&empty, &empty)).unwrap(),
        ];
        let expected = [
            vec!["character_len", "rand_seed", "variables", "local_variables"],
            vec!["variables", "local_variables"],
        ];
        for (body, expected_keys) in bodies.into_iter().zip(expected) {
            let mut bytes = vec![0x01, 0x02, 0xff, 0xfe];
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&body);
            let document = rsav::decode(&bytes).unwrap();
            let keys = document
                .body
                .as_map()
                .unwrap()
                .iter()
                .map(|(key, _)| key.as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(keys, expected_keys);
        }
    }

    #[test]
    fn preserves_rsav_nan_payloads() {
        let bits = 0x7ff8_0000_0000_0042;
        let document = rsav::Document {
            code: 1,
            version: 2,
            description: String::new(),
            body: MsgValue::Map(vec![
                (
                    MsgValue::from("variables"),
                    MsgValue::Map(vec![(
                        MsgValue::from("nan"),
                        MsgValue::F64(f64::from_bits(bits)),
                    )]),
                ),
                (MsgValue::from("local_variables"), MsgValue::Map(Vec::new())),
            ]),
        };
        for gzip in [false, true] {
            let decoded = rsav::decode(&rsav::encode(&document, gzip).unwrap()).unwrap();
            let MsgValue::Map(entries) = decoded.body else {
                panic!("rsav body was not a map");
            };
            let MsgValue::Map(values) = &entries[0].1 else {
                panic!("rsav variables was not a map");
            };
            let MsgValue::F64(value) = values[0].1 else {
                panic!("rsav NaN changed type");
            };
            assert_eq!(value.to_bits(), bits);
        }
    }

    #[test]
    fn round_trips_esav_values_and_dat_variants() {
        let entries = vec![
            esav::Entry {
                key: "MONEY".into(),
                value: esav::Payload::Int(i64::MAX),
            },
            esav::Entry {
                key: "NAME".into(),
                value: esav::Payload::String("테스트😀".into()),
            },
            esav::Entry {
                key: "FLAG".into(),
                value: esav::Payload::IntArray {
                    dimensions: vec![2, 3],
                    values: vec![0, 7, 0, -2, 0, i64::MAX],
                },
            },
            esav::Entry {
                key: "TEXT".into(),
                value: esav::Payload::StringArray {
                    dimensions: vec![2, 2, 2],
                    values: vec![
                        String::new(),
                        "a".into(),
                        String::new(),
                        "b".into(),
                        "c".into(),
                        String::new(),
                        String::new(),
                        "d".into(),
                    ],
                },
            },
            esav::Entry {
                key: "MAP".into(),
                value: esav::Payload::Map(vec![("key".into(), "value".into())]),
            },
            esav::Entry {
                key: "XML".into(),
                value: esav::Payload::Xml("<root/>".into()),
            },
            esav::Entry {
                key: "DT".into(),
                value: esav::Payload::DataTable {
                    schema: "<schema/>".into(),
                    data: "<data/>".into(),
                },
            },
        ];
        let document = esav::Document {
            legacy_text: false,
            file_type: esav::SLOT,
            code: 12_345,
            version: 100,
            description: "test".into(),
            characters: vec![entries.clone()],
            variables: entries.clone(),
            user_character_variables: Vec::new(),
        };
        for zip in [false, true] {
            let encoded = esav::encode(&document, zip).unwrap();
            assert!(esav::is_esav(&encoded));
            assert_eq!(esav::decode(&encoded).unwrap(), document);
        }

        let dat_document = esav::Document {
            legacy_text: false,
            file_type: esav::VAR,
            code: document.code,
            version: document.version,
            description: "preset".into(),
            characters: Vec::new(),
            variables: entries,
            user_character_variables: Vec::new(),
        };
        let encoded = dat::encode(&dat_document, false).unwrap();
        assert_eq!(dat::decode(&encoded).unwrap(), dat_document);
    }

    #[test]
    fn rejects_esav_fields_not_representable_by_file_type() {
        let entry = esav::Entry {
            key: "VALUE".into(),
            value: esav::Payload::Int(1),
        };
        let global_with_characters = esav::Document {
            legacy_text: false,
            file_type: esav::GLOBAL,
            code: 1,
            version: 1,
            description: String::new(),
            characters: vec![vec![entry.clone()]],
            variables: Vec::new(),
            user_character_variables: Vec::new(),
        };
        let char_var_with_variables = esav::Document {
            legacy_text: false,
            file_type: esav::CHAR_VAR,
            code: 1,
            version: 1,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![entry],
            user_character_variables: Vec::new(),
        };
        for document in [global_with_characters, char_var_with_variables] {
            assert!(matches!(
                esav::encode(&document, false),
                Err(CodecError::Invalid(_))
            ));
        }
    }

    #[test]
    fn round_trips_game_save_documents_as_slot_esav() {
        let document = SaveDocument {
            legacy_text: false,
            code: 77,
            version: 1234,
            description: "slot".into(),
            characters: vec![vec![
                SaveEntry {
                    key: "NAME".into(),
                    value: SavePayload::String("테스트".into()),
                },
                SaveEntry {
                    key: "CFLAG".into(),
                    value: SavePayload::IntArray {
                        dimensions: vec![1],
                        values: vec![3],
                    },
                },
                SaveEntry {
                    key: "SCORE".into(),
                    value: SavePayload::Int(7),
                },
                SaveEntry {
                    key: "cflag".into(),
                    value: SavePayload::IntArray {
                        dimensions: vec![2],
                        values: vec![8, 9],
                    },
                },
            ]],
            variables: vec![
                SaveEntry {
                    key: "FLAG".into(),
                    value: SavePayload::IntArray {
                        dimensions: vec![2, 3],
                        values: vec![0, 1, 0, 2, 0, 3],
                    },
                },
                SaveEntry {
                    key: "MAP".into(),
                    value: SavePayload::Map(vec![("key".into(), "value".into())]),
                },
            ],
            user_character_variables: vec!["SCORE".into(), "cflag".into()],
        };
        for compressed in [false, true] {
            let encoded = game::encode(&document, compressed).unwrap();
            assert_eq!(game::decode(&encoded).unwrap(), document);
            assert_eq!(esav::decode(&encoded).unwrap().file_type, esav::SLOT);
        }
    }

    #[test]
    fn game_save_keeps_extended_namespaces_and_colliding_names() {
        let document = SaveDocument {
            legacy_text: false,
            code: 1,
            version: 1,
            description: "slot".into(),
            characters: Vec::new(),
            variables: vec![
                SaveEntry {
                    key: "MONEY".into(),
                    value: SavePayload::Int(7),
                },
                SaveEntry {
                    key: "MONEY".into(),
                    value: SavePayload::Map(vec![("map".into(), "value".into())]),
                },
                SaveEntry {
                    key: "shared".into(),
                    value: SavePayload::Map(vec![("map".into(), "value".into())]),
                },
                SaveEntry {
                    key: "shared".into(),
                    value: SavePayload::Xml("<root/>".into()),
                },
                SaveEntry {
                    key: "SHARED".into(),
                    value: SavePayload::Map(vec![
                        ("case".into(), "distinct".into()),
                        (
                            brera_core::EraString::from_utf16([0xd800]),
                            brera_core::EraString::from_utf16([0xd801]),
                        ),
                    ]),
                },
                SaveEntry {
                    key: "SAVEDATA_TEXT".into(),
                    value: SavePayload::Map(vec![("metadata".into(), "map".into())]),
                },
            ],
            user_character_variables: Vec::new(),
        };
        for compressed in [false, true] {
            assert_eq!(
                game::decode(&game::encode(&document, compressed).unwrap()).unwrap(),
                document
            );
        }
    }

    #[test]
    fn game_esav_conversion_drops_legacy_metadata_but_keeps_description() {
        let document = esav::Document {
            legacy_text: false,
            file_type: esav::SLOT,
            code: 77,
            version: 1234,
            description: "セーブ😀".into(),
            characters: Vec::new(),
            variables: vec![
                esav::Entry {
                    key: "SAVEDATA_TEXT".into(),
                    value: esav::Payload::String("old metadata".into()),
                },
                esav::Entry {
                    key: "MONEY".into(),
                    value: esav::Payload::Int(42),
                },
                esav::Entry {
                    key: "savedata_text".into(),
                    value: esav::Payload::Int(9),
                },
            ],
            user_character_variables: Vec::new(),
        };
        let save = game::document_to_save(document).unwrap();
        assert_eq!(save.description, "セーブ😀");
        assert_eq!(save.variables.len(), 2);
        assert_eq!(save.variables[0].key, "MONEY");
        assert_eq!(save.variables[1].key, "savedata_text");
    }

    #[test]
    fn game_esav_conversion_rejects_invalid_legacy_metadata() {
        for variables in [
            vec![esav::Entry {
                key: "SAVEDATA_TEXT".into(),
                value: esav::Payload::Int(1),
            }],
            vec![
                esav::Entry {
                    key: "SAVEDATA_TEXT".into(),
                    value: esav::Payload::String("one".into()),
                },
                esav::Entry {
                    key: "SAVEDATA_TEXT".into(),
                    value: esav::Payload::String("two".into()),
                },
            ],
        ] {
            assert!(matches!(
                game::document_to_save(esav::Document {
                    legacy_text: false,
                    file_type: esav::SLOT,
                    code: 0,
                    version: 0,
                    description: String::new(),
                    characters: Vec::new(),
                    user_character_variables: Vec::new(),
                    variables,
                }),
                Err(CodecError::Invalid(message)) if message.contains("SAVEDATA_TEXT")
            ));
        }
    }

    #[test]
    fn game_esav_conversion_rejects_invalid_sparse_indices() {
        for value in [
            esav::Payload::SparseIntArray {
                dimensions: vec![1],
                default: 0,
                values: vec![(1, 7)],
            },
            esav::Payload::SparseStringArray {
                dimensions: vec![1],
                default: "default".into(),
                values: vec![(1, "value".into())],
            },
        ] {
            assert!(matches!(
                game::document_to_save(esav::Document {
                    legacy_text: false,
                    file_type: esav::SLOT,
                    code: 0,
                    version: 0,
                    description: String::new(),
                    characters: Vec::new(),
                    user_character_variables: Vec::new(),
                    variables: vec![esav::Entry { key: "A".into(), value }],
                }),
                Err(CodecError::Invalid(message)) if message.contains("out-of-range")
            ));
        }
    }

    #[test]
    fn non_game_esav_documents_preserve_named_metadata_entries() {
        for file_type in [esav::GLOBAL, esav::VAR] {
            let document = esav::Document {
                legacy_text: false,
                file_type,
                code: 0,
                version: 0,
                description: "explicit export".into(),
                characters: Vec::new(),
                variables: vec![esav::Entry {
                    key: "SAVEDATA_TEXT".into(),
                    value: esav::Payload::String("variable value".into()),
                }],
                user_character_variables: Vec::new(),
            };
            for compressed in [false, true] {
                let decoded = esav::decode(&esav::encode(&document, compressed).unwrap()).unwrap();
                assert_eq!(decoded, document);
                let converted = game::document_to_save(decoded).unwrap();
                assert_eq!(converted.variables.len(), 1);
                assert_eq!(converted.variables[0].key, "SAVEDATA_TEXT");
            }
        }
    }

    #[test]
    fn shares_esav_save_conversion_for_global_documents() {
        let document = SaveDocument {
            legacy_text: false,
            code: 7,
            version: 9,
            description: "global".into(),
            characters: Vec::new(),
            variables: vec![SaveEntry {
                key: "FLAG".into(),
                value: SavePayload::Int(42),
            }],
            user_character_variables: Vec::new(),
        };
        let esav = game::document_from_save(&document, esav::GLOBAL).unwrap();
        assert_eq!(game::document_to_save(esav).unwrap(), document);
        let owned = game::document_from_save_owned(document.clone(), esav::GLOBAL).unwrap();
        assert_eq!(game::document_to_save(owned).unwrap(), document);
        let with_character = SaveDocument {
            legacy_text: false,
            characters: vec![Vec::new()],
            ..document
        };
        assert!(matches!(
            game::document_from_save(&with_character, esav::GLOBAL),
            Err(CodecError::Invalid(_))
        ));
        assert!(matches!(
            game::document_from_save_owned(with_character, esav::GLOBAL),
            Err(CodecError::Invalid(_))
        ));
    }

    #[test]
    fn shares_save_target_validation_between_conversion_paths() {
        let document = SaveDocument {
            legacy_text: false,
            code: 0,
            version: 0,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![SaveEntry {
                key: "CUSTOM".into(),
                value: SavePayload::Int(1),
            }],
            user_character_variables: vec!["CUSTOM".into()],
        };
        for result in [
            game::document_from_save(&document, esav::SLOT).map(|_| ()),
            game::document_from_save_owned(document.clone(), esav::SLOT).map(|_| ()),
        ] {
            assert!(matches!(result, Err(CodecError::Invalid(_))));
        }
    }

    #[test]
    fn sparse_character_arrays_keep_defaults_and_sparse_representation() {
        for length in [1000_u32, 4095, 4096] {
            let entries = vec![
                SaveEntry {
                    key: "CUSTOM".into(),
                    value: SavePayload::SparseIntArray {
                        dimensions: vec![length],
                        default: 0,
                        default_ranges: Vec::new(),
                        values: vec![(3, 7)],
                    },
                },
                SaveEntry {
                    key: "TEXT".into(),
                    value: SavePayload::SparseStringArray {
                        dimensions: vec![length],
                        default: "".into(),
                        default_ranges: Vec::new(),
                        values: vec![(4, "hello".into())],
                    },
                },
            ];
            let document = SaveDocument {
                legacy_text: false,
                code: 0,
                version: 0,
                description: String::new(),
                characters: vec![entries.clone()],
                variables: Vec::new(),
                user_character_variables: Vec::new(),
            };
            for compressed in [false, true] {
                let bytes = game::encode(&document, compressed).unwrap();
                let loaded = game::decode(&bytes).unwrap();
                assert_eq!(loaded.characters[0], entries);
            }
        }

        let document = esav::Document {
            legacy_text: false,
            file_type: esav::SLOT,
            code: 0,
            version: 0,
            description: String::new(),
            characters: vec![vec![
                esav::Entry {
                    key: "N".into(),
                    value: esav::Payload::SparseIntArray {
                        dimensions: vec![1000],
                        default: 23,
                        values: vec![(4, 0)],
                    },
                },
                esav::Entry {
                    key: "S".into(),
                    value: esav::Payload::SparseStringArray {
                        dimensions: vec![1000],
                        default: "base".into(),
                        values: vec![(5, "".into())],
                    },
                },
            ]],
            variables: Vec::new(),
            user_character_variables: Vec::new(),
        };
        let loaded = game::document_to_save(document).unwrap();
        assert!(
            matches!(&loaded.characters[0][0].value, SavePayload::SparseIntArray { default: 23, values, .. } if values == &[(4, 0)])
        );
        assert!(
            matches!(&loaded.characters[0][1].value, SavePayload::SparseStringArray { default, values, .. } if default == &brera_core::EraString::from("base") && values == &[(5, brera_core::EraString::from(""))])
        );
    }

    #[test]
    fn character_save_conversion_preserves_classification() {
        let document = SaveDocument {
            legacy_text: false,
            code: 7,
            version: 9,
            description: "characters".into(),
            characters: vec![
                vec![
                    SaveEntry {
                        key: "NAME".into(),
                        value: SavePayload::String("first".into()),
                    },
                    SaveEntry {
                        key: "CUSTOM".into(),
                        value: SavePayload::Int(42),
                    },
                ],
                vec![
                    SaveEntry {
                        key: "NAME".into(),
                        value: SavePayload::String("second".into()),
                    },
                    SaveEntry {
                        key: "CUSTOM".into(),
                        value: SavePayload::Int(17),
                    },
                ],
            ],
            variables: Vec::new(),
            user_character_variables: vec!["CUSTOM".into()],
        };
        for converted in [
            game::document_from_save(&document, esav::CHAR_VAR).unwrap(),
            game::document_from_save_owned(document.clone(), esav::CHAR_VAR).unwrap(),
        ] {
            for compressed in [false, true] {
                let decoded = esav::decode(&esav::encode(&converted, compressed).unwrap()).unwrap();
                assert_eq!(decoded.file_type, esav::CHAR_VAR);
                assert_eq!(game::document_to_save(decoded).unwrap(), document);
            }
        }

        let with_variables = SaveDocument {
            variables: vec![SaveEntry {
                key: "FLAG".into(),
                value: SavePayload::Int(1),
            }],
            ..document.clone()
        };
        for result in [
            game::document_from_save(&with_variables, esav::CHAR_VAR).map(|_| ()),
            game::document_from_save_owned(with_variables, esav::CHAR_VAR).map(|_| ()),
        ] {
            assert!(matches!(result, Err(CodecError::Invalid(_))));
        }
        assert!(matches!(
            game::document_from_save(&document, esav::VAR),
            Err(CodecError::Unsupported(_))
        ));
    }
}
