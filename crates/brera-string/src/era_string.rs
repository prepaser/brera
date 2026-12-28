use std::{cmp::Ordering, fmt};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_bytes::ByteBuf;
use wtf8_rs::Wtf8Buf;

const MESSAGEPACK_TYPE: i8 = 42;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum EraString {
    Utf8(String),
    Utf16(Vec<u16>),
}

impl Default for EraString {
    fn default() -> Self {
        Self::new()
    }
}

impl EraString {
    pub const fn new() -> Self {
        Self::Utf8(String::new())
    }

    pub fn from_utf16(units: impl IntoIterator<Item = u16>) -> Self {
        let units: Vec<u16> = units.into_iter().collect();
        match String::from_utf16(&units) {
            Ok(value) => Self::Utf8(value),
            Err(_) => Self::Utf16(units),
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Utf8(value) => Some(value),
            Self::Utf16(_) => None,
        }
    }

    pub fn to_utf16(&self) -> Vec<u16> {
        match self {
            Self::Utf8(value) => value.encode_utf16().collect(),
            Self::Utf16(value) => value.clone(),
        }
    }

    pub fn to_string_lossy(&self) -> String {
        match self {
            Self::Utf8(value) => value.clone(),
            Self::Utf16(value) => String::from_utf16_lossy(value),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Utf8(value) => value.is_empty(),
            Self::Utf16(value) => value.is_empty(),
        }
    }

    pub fn utf16_len(&self) -> usize {
        match self {
            Self::Utf8(value) => value.encode_utf16().count(),
            Self::Utf16(value) => value.len(),
        }
    }

    pub fn concat(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Utf8(left), Self::Utf8(right)) => Self::Utf8(left.clone() + right),
            _ => Self::from_utf16(self.to_utf16().into_iter().chain(other.to_utf16())),
        }
    }

    pub fn concat_owned(self, other: Self) -> Self {
        match (self, other) {
            (Self::Utf8(mut left), Self::Utf8(right)) => {
                left.push_str(&right);
                Self::Utf8(left)
            }
            (Self::Utf8(left), Self::Utf16(right)) => {
                Self::from_utf16(left.encode_utf16().chain(right))
            }
            (Self::Utf16(left), Self::Utf8(right)) => {
                Self::from_utf16(left.into_iter().chain(right.encode_utf16()))
            }
            (Self::Utf16(mut left), Self::Utf16(right)) => {
                left.extend(right);
                Self::from_utf16(left)
            }
        }
    }

    pub fn repeat(&self, count: usize) -> Self {
        match self {
            Self::Utf8(value) => Self::Utf8(value.repeat(count)),
            Self::Utf16(value) => Self::from_utf16(value.repeat(count)),
        }
    }

    pub fn cmp_utf16(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Utf8(left), Self::Utf8(right)) => left.encode_utf16().cmp(right.encode_utf16()),
            (Self::Utf16(left), Self::Utf16(right)) => {
                left.iter().copied().cmp(right.iter().copied())
            }
            (Self::Utf8(left), Self::Utf16(right)) => {
                left.encode_utf16().cmp(right.iter().copied())
            }
            (Self::Utf16(left), Self::Utf8(right)) => {
                left.iter().copied().cmp(right.encode_utf16())
            }
        }
    }

    pub fn to_wtf8(&self) -> Wtf8Buf {
        match self {
            Self::Utf8(value) => Wtf8Buf::from_string(value.clone()),
            Self::Utf16(value) => Wtf8Buf::from_utf16(value.iter().copied()),
        }
    }
}

impl From<String> for EraString {
    fn from(value: String) -> Self {
        Self::Utf8(value)
    }
}

impl From<&str> for EraString {
    fn from(value: &str) -> Self {
        Self::Utf8(value.into())
    }
}

impl fmt::Display for EraString {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_string_lossy())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "_ExtStruct")]
struct MessagePackExtension((i8, ByteBuf));

impl Serialize for EraString {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Utf8(value) => serializer.serialize_str(value),
            Self::Utf16(value) => {
                let bytes: Vec<u8> = value.iter().flat_map(|unit| unit.to_le_bytes()).collect();
                MessagePackExtension((MESSAGEPACK_TYPE, ByteBuf::from(bytes))).serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for EraString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Utf8(String),
            Extension(MessagePackExtension),
        }

        match Wire::deserialize(deserializer)? {
            Wire::Utf8(value) => Ok(Self::Utf8(value)),
            Wire::Extension(MessagePackExtension((kind, bytes))) => {
                if kind != MESSAGEPACK_TYPE || bytes.len() % 2 != 0 {
                    return Err(serde::de::Error::custom("invalid Brera UTF-16 extension"));
                }
                Ok(Self::from_utf16(
                    bytes
                        .chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]])),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EraString;

    #[test]
    fn keeps_utf8_fast_path_and_isolated_surrogates() {
        assert_eq!(
            EraString::from_utf16("A😀".encode_utf16()).as_str(),
            Some("A😀")
        );
        let isolated = EraString::from_utf16([0xd83d]);
        assert_eq!(isolated.as_str(), None);
        assert_eq!(isolated.to_utf16(), [0xd83d]);
    }

    #[test]
    fn owned_concatenation_matches_borrowed_for_all_representations() {
        let inputs = [
            EraString::Utf8(String::new()),
            EraString::Utf8("A한😀".into()),
            EraString::Utf16(vec![0xd83d]),
            EraString::Utf16(vec![0xde00]),
            EraString::Utf16(vec![0x0041]),
        ];
        for left in &inputs {
            for right in &inputs {
                assert_eq!(left.clone().concat_owned(right.clone()), left.concat(right));
            }
        }
    }

    #[test]
    fn messagepack_round_trip_preserves_raw_utf16() {
        let value = EraString::from_utf16([b'A' as u16, 0xd83d, b'B' as u16]);
        let encoded = rmp_serde::to_vec_named(&value).unwrap();
        let decoded: EraString = rmp_serde::from_slice(&encoded).unwrap();
        assert_eq!(decoded, value);
    }

    #[test]
    fn representative_utf16_sequences_round_trip_through_operations_and_wire() {
        let units = [
            0,
            b'A' as u16,
            0xd7ff,
            0xd800,
            0xdbff,
            0xdc00,
            0xdfff,
            0xe000,
            0xffff,
        ];
        for left in units {
            for right in units {
                let original = EraString::from_utf16([left, right]);
                assert_eq!(original.to_utf16(), [left, right]);
                assert_eq!(
                    original.concat(&original).to_utf16(),
                    [left, right, left, right]
                );
                assert_eq!(original.repeat(2).to_utf16(), [left, right, left, right]);
                let encoded = rmp_serde::to_vec_named(&original).unwrap();
                let decoded: EraString = rmp_serde::from_slice(&encoded).unwrap();
                assert_eq!(decoded.to_utf16(), [left, right]);
            }
        }
    }

    #[test]
    fn compares_utf16_units_without_normalizing_surrogates() {
        let cases = [
            (
                EraString::from("A"),
                EraString::from("😀"),
                std::cmp::Ordering::Less,
            ),
            (
                EraString::from_utf16([0xd83d]),
                EraString::from("😀"),
                std::cmp::Ordering::Less,
            ),
            (
                EraString::from_utf16([0xd83d, 0xde00]),
                EraString::from("😀"),
                std::cmp::Ordering::Equal,
            ),
            (
                EraString::from_utf16([0xdc00]),
                EraString::from_utf16([0xd83d]),
                std::cmp::Ordering::Greater,
            ),
        ];
        for (left, right, expected) in cases {
            assert_eq!(left.cmp_utf16(&right), expected);
            assert_eq!(right.cmp_utf16(&left), expected.reverse());
        }
    }
}
