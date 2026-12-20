use serde::{Deserialize, Serialize};

use brera_core::EraString;

pub const MAX_SAVE_ARRAY_ELEMENTS: usize = 10_000_000;
pub const MAX_SAVE_ARRAY_TOTAL_ELEMENTS: usize = 100_000_000;
pub const MAX_SAVE_ARRAY_STORED_VALUES: usize = 10_000_000;
pub const MAX_SAVE_ARRAY_ALLOCATION_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_SAVE_DEFAULT_RANGE_WORK: usize = 100_000_000;

pub fn save_array_length(dimensions: &[u32]) -> Option<usize> {
    if dimensions
        .iter()
        .any(|dimension| *dimension > MAX_SAVE_ARRAY_ELEMENTS as u32)
    {
        return None;
    }
    if dimensions.contains(&0) {
        return Some(0);
    }
    dimensions
        .iter()
        .try_fold(1_usize, |length, dimension| {
            length.checked_mul(*dimension as usize)
        })
        .filter(|length| *length <= MAX_SAVE_ARRAY_ELEMENTS)
}

pub fn valid_save_array(dimensions: &[u32], values: usize, expected_rank: usize) -> bool {
    dimensions.len() == expected_rank
        && !dimensions.is_empty()
        && save_array_length(dimensions).is_some_and(|length| length == values)
}

#[cfg(test)]
mod tests {
    use super::{LegacySaveField, LegacySaveLayout, valid_save_array};

    #[test]
    fn legacy_array_wire_chunks_rows_and_values() {
        let rows = (0..4097)
            .map(|index| super::LegacyIntRow {
                coordinates: vec![index],
                values: if index == 0 {
                    vec![0; 4097]
                } else {
                    vec![index as i64]
                },
            })
            .collect();
        let payload = super::SavePayload::LegacyIntArray {
            dimensions: vec![4097, 4097],
            rows,
        };
        let wire = serde_json::to_value(&payload).unwrap();
        let chunks = wire["value"]["rows"].as_array().unwrap();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].as_array().unwrap().len(), 4096);
        assert_eq!(chunks[0][0]["values"].as_array().unwrap().len(), 2);
        assert_eq!(
            serde_json::from_value::<super::SavePayload>(wire).unwrap(),
            payload
        );
    }

    #[test]
    fn legacy_array_wire_rejects_oversized_chunk() {
        let wire = serde_json::json!({"type": "legacyIntArray", "value": {"dimensions": [1, 1], "rows": [vec![serde_json::json!({"coordinates": [0], "values": [[0]]}); 4097]]}});
        assert!(serde_json::from_value::<super::SavePayload>(wire).is_err());
    }

    #[test]
    fn save_array_contract_matches_boundaries() {
        assert!(valid_save_array(&[1], 1, 1));
        assert!(valid_save_array(&[2, 3], 6, 2));
        assert!(valid_save_array(&[0], 0, 1));
        assert!(valid_save_array(&[2, 0, 3], 0, 3));
        assert_eq!(
            super::save_array_length(&[10_000_000, 10_000_000, 0]),
            Some(0)
        );
        assert_eq!(
            super::save_array_length(&[0, 10_000_000, 10_000_000]),
            Some(0)
        );
        assert_eq!(super::save_array_length(&[0, 10_000_001]), None);
        assert_eq!(super::save_array_length(&[10_000_001, 0]), None);
        assert!(!valid_save_array(&[2, 3], 5, 2));
        assert!(!valid_save_array(&[1], 1, 2));
    }

    #[test]
    fn legacy_layout_obeys_case_policy_without_ambiguous_fallbacks() {
        let layout = LegacySaveLayout {
            ignore_case: true,
            fields: vec![
                LegacySaveField {
                    name: "CFLAG".into(),
                    string: false,
                    character: true,
                    dimensions: vec![1],
                },
                LegacySaveField {
                    name: "cflag".into(),
                    string: false,
                    character: true,
                    dimensions: vec![2],
                },
            ],
        };
        assert_eq!(layout.field("CFLAG", true).unwrap().dimensions, [1]);
        assert_eq!(layout.field("cflag", true).unwrap().dimensions, [2]);
        assert!(layout.field("CFlag", true).is_none());

        let legacy = LegacySaveLayout {
            fields: vec![layout.fields[0].clone()],
            ..LegacySaveLayout::default()
        };
        assert!(legacy.field("cflag", true).is_some());
        let unicode = LegacySaveLayout {
            fields: vec![LegacySaveField {
                name: "café".into(),
                ..layout.fields[0].clone()
            }],
            ..LegacySaveLayout::default()
        };
        assert!(unicode.field("CAFÉ", true).is_some());

        let case_sensitive = LegacySaveLayout {
            fields: vec![layout.fields[0].clone()],
            ignore_case: false,
        };
        assert!(case_sensitive.field("cflag", true).is_none());
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LegacySaveField {
    pub name: String,
    pub string: bool,
    pub character: bool,
    pub dimensions: Vec<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LegacySaveLayout {
    pub fields: Vec<LegacySaveField>,
    pub ignore_case: bool,
}

impl Default for LegacySaveLayout {
    fn default() -> Self {
        Self {
            fields: Vec::new(),
            ignore_case: true,
        }
    }
}

impl LegacySaveLayout {
    pub fn field(&self, name: &str, character: bool) -> Option<&LegacySaveField> {
        let exact = self
            .fields
            .iter()
            .find(|field| field.character == character && field.name == name);
        if exact.is_some() || !self.ignore_case {
            return exact;
        }
        let key = brera_model::__internal::key_preserving_whitespace(name);
        let mut matches = self.fields.iter().filter(|field| {
            field.character == character
                && brera_model::__internal::key_preserving_whitespace(&field.name) == key
        });
        let field = matches.next()?;
        matches.next().is_none().then_some(field)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum SavePayload {
    Int(i64),
    IntArray {
        dimensions: Vec<u32>,
        values: Vec<i64>,
    },
    SparseIntArray {
        dimensions: Vec<u32>,
        default: i64,
        #[serde(
            rename = "defaultRanges",
            default,
            skip_serializing_if = "Vec::is_empty"
        )]
        default_ranges: Vec<SparseIntDefaultRange>,
        values: Vec<(u32, i64)>,
    },
    String(EraString),
    StringArray {
        dimensions: Vec<u32>,
        values: Vec<EraString>,
    },
    SparseStringArray {
        dimensions: Vec<u32>,
        default: EraString,
        #[serde(
            rename = "defaultRanges",
            default,
            skip_serializing_if = "Vec::is_empty"
        )]
        default_ranges: Vec<SparseStringDefaultRange>,
        values: Vec<(u32, EraString)>,
    },
    Map(Vec<(EraString, EraString)>),
    Xml(String),
    DataTable {
        schema: String,
        data: String,
    },
    LegacyIntArray {
        dimensions: Vec<u32>,
        #[serde(with = "legacy_rows")]
        rows: Vec<LegacyIntRow>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LegacyIntRow {
    #[serde(with = "legacy_coordinates")]
    pub coordinates: Vec<u32>,
    #[serde(with = "legacy_chunks")]
    pub values: Vec<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SparseIntDefaultRange {
    pub dimensions: Vec<u32>,
    pub value: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SparseStringDefaultRange {
    pub dimensions: Vec<u32>,
    pub value: EraString,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveEntry {
    pub key: String,
    pub value: SavePayload,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDocument {
    #[serde(default, skip_serializing_if = "is_false")]
    pub legacy_text: bool,
    pub code: i64,
    pub version: i64,
    pub description: String,
    pub characters: Vec<Vec<SaveEntry>>,
    pub variables: Vec<SaveEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_character_variables: Vec<String>,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SaveError {
    #[error("save belongs to another game")]
    GameCode,
    #[error("save version {saved} is incompatible with game version {current}")]
    Version { saved: i64, current: i64 },
    #[error("invalid extended save entry {key}: {message}")]
    ExtendedData { key: String, message: String },
    #[error("invalid save entry {key}: {message}")]
    InvalidEntry { key: String, message: String },
    #[error("failed to initialize variables while loading: {0}")]
    Initialization(String),
}

pub fn valid_legacy_int_rows(dimensions: &[u32], rows: &[LegacyIntRow]) -> bool {
    if !(2..=3).contains(&dimensions.len())
        || save_array_length(dimensions).is_none()
        || dimensions.contains(&0)
    {
        return false;
    }
    let mut previous: Option<&[u32]> = None;
    let mut count = 0_usize;
    let mut allocation = 0_usize;
    rows.iter().all(|row| {
        count = count.saturating_add(row.values.len());
        allocation = allocation
            .saturating_add(std::mem::size_of::<LegacyIntRow>())
            .saturating_add(
                row.coordinates
                    .len()
                    .saturating_mul(std::mem::size_of::<u32>()),
            )
            .saturating_add(row.values.len().saturating_mul(std::mem::size_of::<i64>()));
        let valid = row.coordinates.len() + 1 == dimensions.len()
            && row
                .coordinates
                .iter()
                .zip(dimensions)
                .all(|(index, bound)| index < bound)
            && !row.values.is_empty()
            && row.values.len() <= *dimensions.last().unwrap() as usize
            && count <= MAX_SAVE_ARRAY_STORED_VALUES
            && allocation <= MAX_SAVE_ARRAY_ALLOCATION_BYTES
            && previous.is_none_or(|prior| prior < row.coordinates.as_slice());
        previous = Some(&row.coordinates);
        valid
    })
}

mod legacy_chunks {
    use super::{MAX_SAVE_ARRAY_ALLOCATION_BYTES, MAX_SAVE_ARRAY_STORED_VALUES};
    use serde::{
        Deserialize, Deserializer, Serialize, Serializer,
        de::{DeserializeSeed, Error, SeqAccess, Visitor},
        ser::SerializeSeq,
    };
    use std::{cell::Cell, fmt, marker::PhantomData, mem::size_of};

    pub(super) const CHUNK: usize = 4096;
    thread_local! { static BYTES: Cell<Option<usize>> = const { Cell::new(None) }; }

    pub(super) fn with_budget<T>(f: impl FnOnce() -> T) -> T {
        struct Reset(Option<usize>);
        impl Drop for Reset {
            fn drop(&mut self) {
                BYTES.with(|bytes| bytes.set(self.0));
            }
        }
        let old = BYTES.with(|bytes| bytes.replace(Some(0)));
        let _reset = Reset(old);
        f()
    }

    fn reserve<T, E: Error>(values: &mut Vec<T>) -> Result<(), E> {
        if values.len() < values.capacity() {
            return Ok(());
        }
        let extra = values
            .len()
            .clamp(1, MAX_SAVE_ARRAY_STORED_VALUES - values.len());
        let amount = extra
            .checked_mul(size_of::<T>())
            .ok_or_else(|| E::custom("legacy array allocation overflow"))?;
        BYTES.with(|bytes| {
            if let Some(current) = bytes.get() {
                let next = current
                    .checked_add(amount)
                    .filter(|next| *next <= MAX_SAVE_ARRAY_ALLOCATION_BYTES)
                    .ok_or_else(|| E::custom("legacy array allocation exceeds size limit"))?;
                bytes.set(Some(next));
            }
            Ok::<(), E>(())
        })?;
        values
            .try_reserve_exact(extra)
            .map_err(|_| E::custom("legacy array allocation failed"))
    }

    pub fn serialize<T: Serialize, S: Serializer>(
        values: &[T],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(values.len().div_ceil(CHUNK)))?;
        for chunk in values.chunks(CHUNK) {
            seq.serialize_element(chunk)?;
        }
        seq.end()
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<T>, D::Error> {
        struct Chunks<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Chunks<T> {
            type Value = Vec<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("chunked legacy array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
                let mut values = Vec::new();
                while seq.next_element_seed(ChunkSeed(&mut values))?.is_some() {}
                Ok(values)
            }
        }
        deserializer.deserialize_seq(Chunks(PhantomData))
    }

    struct Reserving<'a, T>(&'a mut Vec<T>);
    impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for Reserving<'_, T> {
        type Value = T;
        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<T, D::Error> {
            reserve::<T, D::Error>(self.0)?;
            T::deserialize(deserializer)
        }
    }

    struct ChunkSeed<'a, T>(&'a mut Vec<T>);
    impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for ChunkSeed<'_, T> {
        type Value = ();
        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
            struct Chunk<'a, T>(&'a mut Vec<T>);
            impl<'de, T: Deserialize<'de>> Visitor<'de> for Chunk<'_, T> {
                type Value = ();
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("legacy array chunk")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                    if seq.size_hint().is_some_and(|len| len > CHUNK) {
                        return Err(A::Error::custom("legacy array chunk exceeds size limit"));
                    }
                    let mut count = 0;
                    loop {
                        if count == CHUNK || self.0.len() == MAX_SAVE_ARRAY_STORED_VALUES {
                            if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                                return Err(A::Error::custom("legacy array exceeds size limit"));
                            }
                            break;
                        }
                        let Some(value) = seq.next_element_seed(Reserving(self.0))? else {
                            break;
                        };
                        self.0.push(value);
                        count += 1;
                    }
                    Ok(())
                }
            }
            deserializer.deserialize_seq(Chunk(self.0))
        }
    }

    pub(super) fn coordinates<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u32>, D::Error> {
        struct Coordinates;
        impl<'de> Visitor<'de> for Coordinates {
            type Value = Vec<u32>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("legacy row coordinates")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<u32>, A::Error> {
                if seq.size_hint().is_some_and(|len| len > 2) {
                    return Err(A::Error::custom("invalid legacy row coordinates"));
                }
                let mut values = Vec::new();
                for _ in 0..2 {
                    let Some(value) = seq.next_element_seed(Reserving(&mut values))? else {
                        return Ok(values);
                    };
                    values.push(value);
                }
                if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                    return Err(A::Error::custom("invalid legacy row coordinates"));
                }
                Ok(values)
            }
        }
        deserializer.deserialize_seq(Coordinates)
    }
}

mod legacy_rows {
    use super::{LegacyIntRow, legacy_chunks};
    use serde::{Deserializer, Serializer};
    pub fn serialize<S: Serializer>(
        rows: &[LegacyIntRow],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        legacy_chunks::serialize(rows, serializer)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<LegacyIntRow>, D::Error> {
        legacy_chunks::with_budget(|| legacy_chunks::deserialize(deserializer))
    }
}

mod legacy_coordinates {
    use serde::{Deserializer, Serialize, Serializer};
    pub fn serialize<S: Serializer>(coordinates: &[u32], serializer: S) -> Result<S::Ok, S::Error> {
        coordinates.serialize(serializer)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u32>, D::Error> {
        super::legacy_chunks::coordinates(deserializer)
    }
}
