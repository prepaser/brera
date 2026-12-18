use brera_codec::{decode_packet, encode_packet, esav};
use brera_vm::{SparseIntDefaultRange, SparseStringDefaultRange};
use rmpv::Value;

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    &value
        .as_map()
        .unwrap()
        .iter()
        .find(|(name, _)| name.as_str() == Some(key))
        .unwrap()
        .1
}

fn document(value: esav::Payload) -> esav::Document {
    esav::Document {
        legacy_text: false,
        file_type: esav::GLOBAL,
        code: 1,
        version: 1,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![esav::Entry {
            key: "ARRAY".into(),
            value,
        }],
        user_character_variables: Vec::new(),
    }
}

#[test]
fn rectangular_defaults_encode_as_ordinary_esav_arrays() {
    let dimensions = vec![3, 4];
    let values = vec![9, 0, 7, 10, 7, 0, 7, 10, 10, 10, 10, 10];
    let ranged = document(esav::Payload::SparseIntArrayRange {
        dimensions: dimensions.clone(),
        outside_default: 10,
        default_ranges: vec![
            SparseIntDefaultRange {
                dimensions: vec![2, 3],
                value: 7,
            },
            SparseIntDefaultRange {
                dimensions: vec![1, 2],
                value: 0,
            },
        ],
        values: vec![(0, 9), (5, 0)],
    });
    let dense = document(esav::Payload::IntArray { dimensions, values });
    let bytes = esav::encode(&ranged, false).unwrap();
    assert_eq!(bytes, esav::encode(&dense, false).unwrap());
    assert_eq!(esav::decode(&bytes).unwrap(), dense);
    let wire: Value = decode_packet(&encode_packet(&ranged.variables[0].value).unwrap()).unwrap();
    let payload = field(&wire, "value");
    assert_eq!(field(payload, "default").as_i64(), Some(10));
    assert_eq!(
        field(
            &field(payload, "defaultRanges").as_array().unwrap()[0],
            "dimensions"
        ),
        &Value::Array(vec![2.into(), 3.into()])
    );
}

#[test]
fn string_defaults_preserve_empty_overrides_and_row_boundaries() {
    let dimensions = vec![2, 3];
    let ranged = document(esav::Payload::SparseStringArrayRange {
        dimensions: dimensions.clone(),
        outside_default: "outside".into(),
        default_ranges: vec![SparseStringDefaultRange {
            dimensions: vec![2, 2],
            value: "inside".into(),
        }],
        values: vec![(1, String::new())],
    });
    let dense = document(esav::Payload::StringArray {
        dimensions,
        values: ["inside", "", "outside", "inside", "inside", "outside"]
            .map(str::to_owned)
            .to_vec(),
    });
    let bytes = esav::encode(&ranged, false).unwrap();
    assert_eq!(bytes, esav::encode(&dense, false).unwrap());
    assert_eq!(esav::decode(&bytes).unwrap(), dense);
}

#[test]
fn large_zero_arrays_encode_without_per_cell_output() {
    let sparse = document(esav::Payload::SparseIntArray {
        dimensions: vec![3_000_000],
        default: 0,
        values: Vec::new(),
    });
    let bytes = esav::encode(&sparse, false).unwrap();
    assert!(bytes.len() < 128);
    assert_eq!(esav::decode(&bytes).unwrap(), sparse);
}

#[test]
fn sparse_default_expansion_rejects_excessive_work_before_output() {
    let sparse = document(esav::Payload::SparseIntArrayRange {
        dimensions: vec![10_000_000],
        outside_default: 0,
        default_ranges: vec![
            SparseIntDefaultRange {
                dimensions: vec![1],
                value: 7
            };
            11
        ],
        values: Vec::new(),
    });
    assert!(esav::encode(&sparse, false).is_err());
}

#[test]
fn repeated_string_defaults_stop_at_the_output_budget() {
    let sparse = document(esav::Payload::SparseStringArray {
        dimensions: vec![1_000],
        default: "x".repeat(8 * 1024 * 1024),
        values: Vec::new(),
    });
    let error = esav::encode(&sparse, false).unwrap_err();
    assert!(
        error.to_string().contains("output exceeds size limit"),
        "{error}"
    );
}
