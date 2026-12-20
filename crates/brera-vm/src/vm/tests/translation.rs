use super::*;

fn translated_constant_output(source: &str, chained: bool) -> String {
    let mut all = vec![("foo".into(), "foobar".into())];
    if chained {
        all.push(("foobar".into(), "Q".into()));
    }
    let translations = brera_core::TranslationTables {
        tables: [
            ("Abl".into(), vec![("unused".into(), "x".into())]),
            ("ALL".into(), all),
        ]
        .into(),
        ..brera_core::TranslationTables::default()
    };
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        translations,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: source.into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert!(program.skipped_functions.is_empty());
    let mut runtime = Vm::new(program);
    let mut output = Vec::new();
    for _ in 0..1_000 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => return output_text(&output),
            event => panic!("unexpected VM event: {event:?}"),
        }
    }
    panic!("translation fixture did not halt")
}

#[test]
fn translated_forward_constant_initializes_array_dimension() {
    for initializer in ["\"foo\"", "\"fo\" + \"o\""] {
        let source = format!(
            "#DIM CONST C = STRLENSU(S)\n#DIMS CONST S = {initializer}\n#DIM MYARRAY, C\n@SYSTEM_TITLE\nMYARRAY:5 = 7\nPRINTVL C\nPRINTVL STRLENSU(S)\nPRINTVL VARSIZE(\"MYARRAY\")\nPRINTVL MYARRAY:5\nRETURN\n"
        );
        assert_eq!(
            translated_constant_output(&source, false),
            "6\n6\n6\n7",
            "{initializer}"
        );
    }
}

#[test]
fn translated_constant_initializers_preserve_history_with_forward_values() {
    let cases = [
        ("#DIM CONST C=STRLENSU(\"foo\")\n", "6"),
        (
            "#DIM CONST C=STRLENSU(S:INDEX)+STRLENSU(\"foo\")\n#DIMS CONST S,2=\"a\",\"b\"\n#DIM CONST INDEX=1\n",
            "7",
        ),
        (
            "#DIMS CONST S,2=\"a\",\"b\"\n#DIM CONST INDEX=1\n#DIM CONST C=STRLENSU(S:INDEX)+STRLENSU(\"foo\")\n",
            "7",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=UNICODE(0xD800)\n",
            "7",
        ),
        (
            "#DIMS CONST S=UNICODE(0xD800)\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "7",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=UNICODE(0xD800)+UNICODE(0xD801)\n",
            "8",
        ),
        (
            "#DIMS CONST S=UNICODE(0xD800)+UNICODE(0xD801)\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "8",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=\"z\"+UNICODE(0xD800)+\"y\"\n",
            "9",
        ),
        (
            "#DIMS CONST S=\"z\"+UNICODE(0xD800)+\"y\"\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "9",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=UNICODE(0xD800)+\"foo\"\n",
            "10",
        ),
        (
            "#DIMS CONST S=UNICODE(0xD800)+\"foo\"\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "10",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=\"\u{1}\"+UNICODE(0xD800)\n",
            "8",
        ),
        (
            "#DIMS CONST S=\"\u{1}\"+UNICODE(0xD800)\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "8",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=UNICODE(0xD800)+UNICODE(10)\n",
            "8",
        ),
        (
            "#DIMS CONST S=UNICODE(0xD800)+UNICODE(10)\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "8",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=UNICODE(0xD800)+UNICODE(13)\n",
            "8",
        ),
        (
            "#DIMS CONST S=UNICODE(0xD800)+UNICODE(13)\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "8",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=T+UNICODE(0xD800)\n#DIMS CONST T=\"z\"\n",
            "8",
        ),
        (
            "#DIMS CONST T=\"z\"\n#DIMS CONST S=T+UNICODE(0xD800)\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "8",
        ),
        (
            "#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=UNICODE(0xD7FF+1)\n",
            "7",
        ),
        (
            "#DIMS CONST S=UNICODE(0xD7FF+1)\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n",
            "7",
        ),
    ];
    for (declarations, count) in cases {
        let source =
            format!("{declarations}@SYSTEM_TITLE\nPRINTVL C\nPRINTFORML %\"foobar3LV\"%\nRETURN\n");
        assert_eq!(
            translated_constant_output(&source, true),
            format!("{count}\nfoobar3LV"),
            "{declarations}"
        );
    }
}

#[test]
fn translated_local_forward_utf16_constant_preserves_history() {
    let source = "@SYSTEM_TITLE\n#DIM CONST C=STRLENSU(S)+STRLENSU(\"foo\")\n#DIMS CONST S=UNICODE(0xD800)+\"z\"\nPRINTVL C\nPRINTFORML %\"foobar3LV\"%\nRETURN\n";
    assert_eq!(translated_constant_output(source, true), "8\nfoobar3LV");
}

#[test]
fn translated_forward_constant_array_indices_preserve_history() {
    for index in ["STRLENSU(\"foo\")", "(STRLENSU(\"foo\")-6)"] {
        for (declaration, read, expected) in [
            (
                "#DIMS CONST S,10=UNICODE(0xD800),\"b\",\"c\",\"d\",\"e\",\"f\",UNICODE(0xD800),\"h\",\"i\",\"j\"",
                "STRLENSU(S:INDEX)",
                7,
            ),
            (
                "#DIMS CONST S,10=\"z\",\"b\",\"c\",\"d\",\"e\",\"f\",\"z\",\"h\",\"i\",\"j\"",
                "STRLENSU(S:INDEX)",
                7,
            ),
            ("#DIM CONST S,10=1,2,3,4,5,6,1,8,9,10", "S:INDEX", 7),
        ] {
            let read = read.replace("INDEX", index);
            let constant = format!("#DIM CONST C={read}+STRLENSU(\"foo\")");
            for declarations in [
                format!("{constant}\n{declaration}"),
                format!("{declaration}\n{constant}"),
            ] {
                let source = format!(
                    "{declarations}\n@SYSTEM_TITLE\nPRINTVL C\nPRINTFORML %\"foobar3LV\"%\nRETURN\n"
                );
                assert_eq!(
                    translated_constant_output(&source, true),
                    format!("{expected}\nfoobar3LV"),
                    "{declarations}"
                );
            }
        }
    }
}

#[test]
fn implicit_translation_uses_source_tables_all_reads_and_recent_name_fallback() {
    let mut translations = brera_core::TranslationTables::default();
    translations.tables.insert(
        "Abl".into(),
        vec![
            ("ABLNAME".into(), "Abl translated".into()),
            ("skill".into(), "Skill".into()),
        ],
    );
    translations.tables.insert(
        "ALL".into(),
        vec![
            ("measure".into(), "界".into()),
            ("item".into(), "道具".into()),
        ],
    );
    let rows = translations.tables.get_mut("ALL").unwrap();
    rows.extend((0..150).rev().map(|n| (format!("key{n}"), n.to_string())));
    rows.push(("item".into(), "ignored duplicate".into()));
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        translations,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIMS ABLNAME\n#DIMS HOLD\n@SYSTEM_TITLE\nABLNAME = \"skill\"\nHOLD = ABLNAME\nPRINTFORML %\"ABLNAME\"%\nPRINTFORML %\"skill\",8%\nPRINTFORML %\"item３LV\"%\nPRINTFORML %\"item𝟙LV\"%\nPRINTVL STRLENSU(\"measure\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected translated output");
    };
    assert_eq!(
        output_text(&ops),
        "Abl translated\n   Skill\n道具３LV\nitem𝟙LV\n1"
    );
}

#[test]
fn implicit_translation_uses_the_complete_source_name_marker() {
    let translations = brera_core::TranslationTables {
        tables: [
            (
                "EQUIP".into(),
                vec![("Foo".into(), "EW".into()), ("Name".into(), "Wrong".into())],
            ),
            (
                "TEQUIP".into(),
                vec![
                    ("Foo".into(), "TC".into()),
                    ("Name".into(), "Correct".into()),
                ],
            ),
        ]
        .into(),
        ..brera_core::TranslationTables::default()
    };
    let initial_variables = ["EQUIPNAME", "TEQUIPNAME"]
        .into_iter()
        .map(|name| BundleVariable {
            name: name.into(),
            indices: vec![0],
            value: Some(InitialValue::String("Name".into())),
            dimensions: None,
            forbidden: false,
        })
        .collect();
    let program = compile_bundle(ProgramBundle {
        translations,
        initial_variables,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTFORML %\"Foo\"% %TEQUIPNAME:0%\nPRINTFORML %\"Foo\"% %EQUIPNAME:0%\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected translated output");
    };
    assert_eq!(output_text(&ops), "TC Correct\nEW Wrong");
}

#[test]
fn tr_name_preserves_source_case_and_uses_exact_string_keys() {
    let mut project_config = ProjectConfig::default();
    project_config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(1));
    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            project_config: Some(project_config),
            initial_variables: vec![BundleVariable {
                name: "ABLNAME".into(),
                indices: vec![0],
                value: Some(InitialValue::String("Mind".into())),
                dimensions: None,
                forbidden: false,
            }],
            index_names: vec![brera_core::IndexName {
                variable: "ABL".into(),
                dimension: 0,
                name: "Mind".into(),
                index: 0,
                source: "ABL.csv".into(),
            }],
            translations: brera_core::TranslationTables {
                tables: [(
                    "Abl".into(),
                    vec![("Mind".into(), "Spirit".into())],
                )]
                .into(),
                ..brera_core::TranslationTables::default()
            },
            sources: vec![ProgramSource {
                path: "ERB/TR_NAME.ERB".into(),
                text: "@SYSTEM_TITLE\nPRINTSL TR_NAME(\"ABL\", \"Mind\")\nPRINTSL TR_NAME(\"ABL\", 0)\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile TR_NAME fixture"),
    );
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected translated TR_NAME output");
    };
    assert_eq!(output_text(&ops), "Spirit\nSpirit");

    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            project_config: Some(ProjectConfig {
                runtime_values: [("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(1))]
                    .into(),
                ..ProjectConfig::default()
            }),
            initial_variables: vec![BundleVariable {
                name: "ABLNAME".into(),
                indices: vec![0],
                value: Some(InitialValue::String("Mind".into())),
                dimensions: None,
                forbidden: false,
            }],
            index_names: vec![brera_core::IndexName {
                variable: "ABL".into(),
                dimension: 0,
                name: "Mind".into(),
                index: 0,
                source: "ABL.csv".into(),
            }],
            sources: vec![ProgramSource {
                path: "ERB/TR_NAME.ERB".into(),
                text: "@SYSTEM_TITLE\nPRINTSL TR_NAME(\"ABL\", \"MIND\")\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile exact-key fixture"),
    );
    assert!(matches!(
        vm.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_TR_NAME_KEY"
    ));
}

#[test]
fn tr_name_rejects_empty_stale_and_duplicate_numeric_names() {
    for argument in ["\"\"", "\"Alias\"", "1"] {
        let mut vm = Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                project_config: Some(ProjectConfig {
                    runtime_values: [("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(1))]
                        .into(),
                    ..ProjectConfig::default()
                }),
                initial_variables: vec![
                    BundleVariable {
                        name: "ABLNAME".into(),
                        indices: vec![0],
                        value: Some(InitialValue::String("Mind".into())),
                        dimensions: None,
                        forbidden: false,
                    },
                    BundleVariable {
                        name: "ABLNAME".into(),
                        indices: vec![1],
                        value: Some(InitialValue::String("Mind".into())),
                        dimensions: None,
                        forbidden: false,
                    },
                ],
                index_names: vec![
                    brera_core::IndexName {
                        variable: "ABL".into(),
                        dimension: 0,
                        name: "Mind".into(),
                        index: 0,
                        source: "ABL.csv".into(),
                    },
                    brera_core::IndexName {
                        variable: "ABL".into(),
                        dimension: 0,
                        name: "Alias".into(),
                        index: 1,
                        source: "ABL.ERD".into(),
                    },
                ],
                sources: vec![ProgramSource {
                    path: "ERB/TR_NAME.ERB".into(),
                    text: format!("@SYSTEM_TITLE\nPRINTSL TR_NAME(\"ABL\", {argument})\nRETURN\n"),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile invalid-key fixture"),
        );
        assert!(
            matches!(
                vm.run(1_000),
                VmEvent::Fault { fault } if fault.code == "E_TR_NAME_KEY"
            ),
            "key argument {argument}"
        );
    }
}

#[test]
fn form_preserves_unpaired_utf16_units_with_width_and_all_translation() {
    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            translations: brera_core::TranslationTables {
                tables: [("ALL".into(), vec![("unused".into(), "translated".into())])]
                    .into(),
                ..brera_core::TranslationTables::default()
            },
            sources: vec![ProgramSource {
                path: "ERB/FORM.ERB".into(),
                text: "#DIMS RAW\n@SYSTEM_TITLE\nRAW = UNICODE(0xD800)\nPRINTSL STRFORM(\"%RAW%\")\nPRINTSL STRFORM(\"%RAW,0%\")\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile raw FORM fixture"),
    );
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected FORM output");
    };
    let values: Vec<Vec<u16>> = ops
        .iter()
        .filter_map(|op| match op {
            OutputOp::Text { text } => Some(text.to_utf16()),
            _ => None,
        })
        .collect();
    assert_eq!(values, vec![vec![0xd800], vec![0xd800]]);
}

#[test]
fn form_width_uses_configured_encoded_byte_count() {
    for language in [
        brera_core::EastAsianLanguage::Japanese,
        brera_core::EastAsianLanguage::Korean,
        brera_core::EastAsianLanguage::ChineseHans,
        brera_core::EastAsianLanguage::ChineseHant,
    ] {
        let project_config = ProjectConfig {
            east_asian_language: language,
            ..ProjectConfig::default()
        };
        let mut vm = Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                project_config: Some(project_config),
                sources: vec![ProgramSource {
                    path: "ERB/FORM.ERB".into(),
                    text: "#DIMS VALUE\n@SYSTEM_TITLE\nVALUE = UNICODE(162)\nPRINTSL STRFORM(\"%VALUE,2%\")\nRETURN\n".into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile encoded FORM width fixture"),
        );
        let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
            panic!("expected FORM output");
        };
        let values: Vec<Vec<u16>> = ops
            .iter()
            .filter_map(|op| match op {
                OutputOp::Text { text } => Some(text.to_utf16()),
                _ => None,
            })
            .collect();
        assert_eq!(values, vec![vec![162]], "language {language:?}");
    }
}

#[test]
fn form_fallback_translates_valid_substrings_without_losing_raw_units() {
    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            translations: brera_core::TranslationTables {
                tables: [("Abl".into(), vec![("skill".into(), "Skill".into())])].into(),
                ..brera_core::TranslationTables::default()
            },
            sources: vec![ProgramSource {
                path: "ERB/FORM.ERB".into(),
                text: "#DIMS RAW\n@SYSTEM_TITLE\nRAW '= \"skill\" + UNICODE(0xD800)\nPRINTSL STRFORM(\"%RAW%\")\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile raw FORM fallback fixture"),
    );
    vm.data
        .translation_memory
        .recent
        .push(super::super::RecentTranslation {
            original: "skill".into(),
            table: brera_core::TranslationTable::Abl,
        });
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected FORM fallback output");
    };
    let value = ops.iter().find_map(|op| match op {
        OutputOp::Text { text } => Some(text.to_utf16()),
        _ => None,
    });
    assert_eq!(
        value,
        Some("Skill".encode_utf16().chain([0xd800]).collect())
    );
}

#[test]
fn translation_keeps_unpaired_utf16_units_outside_exact_keys() {
    let translations = brera_core::TranslationTables {
        tables: [("Abl".into(), vec![("�".into(), "replacement".into())])].into(),
        ..brera_core::TranslationTables::default()
    };
    let mut raw_read = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            translations: translations.clone(),
            sources: vec![ProgramSource {
                path: "ERB/TR_NAME.ERB".into(),
                text: "#DIMS ABLNAME\n@SYSTEM_TITLE\nABLNAME = UNICODE(0xD800)\nPRINTSL ABLNAME\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile raw translation fixture"),
    );
    let VmEvent::OutputBatch { ops } = raw_read.run(1_000) else {
        panic!("expected raw translation output");
    };
    assert_eq!(
        ops.iter().find_map(|op| match op {
            OutputOp::Text { text } => Some(text.to_utf16()),
            _ => None,
        }),
        Some(vec![0xd800])
    );

    let mut raw_name = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            translations: translations.clone(),
            initial_variables: vec![BundleVariable {
                name: "ABLNAME".into(),
                indices: vec![0],
                value: Some(InitialValue::String("�".into())),
                dimensions: None,
                forbidden: false,
            }],
            sources: vec![ProgramSource {
                path: "ERB/TR_NAME.ERB".into(),
                text: "@SYSTEM_TITLE\nPRINTSL TR_NAME(\"ABL\", UNICODE(0xD800))\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile raw TR_NAME fixture"),
    );
    assert!(matches!(
        raw_name.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_TR_NAME_KEY"
    ));

    let mut replacement_name = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            translations,
            initial_variables: vec![BundleVariable {
                name: "ABLNAME".into(),
                indices: vec![0],
                value: Some(InitialValue::String("�".into())),
                dimensions: None,
                forbidden: false,
            }],
            sources: vec![ProgramSource {
                path: "ERB/TR_NAME.ERB".into(),
                text: "@SYSTEM_TITLE\nPRINTSL TR_NAME(\"ABL\", \"�\")\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile replacement TR_NAME fixture"),
    );
    let VmEvent::OutputBatch { ops } = replacement_name.run(1_000) else {
        panic!("expected translated TR_NAME output");
    };
    assert_eq!(output_text(&ops), "replacement");
}

#[test]
fn dynamic_tr_name_uses_declared_string_layouts() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        initial_variables: vec![BundleVariable {
            name: "ABLNAME".into(),
            indices: vec![0],
            value: Some(InitialValue::String("Mind".into())),
            dimensions: None,
            forbidden: false,
        }],
        translations: brera_core::TranslationTables {
            tables: [("Abl".into(), vec![("Mind".into(), "Spirit".into())])].into(),
            ..brera_core::TranslationTables::default()
        },
        sources: vec![ProgramSource {
            path: "ERB/DYNAMIC.ERB".into(),
            text: "#DIMS MYTABLE\n@SYSTEM_TITLE\nMYTABLE '= \"ABL\"\nPRINTSL TR_NAME(MYTABLE, 0)\nPRINTSL STRFORM(\"%TR_NAME(MYTABLE,0)%\")\nCALL TEST\nPRINTVL RESULT\nRETURN\n@TEST\nRETURNFORM STRLENS(TR_NAME(MYTABLE,0))\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }).expect("compile dynamic TR_NAME fixture");
    assert!(program.skipped_functions.is_empty());
    let mut vm = Vm::new(program);
    let mut output = Vec::new();
    for _ in 0..1000 {
        match vm.run(1000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output_text(&output), "Spirit\nSpirit\n6");
                return;
            }
            event => panic!("unexpected VM event: {event:?}"),
        }
    }
    panic!("dynamic TR_NAME did not finish");
}
