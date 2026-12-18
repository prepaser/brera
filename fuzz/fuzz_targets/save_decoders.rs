#![no_main]

use libfuzzer_sys::fuzz_target;
use rmpv::Value;

fn value_eq(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::F32(left), Value::F32(right)) => left.to_bits() == right.to_bits(),
        (Value::F64(left), Value::F64(right)) => left.to_bits() == right.to_bits(),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| value_eq(left, right))
        }
        (Value::Map(left), Value::Map(right)) => {
            left.len() == right.len()
                && left.iter().zip(right).all(
                    |((left_key, left_value), (right_key, right_value))| {
                        value_eq(left_key, right_key) && value_eq(left_value, right_value)
                    },
                )
        }
        _ => left == right,
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(document) = brera_codec::esav::decode(data) {
        for compressed in [false, true] {
            let encoded = brera_codec::esav::encode(&document, compressed).unwrap();
            assert_eq!(brera_codec::esav::decode(&encoded).unwrap(), document);
        }
    }
    if let Ok(document) = brera_codec::dat::decode(data) {
        for compressed in [false, true] {
            let encoded = brera_codec::dat::encode(&document, compressed).unwrap();
            assert_eq!(brera_codec::dat::decode(&encoded).unwrap(), document);
        }
    }
    if let Ok(document) = brera_codec::rsav::decode(data) {
        for compressed in [false, true] {
            let encoded = brera_codec::rsav::encode(&document, compressed).unwrap();
            let decoded = brera_codec::rsav::decode(&encoded).unwrap();
            assert_eq!(decoded.code, document.code);
            assert_eq!(decoded.version, document.version);
            assert_eq!(decoded.description, document.description);
            assert!(value_eq(&decoded.body, &document.body));
        }
    }
    if let Ok(snapshot) = brera_codec::quick::decode(data) {
        let encoded = brera_codec::quick::encode(&snapshot).unwrap();
        assert_eq!(brera_codec::quick::decode(&encoded).unwrap(), snapshot);
    }
});
