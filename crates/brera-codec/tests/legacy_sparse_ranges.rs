use brera_codec::legacy_text::{decode_game, decode_global, encode_game, encode_global};
use brera_core::{
    BundleVariable, CompatibilityProfile, InitialValue, ProgramBundle, ProgramSource,
    compile_bundle,
};
use brera_vm::{
    LegacyIntRow, LegacySaveField, LegacySaveLayout, SaveDocument, SaveEntry, SavePayload,
    SparseIntDefaultRange, SparseStringDefaultRange, Vm,
};

fn field(name: &str, string: bool, dimensions: &[u32]) -> LegacySaveField {
    LegacySaveField {
        name: name.into(),
        string,
        character: false,
        dimensions: dimensions.to_vec(),
    }
}

fn entry(key: &str, value: SavePayload) -> SaveEntry {
    SaveEntry {
        key: key.into(),
        value,
    }
}

fn value<'a>(document: &'a SaveDocument, key: &str) -> &'a SavePayload {
    &document
        .variables
        .iter()
        .find(|entry| entry.key == key)
        .unwrap()
        .value
}

fn legacy_int(dimensions: &[u32], rows: &[(&[u32], &[i64])]) -> SavePayload {
    SavePayload::LegacyIntArray {
        dimensions: dimensions.to_vec(),
        rows: rows
            .iter()
            .map(|(coordinates, values)| LegacyIntRow {
                coordinates: coordinates.to_vec(),
                values: values.to_vec(),
            })
            .collect(),
    }
}

#[test]
fn new_legacy_saves_record_zero_and_empty_cells_for_every_supported_rank() {
    let layout = LegacySaveLayout {
        fields: vec![
            field("USER_ONE", false, &[2]),
            field("USER_TWO", false, &[2, 2]),
            field("USER_THREE", false, &[2, 2, 2]),
            field("USER_WORDS", true, &[2]),
        ],
        ignore_case: true,
    };
    let document = SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![
            entry(
                "USER_ONE",
                SavePayload::IntArray {
                    dimensions: vec![2],
                    values: vec![0, 0],
                },
            ),
            entry(
                "USER_TWO",
                SavePayload::SparseIntArray {
                    dimensions: vec![2, 2],
                    default: 0,
                    default_ranges: Vec::new(),
                    values: Vec::new(),
                },
            ),
            entry(
                "USER_THREE",
                SavePayload::IntArray {
                    dimensions: vec![2, 2, 2],
                    values: vec![0; 8],
                },
            ),
            entry(
                "USER_WORDS",
                SavePayload::SparseStringArray {
                    dimensions: vec![2],
                    default: "".into(),
                    default_ranges: Vec::new(),
                    values: Vec::new(),
                },
            ),
        ],
        user_character_variables: Vec::new(),
    };
    let decoded =
        decode_global(&encode_global(&document, &layout, true).unwrap(), &layout).unwrap();
    assert_eq!(
        value(&decoded, "USER_ONE"),
        &SavePayload::IntArray {
            dimensions: vec![2],
            values: vec![0, 0]
        }
    );
    assert_eq!(
        value(&decoded, "USER_TWO"),
        &legacy_int(&[2, 2], &[(&[0], &[0, 0]), (&[1], &[0, 0])])
    );
    assert_eq!(
        value(&decoded, "USER_THREE"),
        &legacy_int(
            &[2, 2, 2],
            &[
                (&[0, 0], &[0, 0]),
                (&[0, 1], &[0, 0]),
                (&[1, 0], &[0, 0]),
                (&[1, 1], &[0, 0])
            ]
        )
    );
    assert_eq!(
        value(&decoded, "USER_WORDS"),
        &SavePayload::StringArray {
            dimensions: vec![2],
            values: vec!["".into(), "".into()]
        }
    );

    let old_document = SaveDocument {
        legacy_text: true,
        variables: vec![
            entry(
                "USER_ONE",
                SavePayload::IntArray {
                    dimensions: vec![1],
                    values: vec![0],
                },
            ),
            entry("USER_TWO", legacy_int(&[2, 2], &[(&[0], &[3, 0])])),
            entry("USER_THREE", legacy_int(&[2, 2, 2], &[(&[1, 1], &[4, 0])])),
        ],
        ..document
    };
    let old_bytes = encode_global(&old_document, &layout, true).unwrap();
    let old_decoded = decode_global(&old_bytes, &layout).unwrap();
    assert_eq!(old_decoded.variables.len(), 3);
    assert_eq!(
        value(&old_decoded, "USER_ONE"),
        &SavePayload::IntArray {
            dimensions: vec![1],
            values: vec![0],
        }
    );
    assert_eq!(
        value(&old_decoded, "USER_TWO"),
        &legacy_int(&[2, 2], &[(&[0], &[3, 0])])
    );
    assert_eq!(
        value(&old_decoded, "USER_THREE"),
        &legacy_int(&[2, 2, 2], &[(&[1, 1], &[4, 0])])
    );
    assert!(String::from_utf8_lossy(&old_bytes).contains("0{\r\n}\r\n1{\r\n"));
    assert_eq!(
        encode_global(&old_decoded, &layout, true).unwrap(),
        old_bytes
    );
}

#[test]
fn legacy_text_rejects_unrepresentable_empty_multidimensional_strings() {
    let layout = LegacySaveLayout {
        fields: vec![field("USER_MATRIX", true, &[2, 2])],
        ignore_case: true,
    };
    let document = SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![entry(
            "USER_MATRIX",
            SavePayload::StringArray {
                dimensions: vec![2, 2],
                values: vec!["".into(); 4],
            },
        )],
        user_character_variables: Vec::new(),
    };
    assert!(matches!(
        encode_global(&document, &layout, true),
        Err(brera_codec::CodecError::Unsupported(_))
    ));
}

#[test]
fn legacy_game_reload_preserves_saved_zeros_over_nonzero_initializers() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM SAVEDATA VALUES, 3 = 7, 8, 9\n#DIMS SAVEDATA WORDS, 3 = \"a\", \"b\", \"c\"\n@SYSTEM_TITLE\nVALUES:2 = 0\nWORDS:2 = \"\"\nINPUT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }).unwrap();
    let mut vm = Vm::new_without_load_label(program);
    loop {
        match vm.run(1_000) {
            brera_vm::VmEvent::Yield | brera_vm::VmEvent::OutputBatch { .. } => {}
            brera_vm::VmEvent::NeedInput { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    let saved = vm.save_document("slot".into()).unwrap();
    let bytes = encode_game(&saved, &vm.legacy_save_layout(), true).unwrap();
    let decoded = decode_game(&bytes, &vm.legacy_save_layout()).unwrap();
    vm.load_document(0, &decoded).unwrap();
    assert_eq!(
        vm.evaluate_expression("VALUES:2").unwrap(),
        brera_vm::Value::Int(0)
    );
    assert_eq!(
        vm.evaluate_expression("WORDS:2").unwrap(),
        brera_vm::Value::String("")
    );
}

#[test]
fn legacy_global_reload_overwrites_values_with_saved_zeros() {
    use brera_vm::{HostRequest, HostResponse, VmEvent};

    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM GLOBAL SAVEDATA VALUES, 3\n#DIMS GLOBAL SAVEDATA WORDS, 3\n@SYSTEM_TITLE\nSAVEGLOBAL\nVALUES:2 = 99\nWORDS:2 = \"changed\"\nGLOBAL:2 = 99\nLOADGLOBAL\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }).unwrap();
    let mut vm = Vm::new_without_load_label(program);
    let mut bytes = None;
    loop {
        match vm.run(1_000) {
            VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
            VmEvent::HostRequest {
                id,
                request:
                    HostRequest::WriteDataFile {
                        document,
                        binary,
                        file_type,
                        ..
                    },
            } => {
                assert!(!binary);
                assert_eq!(file_type, 1);
                bytes = Some(encode_global(&document, &vm.legacy_save_layout(), true).unwrap());
                vm.resume_host(id, HostResponse::Unit).unwrap();
            }
            VmEvent::HostRequest {
                id,
                request: HostRequest::ReadGlobalData { .. },
            } => {
                let document =
                    decode_global(bytes.as_ref().unwrap(), &vm.legacy_save_layout()).unwrap();
                vm.resume_host(
                    id,
                    HostResponse::SaveData {
                        document: Some(document),
                    },
                )
                .unwrap();
                break;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(
        vm.evaluate_expression("VALUES:2").unwrap(),
        brera_vm::Value::Int(0)
    );
    assert_eq!(
        vm.evaluate_expression("WORDS:2").unwrap(),
        brera_vm::Value::String("")
    );
    assert_eq!(
        vm.evaluate_expression("GLOBAL:2").unwrap(),
        brera_vm::Value::Int(0)
    );
}

#[test]
fn legacy_text_rejects_excessive_default_range_expansion() {
    let layout = LegacySaveLayout {
        fields: vec![field("GRID", false, &[10_000_000])],
        ignore_case: true,
    };
    let document = SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![entry(
            "GRID",
            SavePayload::SparseIntArray {
                dimensions: vec![10_000_000],
                default: 0,
                default_ranges: vec![
                    SparseIntDefaultRange {
                        dimensions: vec![1],
                        value: 7
                    };
                    11
                ],
                values: Vec::new(),
            },
        )],
        user_character_variables: Vec::new(),
    };
    assert!(encode_global(&document, &layout, true).is_err());
}

#[test]
fn legacy_text_preserves_sparse_ranges_and_coordinate_overrides() {
    let layout = LegacySaveLayout {
        fields: vec![
            field("GRID", false, &[3, 4]),
            field("ZERO", false, &[2, 3]),
            field("WORDS", true, &[3]),
        ],
        ignore_case: true,
    };
    let document = SaveDocument {
        legacy_text: false,
        code: 7,
        version: 8,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![
            entry(
                "GRID",
                SavePayload::SparseIntArray {
                    dimensions: vec![3, 4],
                    default: 0,
                    default_ranges: vec![
                        SparseIntDefaultRange {
                            dimensions: vec![2, 2],
                            value: 7,
                        },
                        SparseIntDefaultRange {
                            dimensions: vec![1, 1],
                            value: 9,
                        },
                    ],
                    values: vec![(1, 0), (10, 5)],
                },
            ),
            entry(
                "ZERO",
                SavePayload::SparseIntArray {
                    dimensions: vec![2, 3],
                    default: 7,
                    default_ranges: vec![SparseIntDefaultRange {
                        dimensions: vec![1, 2],
                        value: 0,
                    }],
                    values: Vec::new(),
                },
            ),
            entry(
                "WORDS",
                SavePayload::SparseStringArray {
                    dimensions: vec![3],
                    default: "outside".into(),
                    default_ranges: vec![SparseStringDefaultRange {
                        dimensions: vec![2],
                        value: "inside".into(),
                    }],
                    values: vec![(1, "".into())],
                },
            ),
        ],
        user_character_variables: Vec::new(),
    };

    let bytes = encode_global(&document, &layout, true).unwrap();
    let decoded = decode_global(&bytes, &layout).unwrap();

    assert_eq!(
        value(&decoded, "GRID"),
        &legacy_int(
            &[3, 4],
            &[
                (&[0], &[9, 0, 0, 0]),
                (&[1], &[7, 7, 0, 0]),
                (&[2], &[0, 0, 5, 0])
            ]
        )
    );
    assert_eq!(
        value(&decoded, "ZERO"),
        &legacy_int(&[2, 3], &[(&[0], &[0, 0, 7]), (&[1], &[7, 7, 7])])
    );
    assert_eq!(
        value(&decoded, "WORDS"),
        &SavePayload::StringArray {
            dimensions: vec![3],
            values: vec!["inside".into(), "".into(), "outside".into()],
        }
    );
}

#[test]
fn legacy_text_preserves_trailing_range_exceptions_at_each_integer_rank() {
    let layout = LegacySaveLayout {
        fields: vec![
            field("ONE", false, &[3]),
            field("TWO", false, &[2, 2]),
            field("THREE", false, &[2, 2, 2]),
            field("WORDS", true, &[3]),
        ],
        ignore_case: true,
    };
    let document = SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![
            entry(
                "ONE",
                SavePayload::SparseIntArray {
                    dimensions: vec![3],
                    default: 7,
                    default_ranges: vec![SparseIntDefaultRange {
                        dimensions: vec![3],
                        value: 7,
                    }],
                    values: vec![(2, 0)],
                },
            ),
            entry(
                "TWO",
                SavePayload::SparseIntArray {
                    dimensions: vec![2, 2],
                    default: 7,
                    default_ranges: vec![SparseIntDefaultRange {
                        dimensions: vec![2, 2],
                        value: 7,
                    }],
                    values: vec![(3, 0)],
                },
            ),
            entry(
                "THREE",
                SavePayload::SparseIntArray {
                    dimensions: vec![2, 2, 2],
                    default: 7,
                    default_ranges: vec![SparseIntDefaultRange {
                        dimensions: vec![2, 2, 2],
                        value: 7,
                    }],
                    values: vec![(7, 0)],
                },
            ),
            entry(
                "WORDS",
                SavePayload::SparseStringArray {
                    dimensions: vec![3],
                    default: "base".into(),
                    default_ranges: vec![SparseStringDefaultRange {
                        dimensions: vec![3],
                        value: "base".into(),
                    }],
                    values: vec![(2, "".into())],
                },
            ),
        ],
        user_character_variables: Vec::new(),
    };

    let decoded =
        decode_global(&encode_global(&document, &layout, true).unwrap(), &layout).unwrap();

    assert_eq!(
        value(&decoded, "ONE"),
        &SavePayload::IntArray {
            dimensions: vec![3],
            values: vec![7, 7, 0],
        }
    );
    assert_eq!(
        value(&decoded, "TWO"),
        &legacy_int(&[2, 2], &[(&[0], &[7, 7]), (&[1], &[7, 0])])
    );
    assert_eq!(
        value(&decoded, "THREE"),
        &legacy_int(
            &[2, 2, 2],
            &[
                (&[0, 0], &[7, 7]),
                (&[0, 1], &[7, 7]),
                (&[1, 0], &[7, 7]),
                (&[1, 1], &[7, 0])
            ]
        )
    );
    assert_eq!(
        value(&decoded, "WORDS"),
        &SavePayload::StringArray {
            dimensions: vec![3],
            values: vec!["base".into(), "base".into(), "".into()],
        }
    );

    let load_layout = LegacySaveLayout {
        fields: vec![field("CUSTOM", false, &[2])],
        ignore_case: true,
    };
    let sparse = SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![entry(
            "CUSTOM",
            SavePayload::SparseIntArray {
                dimensions: vec![2],
                default: 7,
                default_ranges: vec![SparseIntDefaultRange {
                    dimensions: vec![2],
                    value: 7,
                }],
                values: vec![(1, 0)],
            },
        )],
        user_character_variables: Vec::new(),
    };
    let dense = SaveDocument {
        variables: vec![entry(
            "CUSTOM",
            SavePayload::IntArray {
                dimensions: vec![2],
                values: vec![7, 0],
            },
        )],
        ..sparse.clone()
    };
    let sparse_decoded = decode_global(
        &encode_global(&sparse, &load_layout, true).unwrap(),
        &load_layout,
    )
    .unwrap();
    let dense_decoded = decode_global(
        &encode_global(&dense, &load_layout, true).unwrap(),
        &load_layout,
    )
    .unwrap();
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        initial_variables: vec![BundleVariable {
            name: "CUSTOM".into(),
            indices: vec![1],
            value: Some(InitialValue::Int(9)),
            dimensions: None,
            forbidden: false,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM SAVEDATA CUSTOM, 2 = 7\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut sparse_vm = Vm::new(program.clone());
    sparse_vm.load_document(0, &sparse_decoded).unwrap();
    let mut dense_vm = Vm::new(program);
    dense_vm.load_document(0, &dense_decoded).unwrap();
    assert_eq!(
        value(&sparse_vm.save_document(String::new()).unwrap(), "CUSTOM"),
        &SavePayload::IntArray {
            dimensions: vec![2],
            values: vec![7, 0],
        }
    );
    assert_eq!(
        value(&dense_vm.save_document(String::new()).unwrap(), "CUSTOM"),
        &SavePayload::IntArray {
            dimensions: vec![2],
            values: vec![7, 0],
        }
    );
}

#[test]
fn legacy_text_preserves_active_zero_default_ranges_after_vm_save() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM SAVEDATA NUMBERS, 3\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let numbers = program
        .variables
        .iter()
        .position(|name| name == "NUMBERS")
        .unwrap();
    program.variable_layouts[numbers].default_int = 7;
    let binary = SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![entry(
            "NUMBERS",
            SavePayload::SparseIntArray {
                dimensions: vec![3],
                default: 7,
                default_ranges: vec![SparseIntDefaultRange {
                    dimensions: vec![3],
                    value: 0,
                }],
                values: Vec::new(),
            },
        )],
        user_character_variables: Vec::new(),
    };
    let mut binary_vm = Vm::new(program.clone());
    binary_vm.load_document(0, &binary).unwrap();
    let saved = binary_vm.save_document(String::new()).unwrap();
    assert_eq!(value(&saved, "NUMBERS"), value(&binary, "NUMBERS"));

    let layout = binary_vm.legacy_save_layout();
    let decoded = decode_game(&encode_game(&saved, &layout, true).unwrap(), &layout).unwrap();
    assert_eq!(
        value(&decoded, "NUMBERS"),
        &SavePayload::IntArray {
            dimensions: vec![3],
            values: vec![0, 0, 0],
        }
    );

    let mut restored = Vm::new(program.clone());
    restored.load_document(0, &decoded).unwrap();
    let restored = restored.save_document(String::new()).unwrap();
    assert_eq!(
        value(&restored, "NUMBERS"),
        &SavePayload::IntArray {
            dimensions: vec![3],
            values: vec![0, 0, 0],
        }
    );

    let string_layout = LegacySaveLayout {
        fields: vec![
            field("WORDS", true, &[3]),
            field("GRID2", false, &[2, 2]),
            field("GRID3", false, &[2, 2, 2]),
            field("REDUNDANT", false, &[3]),
        ],
        ignore_case: true,
    };
    let string_document = SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![
            entry(
                "WORDS",
                SavePayload::SparseStringArray {
                    dimensions: vec![3],
                    default: "outside".into(),
                    default_ranges: vec![SparseStringDefaultRange {
                        dimensions: vec![3],
                        value: "".into(),
                    }],
                    values: Vec::new(),
                },
            ),
            entry(
                "GRID2",
                SavePayload::SparseIntArray {
                    dimensions: vec![2, 2],
                    default: 7,
                    default_ranges: vec![SparseIntDefaultRange {
                        dimensions: vec![2, 2],
                        value: 0,
                    }],
                    values: Vec::new(),
                },
            ),
            entry(
                "GRID3",
                SavePayload::SparseIntArray {
                    dimensions: vec![2, 2, 2],
                    default: 7,
                    default_ranges: vec![SparseIntDefaultRange {
                        dimensions: vec![2, 2, 2],
                        value: 0,
                    }],
                    values: Vec::new(),
                },
            ),
            entry(
                "REDUNDANT",
                SavePayload::SparseIntArray {
                    dimensions: vec![3],
                    default: 0,
                    default_ranges: vec![SparseIntDefaultRange {
                        dimensions: vec![3],
                        value: 0,
                    }],
                    values: Vec::new(),
                },
            ),
        ],
        user_character_variables: Vec::new(),
    };
    let string_decoded = decode_global(
        &encode_global(&string_document, &string_layout, true).unwrap(),
        &string_layout,
    )
    .unwrap();
    assert_eq!(
        value(&string_decoded, "WORDS"),
        &SavePayload::StringArray {
            dimensions: vec![3],
            values: vec!["".into(), "".into(), "".into()],
        }
    );
    assert_eq!(
        value(&string_decoded, "GRID2"),
        &legacy_int(&[2, 2], &[(&[0], &[0, 0]), (&[1], &[0, 0])])
    );
    assert_eq!(
        value(&string_decoded, "GRID3"),
        &legacy_int(
            &[2, 2, 2],
            &[
                (&[0, 0], &[0, 0]),
                (&[0, 1], &[0, 0]),
                (&[1, 0], &[0, 0]),
                (&[1, 1], &[0, 0])
            ]
        )
    );
    assert_eq!(
        value(&string_decoded, "REDUNDANT"),
        &SavePayload::IntArray {
            dimensions: vec![3],
            values: vec![0, 0, 0],
        }
    );

    let dense = SaveDocument {
        variables: vec![entry(
            "NUMBERS",
            SavePayload::IntArray {
                dimensions: vec![3],
                values: vec![0, 0, 0],
            },
        )],
        ..saved
    };
    let dense_decoded = decode_game(&encode_game(&dense, &layout, true).unwrap(), &layout).unwrap();
    assert_eq!(
        value(&dense_decoded, "NUMBERS"),
        &SavePayload::IntArray {
            dimensions: vec![3],
            values: vec![0, 0, 0],
        }
    );
    let mut dense_restored = Vm::new(program);
    dense_restored.load_document(0, &dense_decoded).unwrap();
    let dense_restored = dense_restored.save_document(String::new()).unwrap();
    assert_eq!(
        value(&dense_restored, "NUMBERS"),
        &SavePayload::IntArray {
            dimensions: vec![3],
            values: vec![0, 0, 0],
        }
    );
}
