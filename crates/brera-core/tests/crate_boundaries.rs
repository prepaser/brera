use brera_core::{EraString, Program, ProgramBundle, ProgramSource, Value, compile_bundle};
use sha2::{Digest, Sha256};

#[test]
fn preserves_model_wire_and_core_facade() {
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/model-wire.json")).unwrap();
    let strings = [
        EraString::from("plain\0text"),
        EraString::from("한글😀"),
        EraString::from_utf16([0xd800, b'a' as u16, 0xdfff]),
    ];
    for (value, bytes) in strings
        .iter()
        .zip(expected["stringWire"].as_array().unwrap())
    {
        let bytes: Vec<u8> = serde_json::from_value(bytes.clone()).unwrap();
        let decoded: brera_string::EraString = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(&decoded, value);
        assert_eq!(rmp_serde::to_vec_named(value).unwrap(), bytes);
    }
    let values = strings.iter().cloned().map(Value::Text).collect::<Vec<_>>();
    let bytes: Vec<u8> = serde_json::from_value(expected["valueWire"].clone()).unwrap();
    let decoded: Vec<brera_model::Value> = rmp_serde::from_slice(&bytes).unwrap();
    assert_eq!(decoded, values);
    assert_eq!(rmp_serde::to_vec_named(&values).unwrap(), bytes);

    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM B, 3\n#DIM X, VARSIZE(\"b\")\n#DIMS S = \"한글😀\"\nPRINTVL VARSIZE(\"X\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert_eq!(program.program_id, expected["programId"].as_u64().unwrap());
    let bytes = rmp_serde::to_vec_named(&program).unwrap();
    assert_eq!(
        bytes.len() as u64,
        expected["programBytes"].as_u64().unwrap()
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        expected["programSha256"].as_str().unwrap(),
    );
    let decoded: brera_model::Program = rmp_serde::from_slice(&bytes).unwrap();
    let _: &Program = &decoded;
    assert_eq!(rmp_serde::to_vec_named(&decoded).unwrap(), bytes);

    let regex: brera_regex::CompiledRegex = brera_core::compile_regex_utf16(&"a".into()).unwrap();
    assert!(regex.find("a").unwrap().is_some());
}
