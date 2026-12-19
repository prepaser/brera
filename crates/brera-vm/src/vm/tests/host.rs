use super::*;

#[test]
fn savechara_rejects_slots_removed_by_later_arguments() {
    let mut runtime = vm(
        "#DIM GLOBAL MARKER\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nCFLAG:1:0 = 77\nSAVECHARA \"x\", \"y\", 1, LATER()\nRETURN\n@LATER\n#FUNCTION\nMARKER = 9\nDELCHARA 1\nRETURNF 0\n",
    );
    assert!(
        matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_CHARACTER_RANGE")
    );
    assert_eq!(runtime.integer_variable("MARKER"), 9);
    assert_eq!(runtime.data.character_count, 1);
}

#[test]
fn selected_character_save_keeps_order_and_only_selected_values() {
    let program = compile_bundle(ProgramBundle {
        project_config: Some(ProjectConfig {
            system_save_in_binary: true,
            ..ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "#DIM CHARADATA SAVEDATA CVAR, 20\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut runtime = Vm::new(program);
    let variable = runtime.variable_ids["CVAR"];
    runtime.data.character_count = 3;
    for (slot, value) in [(0, 11), (1, 99), (2, 22)] {
        runtime.set_internal(variable, vec![slot, 1], Value::Int(value));
    }
    runtime
        .data
        .sparse_defaults
        .insert(variable, vec![2], vec![5], Value::Int(7));
    let document = runtime.character_document("selected".into(), &[2, 0]);
    for (entries, expected, default) in [
        (&document.characters[0], 22, Some(7)),
        (&document.characters[1], 11, None),
    ] {
        let entry = entries.iter().find(|entry| entry.key == "CVAR").unwrap();
        let SavePayload::SparseIntArray {
            values,
            default_ranges,
            ..
        } = &entry.value
        else {
            panic!("expected sparse character array");
        };
        assert_eq!(values, &[(1, expected)]);
        assert_eq!(default_ranges.first().map(|range| range.value), default);
    }
}

#[test]
fn find_data_rejects_wrong_host_response_without_losing_pending_expression() {
    let mut runtime = vm("@SYSTEM_TITLE\nPRINTVL FIND_CHARADATA(\"*\")\nRETURN\n");
    let VmEvent::HostRequest { id, .. } = runtime.run(1_000) else {
        panic!("expected path request");
    };
    let before = serde_json::to_value(runtime.snapshot()).unwrap();
    assert!(
        runtime
            .resume_host(id, HostResponse::Integer { value: 0 })
            .is_err()
    );
    assert_eq!(serde_json::to_value(runtime.snapshot()).unwrap(), before);
    runtime
        .resume_host(
            id,
            HostResponse::Paths {
                paths: vec![],
                found: false,
            },
        )
        .unwrap();
    assert!(matches!(runtime.run(1_000), VmEvent::OutputBatch { ops } if output_text(&ops) == "0"));
}

#[test]
fn savedata_checks_slot_before_evaluating_description() {
    let mut runtime = vm("@SYSTEM_TITLE\nSAVEDATA -1, GETLINESTR(\"x\")\nRETURN\n");
    assert!(
        matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_SAVEDATA_SLOT")
    );
}

#[test]
fn savedata_snapshot_preserves_slot_while_description_suspends() {
    let mut runtime = vm("@SYSTEM_TITLE\nSAVEDATA 3, GETLINESTR(\"x\")\nRETURN\n");
    let VmEvent::HostRequest { id, .. } = runtime.run(1_000) else {
        panic!("expected description request");
    };
    let mut restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    restored
        .resume_host(
            id,
            HostResponse::Text {
                value: "saved".into(),
            },
        )
        .unwrap();
    let VmEvent::HostRequest {
        request: HostRequest::WriteSaveData { path, document, .. },
        ..
    } = restored.run(1_000)
    else {
        panic!("expected save request");
    };
    assert!(path.ends_with("save03.sav"));
    assert_eq!(document.description, "saved");
}

#[test]
fn savechara_checks_each_slot_before_evaluating_the_next() {
    let mut runtime = vm(
        "#DIM GLOBAL MARKER\n@SYSTEM_TITLE\nADDVOIDCHARA\nSAVECHARA \"x\", \"y\", 99, LATER()\nRETURN\n@LATER\n#FUNCTION\nMARKER = 77\nRETURNF 0\n",
    );
    assert!(
        matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_CHARACTER_RANGE")
    );
    assert_eq!(runtime.integer_variable("MARKER"), 0);
}

#[test]
fn savechara_snapshot_retains_character_count_at_argument_boundary() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nSAVECHARA \"x\", \"y\", GETTIME(), LATER()\nRETURN\n@LATER\n#FUNCTION\nADDVOIDCHARA\nRETURNF 1\n",
    );
    let VmEvent::HostRequest { id, .. } = runtime.run(1_000) else {
        panic!("expected clock request");
    };
    let snapshot = runtime.snapshot();
    let mut invalid = snapshot.clone();
    let Some(PendingExpression::Values { continuation, .. }) =
        invalid.pending_expressions.last_mut()
    else {
        panic!("expected save continuation");
    };
    let ExpressionContinuation::SaveCharaStage {
        character_count, ..
    } = continuation.as_mut()
    else {
        panic!("expected staged save continuation");
    };
    *character_count = None;
    assert!(matches!(
        Vm::restore(runtime.program.clone(), invalid),
        Err(SnapshotError::Malformed("pending expression"))
    ));
    let mut restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    restored
        .resume_host(
            id,
            HostResponse::Clock {
                packed: 0,
                text: String::new(),
                milliseconds: 0,
            },
        )
        .unwrap();
    assert!(
        matches!(restored.run(1_000), VmEvent::Fault { fault } if fault.code == "E_CHARACTER_RANGE")
    );
}

#[test]
fn loaddata_discards_abandoned_expression_continuations() {
    let source = "@SYSTEM_TITLE\nPRINTVL F()\nPRINTL OLD-CONTINUATION\nRETURN\n@F\n#FUNCTION\nLOADDATA 0\nRETURNF 42\n@SYSTEM_LOADEND\nPRINTL LOADED\nRETURN\n@SHOW_SHOP\nPRINTL SHOP\nINPUT\nRETURN\n@USERSHOP\nRETURN\n";
    let mut runtime = vm(source);
    let document = runtime.save_document(String::new()).unwrap();
    let VmEvent::HostRequest { id, .. } = runtime.run(1_000) else {
        panic!("expected load request");
    };
    runtime
        .resume_host(
            id,
            HostResponse::SaveData {
                document: Some(document),
            },
        )
        .unwrap();
    let mut output = String::new();
    for _ in 0..20 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => {
                assert!(output.contains("LOADED"));
                assert!(output.contains("SHOP"));
                assert!(!output.contains("OLD-CONTINUATION"));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("expected shop input");
}

#[test]
fn runtime_defaults_match_emuera_initialization() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nPRINTFORML {ASSI}:{TARGET}:{EJAC:0}:{LASTLOAD_NO}:{LASTLOAD_VERSION}:%LASTLOAD_TEXT%\nRETURN\n",
    );
    assert_eq!(runtime.integer_variable("ASSI"), -1);
    assert_eq!(runtime.integer_variable("TARGET"), 1);
    assert_eq!(
        runtime.get(runtime.variable_ids["EJAC"], &[0]),
        &Value::Int(10_000)
    );
    assert_eq!(runtime.integer_variable("LASTLOAD_NO"), -1);
    assert_eq!(runtime.integer_variable("LASTLOAD_VERSION"), -1);
    assert_eq!(runtime.string_variable("LASTLOAD_TEXT"), "");
    runtime.set_named_indexed("EJAC", 0, Value::Int(1));
    runtime.reset_data_variables().unwrap();
    assert_eq!(
        runtime.get(runtime.variable_ids["EJAC"], &[0]),
        &Value::Int(10_000)
    );
}

#[test]
fn reset_global_restores_declaration_initializers() {
    let mut runtime = vm(
        "#DIM GLOBAL SAVEDATA VALUE = 7\n#DIMS GLOBAL SAVEDATA LABELS, 3 = \"initial\"\n@SYSTEM_TITLE\nRETURN\n",
    );
    runtime.set_named_internal("VALUE", Value::Int(9));
    runtime.set_named_indexed("LABELS", 0, Value::String("changed0"));
    runtime.set_named_indexed("LABELS", 1, Value::String("changed"));
    runtime.set_named_indexed("LABELS", 2, Value::String("changed2"));
    runtime.reset_global_variables().unwrap();
    assert_eq!(runtime.integer_variable("VALUE"), 7);
    assert_eq!(
        runtime
            .get(runtime.variable_ids["LABELS"], &[0])
            .as_string(),
        "initial"
    );
    assert_eq!(
        runtime
            .get(runtime.variable_ids["LABELS"], &[1])
            .as_string(),
        "changed"
    );
    assert_eq!(
        runtime
            .get(runtime.variable_ids["LABELS"], &[2])
            .as_string(),
        "changed2"
    );
}

#[test]
fn load_global_reset_preserves_omitted_values() {
    let mut runtime = vm("#DIM GLOBAL SAVEDATA VALUE = 7\n@SYSTEM_TITLE\nRETURN\n");
    runtime.set_named_internal("VALUE", Value::Int(9));
    runtime.reset_global_variables_for_load().unwrap();
    assert_eq!(runtime.integer_variable("VALUE"), 9);
}

#[test]
fn legacy_text_global_array_load_overlays_only_the_saved_prefix() {
    let mut runtime = vm("#DIM GLOBAL SAVEDATA CURRENT, 2\n@SYSTEM_TITLE\nRETURN\n");
    runtime.set_named_indexed("CURRENT", 0, Value::Int(42));
    runtime.set_named_indexed("CURRENT", 1, Value::Int(10));
    runtime
        .load_global_entry_with_text_overlay(
            &SaveEntry {
                key: "CURRENT".into(),
                value: SavePayload::IntArray {
                    dimensions: vec![1],
                    values: vec![42],
                },
            },
            true,
            &mut Default::default(),
        )
        .unwrap();
    assert_eq!(
        runtime.get(runtime.variable_ids["CURRENT"], &[0]).as_int(),
        42
    );
    assert_eq!(
        runtime.get(runtime.variable_ids["CURRENT"], &[1]).as_int(),
        10
    );
}

#[test]
fn legacy_multidimensional_global_overlays_recorded_cells() {
    let mut runtime = vm("#DIM GLOBAL SAVEDATA CURRENT, 2, 3\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["CURRENT"];
    for row in 0..2 {
        for column in 0..3 {
            runtime.set_internal(variable, vec![row, column], Value::Int(9));
        }
    }
    let entry = SaveEntry {
        key: "CURRENT".into(),
        value: SavePayload::LegacyIntArray {
            dimensions: vec![2, 3],
            rows: vec![crate::LegacyIntRow {
                coordinates: vec![1],
                values: vec![0, 5],
            }],
        },
    };
    runtime
        .validate_global_entries(std::slice::from_ref(&entry))
        .unwrap();
    runtime.reset_global_variables_for_load().unwrap();
    runtime
        .load_global_entry_with_text_overlay(&entry, true, &mut Default::default())
        .unwrap();
    assert_eq!(runtime.get(variable, &[0, 0]).as_int(), 9);
    assert_eq!(runtime.get(variable, &[1, 0]).as_int(), 0);
    assert_eq!(runtime.get(variable, &[1, 1]).as_int(), 5);
    assert_eq!(runtime.get(variable, &[1, 2]).as_int(), 9);
}

#[test]
fn expression_suspend_fault_clears_input_wait() {
    let mut runtime =
        vm("@SYSTEM_TITLE\nPRINTVL BLOCKING()\nRETURN\n@BLOCKING()\n#FUNCTION\nINPUT\nRETURNF 1\n");
    assert!(matches!(
        runtime.run(1_000),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_EXPR_SUSPEND"
    ));
    let snapshot = runtime.snapshot();
    assert!(snapshot.waiting.is_none());
    assert!(!snapshot.system_input);
}

#[test]
fn replacing_a_loaded_data_table_invalidates_query_plans() {
    let config = ExtendedDataConfig {
        save_data_tables: vec!["query".into()],
        ..ExtendedDataConfig::default()
    };
    let mut runtime = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    let mut first = DataTable::new();
    assert!(first.add_column("left".into(), crate::data_table::DataKind::Int64, true));
    first
        .add_row(&[("left".into(), crate::data_table::DataValue::Int(1))])
        .unwrap();
    runtime.data.data_tables.insert("query".into(), first);
    assert_eq!(
        runtime
            .finish_data_table_select_with_generation(
                &"query".into(),
                Some("left >= 1"),
                None,
                None,
                None,
                Span::default(),
            )
            .unwrap(),
        1
    );

    let mut replacement = DataTable::new();
    assert!(replacement.add_column("right".into(), crate::data_table::DataKind::Int64, true));
    replacement
        .add_row(&[("right".into(), crate::data_table::DataValue::Int(1))])
        .unwrap();
    let (schema, data) = crate::data_table_xml::to_xml("query", &replacement).unwrap();
    let entry = SaveEntry {
        key: "query".into(),
        value: SavePayload::DataTable { schema, data },
    };
    let mut tables = runtime
        .validate_extended_entries(
            std::slice::from_ref(&entry),
            super::super::persistence::ExtendedSaveScope::Slot,
        )
        .unwrap();
    runtime
        .load_extended_entry(
            &entry,
            super::super::persistence::ExtendedSaveScope::Slot,
            &mut tables,
        )
        .unwrap();
    assert_eq!(
        runtime
            .finish_data_table_select_with_generation(
                &"query".into(),
                Some("right >= 1"),
                None,
                None,
                None,
                Span::default(),
            )
            .unwrap(),
        1
    );
}

#[test]
fn loadglobal_does_not_import_save_only_extended_data() {
    let config = ExtendedDataConfig {
        save_data_tables: vec!["save-only".into()],
        ..ExtendedDataConfig::default()
    };
    let mut runtime = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    let table = DataTable::new();
    let (schema, data) = crate::data_table_xml::to_xml("save-only", &table).unwrap();
    runtime
        .load_global_entry(&SaveEntry {
            key: "save-only".into(),
            value: SavePayload::DataTable { schema, data },
        })
        .unwrap();
    assert!(
        !runtime
            .data
            .data_tables
            .contains_key(&brera_core::EraString::from("save-only"))
    );
}

fn character_int_array_entry(vm: &Vm, name: &str, values: &[i64]) -> SaveEntry {
    let variable = vm.variable_ids[name];
    SaveEntry {
        key: name.into(),
        value: SavePayload::IntArray {
            dimensions: vm.program.variable_layouts[variable as usize]
                .dimensions
                .clone(),
            values: values.to_vec(),
        },
    }
}

fn character_sparse_int_entry(vm: &Vm, name: &str, value: i64) -> SaveEntry {
    let variable = vm.variable_ids[name];
    SaveEntry {
        key: name.into(),
        value: SavePayload::SparseIntArray {
            dimensions: vm.program.variable_layouts[variable as usize]
                .dimensions
                .clone(),
            default: 0,
            default_ranges: Vec::new(),
            values: vec![(0, value)],
        },
    }
}

fn character_load_vm() -> Vm {
    let mut project_config = ProjectConfig {
        system_save_in_binary: true,
        ..ProjectConfig::default()
    };
    project_config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(0));
    Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            project_config: Some(project_config),
            sources: vec![ProgramSource {
                path: "ERB/LOADCHARA.ERB".into(),
                text: "#DIM CHARADATA SAVEDATA CUSTOM_SAVE, 2\n#DIM CHARADATA SAVEDATA cflag, 2\n#DIM CHARADATA SAVEDATA OMITTED_SAVE, 2\n#DIM CHARADATA UNSAVED_TEMP, 2\n@SYSTEM_TITLE\nCFLAG:0:0 = 0\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap(),
    )
}

#[test]
fn loadchara_respects_savedata_section_metadata_and_case() {
    let mut vm = character_load_vm();
    let entries = vec![
        character_sparse_int_entry(&vm, "CFLAG", 99),
        character_int_array_entry(&vm, "CUSTOM_SAVE", &[11, 12]),
        character_int_array_entry(&vm, "cflag", &[41, 42]),
        character_int_array_entry(&vm, "OMITTED_SAVE", &[21, 22]),
        character_int_array_entry(&vm, "UNSAVED_TEMP", &[31, 32]),
    ];
    let policy = vm.character_load_policy(&["CUSTOM_SAVE".into(), "cflag".into()]);

    vm.validate_character_entries(&entries, &policy).unwrap();
    for entry in &entries {
        vm.load_character_entry(entry, 0, &policy);
    }

    assert_eq!(vm.get(vm.variable_ids["CFLAG"], &[0, 0]).as_int(), 99);
    assert_eq!(vm.get(vm.variable_ids["CUSTOM_SAVE"], &[0, 1]).as_int(), 12);
    assert_eq!(vm.get(vm.variable_ids["cflag"], &[0, 1]).as_int(), 42);
    assert_eq!(vm.get(vm.variable_ids["OMITTED_SAVE"], &[0, 1]).as_int(), 0);
    assert_eq!(vm.get(vm.variable_ids["UNSAVED_TEMP"], &[0, 1]).as_int(), 0);

    let wrong_section = vm.character_load_policy(&["CFLAG".into()]);
    let misplaced_builtin = character_sparse_int_entry(&vm, "CFLAG", 101);
    vm.validate_character_entries(std::slice::from_ref(&misplaced_builtin), &wrong_section)
        .unwrap();
    vm.load_character_entry(&misplaced_builtin, 1, &wrong_section);
    assert_eq!(vm.get(vm.variable_ids["CFLAG"], &[1, 0]).as_int(), 0);

    let legacy = vm.character_load_policy(&[]);
    let saved = character_int_array_entry(&vm, "OMITTED_SAVE", &[51, 52]);
    vm.load_character_entry(&saved, 2, &legacy);
    assert_eq!(
        vm.get(vm.variable_ids["OMITTED_SAVE"], &[2, 1]).as_int(),
        52
    );
}

#[test]
fn loadchara_does_not_apply_relation_template_defaults_to_omitted_fields() {
    let config = ProjectConfig {
        relation_default: 7,
        ..ProjectConfig::default()
    };
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/LOADCHARA.ERB".into(),
            text: "@SYSTEM_TITLE\nLOADCHARA \"legacy\"\nPRINTVL RELATION:0:0\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::HostRequest { id, request } = vm.run(100) else {
        panic!("LOADCHARA must request a character file");
    };
    assert_eq!(
        request,
        HostRequest::ReadDataFile {
            path: "dat/chara_legacy.dat".into(),
            file_type: 3,
        }
    );
    vm.resume_host(
        id,
        HostResponse::SaveData {
            document: Some(crate::SaveDocument {
                legacy_text: false,
                code: 0,
                version: 0,
                description: String::new(),
                characters: vec![Vec::new()],
                variables: Vec::new(),
                user_character_variables: Vec::new(),
            }),
        },
    )
    .unwrap();
    let mut halted = false;
    for _ in 0..10 {
        if matches!(vm.run(100), VmEvent::Halt { .. }) {
            halted = true;
            break;
        }
    }
    assert!(halted, "LOADCHARA fixture did not halt");
    let relation = vm.variable_ids["RELATION"];
    assert_eq!(vm.get(relation, &[0, 0]), &Value::Int(0));
}

#[test]
fn save_requests_preserve_binary_compression_policy() {
    for binary in [false, true] {
        for zip in [false, true] {
            let mut config = ProjectConfig {
                system_save_in_binary: binary,
                ..ProjectConfig::default()
            };
            config.runtime_values.insert(
                "ZipSaveData".into(),
                brera_core::ProjectConfigValue::Int(i64::from(zip)),
            );
            let program = compile_bundle(ProgramBundle {
                project_config: Some(config),
                sources: vec![ProgramSource {
                    path: "ERB/SAVE.ERB".into(),
                    text: "@SYSTEM_TITLE\nSAVEGLOBAL\nRETURN\n".into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .unwrap();
            let mut runtime = Vm::new_without_load_label(program);
            let VmEvent::HostRequest {
                request:
                    HostRequest::WriteDataFile {
                        compressed,
                        binary: actual,
                        ..
                    },
                ..
            } = runtime.run(100)
            else {
                panic!("SAVEGLOBAL must request a file write");
            };
            assert_eq!(actual, binary);
            assert_eq!(compressed, binary && zip);
        }
    }
}

#[test]
fn save_global_serialization_fault_preserves_buffered_output() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SAVE.ERB".into(),
            text: concat!(
                "@SYSTEM_TITLE\n",
                "RESULT = DT_CREATE(\"db\")\n",
                "RESULT = DT_COLUMN_ADD(\"db\", UNICODE(0xD800), \"string\")\n",
                "PRINTL before\n",
                "SAVEGLOBAL\n",
                "RETURN\n",
            )
            .into(),
            layer: 0,
        }],
        extended_data: ExtendedDataConfig {
            global_data_tables: vec!["db".into()],
            ..ExtendedDataConfig::default()
        },
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut runtime = Vm::new_without_load_label(program);

    let VmEvent::OutputBatch { ops } = runtime.run(100) else {
        panic!("SAVEGLOBAL must flush output before reporting a serialization fault");
    };
    assert_eq!(output_text(&ops), "before");
    assert!(matches!(
        runtime.run(1),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_SAVE_DATA"
    ));
}

#[test]
fn load_global_preserves_static_extended_data_and_rolls_back_failed_loads() {
    let config = ExtendedDataConfig {
        global_maps: vec!["global-map".into()],
        static_maps: vec!["static-map".into()],
        global_xmls: vec!["global-xml".into()],
        static_xmls: vec!["static-xml".into()],
        global_data_tables: vec!["global-dt".into()],
        static_data_tables: vec!["static-dt".into()],
        ..ExtendedDataConfig::default()
    };
    let source = {
        let mut vm = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config.clone());
        vm.data.string_maps.insert(
            "global-map".into(),
            [("key".into(), "from-save".into())].into_iter().collect(),
        );
        vm.data
            .xml_documents
            .insert("global-xml".into(), "<value>from-save</value>".into());
        let mut table = DataTable::new();
        table.add_row(&[]).unwrap();
        vm.data.data_tables.insert("global-dt".into(), table);
        vm.global_document().unwrap()
    };

    let mut runtime = vm_with_extended("@SYSTEM_TITLE\nLOADGLOBAL\nRETURN\n", config.clone());
    runtime.data.string_maps.insert(
        "global-map".into(),
        [("key".into(), "before-load".into())].into_iter().collect(),
    );
    runtime.data.string_maps.insert(
        "static-map".into(),
        [("key".into(), "static".into())].into_iter().collect(),
    );
    runtime
        .data
        .xml_documents
        .insert("global-xml".into(), "<value>before-load</value>".into());
    runtime
        .data
        .xml_documents
        .insert("static-xml".into(), "<value>static</value>".into());
    let mut global_table = DataTable::new();
    global_table.add_row(&[]).unwrap();
    global_table.add_row(&[]).unwrap();
    runtime
        .data
        .data_tables
        .insert("global-dt".into(), global_table);
    let mut static_table = DataTable::new();
    static_table.add_row(&[]).unwrap();
    runtime
        .data
        .data_tables
        .insert("static-dt".into(), static_table);

    let VmEvent::HostRequest { id, request } = runtime.run(100) else {
        panic!("LOADGLOBAL must request a global document");
    };
    assert_eq!(
        request,
        HostRequest::ReadGlobalData {
            path: "global.sav".into()
        }
    );
    runtime
        .resume_host(
            id,
            HostResponse::SaveData {
                document: Some(source),
            },
        )
        .unwrap();
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
    assert_eq!(
        runtime.data.string_maps[&brera_core::EraString::from("global-map")]
            [&brera_core::EraString::from("key")],
        brera_core::EraString::from("from-save")
    );
    assert_eq!(
        runtime.data.string_maps[&brera_core::EraString::from("static-map")]
            [&brera_core::EraString::from("key")],
        brera_core::EraString::from("static")
    );
    assert_eq!(
        runtime.data.xml_documents[&brera_core::EraString::from("global-xml")],
        "<value>from-save</value>"
    );
    assert_eq!(
        runtime.data.xml_documents[&brera_core::EraString::from("static-xml")],
        "<value>static</value>"
    );
    assert_eq!(
        runtime.data.data_tables[&brera_core::EraString::from("global-dt")]
            .rows
            .len(),
        1
    );
    assert_eq!(
        runtime.data.data_tables[&brera_core::EraString::from("static-dt")]
            .rows
            .len(),
        1
    );

    let mut failed = vm_with_extended("@SYSTEM_TITLE\nLOADGLOBAL\nRETURN\n", config.clone());
    failed.data.string_maps.insert(
        "global-map".into(),
        [("key".into(), "before-failure".into())]
            .into_iter()
            .collect(),
    );
    failed.data.string_maps.insert(
        "static-map".into(),
        [("key".into(), "static".into())].into_iter().collect(),
    );
    failed
        .data
        .xml_documents
        .insert("global-xml".into(), "<value>before-failure</value>".into());
    failed
        .data
        .xml_documents
        .insert("static-xml".into(), "<value>static</value>".into());
    let mut failed_global = DataTable::new();
    failed_global.add_row(&[]).unwrap();
    failed
        .data
        .data_tables
        .insert("global-dt".into(), failed_global);
    let mut failed_static = DataTable::new();
    failed_static.add_row(&[]).unwrap();
    failed
        .data
        .data_tables
        .insert("static-dt".into(), failed_static);

    let VmEvent::HostRequest { id, .. } = failed.run(100) else {
        panic!("failed LOADGLOBAL must request a global document");
    };
    let mut invalid = runtime.global_document().unwrap();
    invalid
        .variables
        .iter_mut()
        .find(|entry| entry.key == "global-xml")
        .unwrap()
        .value = SavePayload::Xml("<broken".into());
    failed
        .resume_host(
            id,
            HostResponse::SaveData {
                document: Some(invalid),
            },
        )
        .unwrap();
    assert!(matches!(failed.run(100), VmEvent::Halt { .. }));
    assert_eq!(failed.integer_variable("RESULT"), 0);
    assert_eq!(
        failed.data.string_maps[&brera_core::EraString::from("global-map")]
            [&brera_core::EraString::from("key")],
        brera_core::EraString::from("before-failure")
    );
    assert_eq!(
        failed.data.string_maps[&brera_core::EraString::from("static-map")]
            [&brera_core::EraString::from("key")],
        brera_core::EraString::from("static")
    );
    assert_eq!(
        failed.data.xml_documents[&brera_core::EraString::from("global-xml")],
        "<value>before-failure</value>"
    );
    assert_eq!(
        failed.data.xml_documents[&brera_core::EraString::from("static-xml")],
        "<value>static</value>"
    );
    assert_eq!(
        failed.data.data_tables[&brera_core::EraString::from("global-dt")]
            .rows
            .len(),
        1
    );
    assert_eq!(
        failed.data.data_tables[&brera_core::EraString::from("static-dt")]
            .rows
            .len(),
        1
    );

    let mut reset = vm_with_extended("@SYSTEM_TITLE\nRESETGLOBAL\nRETURN\n", config);
    reset.data.string_maps.insert(
        "global-map".into(),
        [("key".into(), "global".into())].into_iter().collect(),
    );
    reset.data.string_maps.insert(
        "static-map".into(),
        [("key".into(), "static".into())].into_iter().collect(),
    );
    reset
        .data
        .xml_documents
        .insert("global-xml".into(), "<value>global</value>".into());
    reset
        .data
        .xml_documents
        .insert("static-xml".into(), "<value>static</value>".into());
    let mut global_table = DataTable::new();
    global_table.add_row(&[]).unwrap();
    reset
        .data
        .data_tables
        .insert("global-dt".into(), global_table);
    let mut static_table = DataTable::new();
    static_table.add_row(&[]).unwrap();
    reset
        .data
        .data_tables
        .insert("static-dt".into(), static_table);
    assert!(matches!(reset.run(100), VmEvent::Halt { .. }));
    assert!(reset.data.string_maps[&brera_core::EraString::from("global-map")].is_empty());
    assert!(reset.data.string_maps[&brera_core::EraString::from("static-map")].is_empty());
    assert!(
        !reset
            .data
            .xml_documents
            .contains_key(&brera_core::EraString::from("global-xml"))
    );
    assert!(
        !reset
            .data
            .xml_documents
            .contains_key(&brera_core::EraString::from("static-xml"))
    );
    assert_eq!(
        reset.data.data_tables[&brera_core::EraString::from("global-dt")]
            .rows
            .len(),
        0
    );
    assert_eq!(
        reset.data.data_tables[&brera_core::EraString::from("static-dt")]
            .rows
            .len(),
        0
    );
}

#[test]
fn registry_host_builtins_require_a_resumable_expression_context() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    for spec in brera_core::BUILTINS
        .iter()
        .filter(|spec| spec.suspension == brera_core::BuiltinSuspension::Host)
    {
        assert!(
            matches!(
                runtime.eval_builtin(spec.id, &[], brera_core::Span::default()),
                Err(VmEvent::Fault {
                    fault: RuntimeFault { code, .. }
                }) if code == "E_EXPR_SUSPEND_CONTEXT"
            ),
            "{} bypassed the registry host-suspension guard",
            spec.name
        );
    }
}

#[test]
fn savetext_rejects_unpaired_utf16_before_host_request() {
    let mut vm =
        vm("@SYSTEM_TITLE\nPRINTVL SAVETEXT(SUBSTRINGU(\"😀\", 0, 1), \"probe.txt\")\nRETURN\n");
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["0"])
        }
    );
    assert!(matches!(vm.run(1_000), VmEvent::Halt { .. }));
}

#[test]
fn mouse_input_records_button_modifiers_color_and_text() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTBUTTON \"seven\", 7\nINPUT 0, 1\nPRINTVL RESULT:1\nPRINTVL RESULT:2\nPRINTVL RESULT:3\nPRINTSL RESULTS:1\nRETURN\n",
    );
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected input");
    };
    vm.resume_input_with_mouse(
        generation,
        Value::Int(7),
        Some(MouseInput {
            button: 2,
            modifiers: 0x3_0000,
            map_color: 55,
            selected_text: Some("7".into()),
        }),
    )
    .unwrap();
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["2", "196608", "55", "7"])
        }
    );
}

#[test]
fn mouse_input_preserves_oneinput_values_when_configured() {
    let source =
        "@SYSTEM_TITLE\nPRINTBUTTON \"twelve\", 12\nONEINPUT 0, 1\nPRINTVL RESULT\nRETURN\n";
    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: Vec::new(),
            extended_data: brera_core::ExtendedDataConfig::default(),
            translations: brera_core::TranslationTables::default(),
            renames: Vec::new(),
            project_config: Some(ProjectConfig {
                allow_long_input_by_mouse: true,
                ..ProjectConfig::default()
            }),
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
        })
        .unwrap(),
    );
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected input");
    };
    vm.resume_input_with_mouse(
        generation,
        Value::Int(12),
        Some(MouseInput {
            button: 1,
            modifiers: 0,
            map_color: 0,
            selected_text: Some("12".into()),
        }),
    )
    .unwrap();
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["12"])
        }
    );
}

#[test]
fn resumes_command_host_requests_inside_expression_functions() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTSL SAVEINFO_EX()\nRETURN\n@SAVEINFO_EX\n#FUNCTIONS\nGETTIME\nRETURNF RESULTS\n",
    );
    let VmEvent::HostRequest { id, request } = vm.run(1_000) else {
        panic!("expression function did not request the clock");
    };
    assert_eq!(request, HostRequest::Clock);
    let program = vm.program.clone();
    vm = Vm::restore(program, vm.snapshot()).expect("restore expression host suspension");
    vm.resume_host(
        id,
        HostResponse::Clock {
            packed: 20300102030405,
            text: "2030/01/02 03:04:05".into(),
            milliseconds: 0,
        },
    )
    .unwrap();
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "2030/01/02 03:04:05".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn begin_shop_delegates_to_system_autosave_without_host_io() {
    let mut vm = vm("#DIM SAVED\n\
             @SYSTEM_TITLE\n\
             BEGIN FIRST\n\
             @EVENTFIRST\n\
             BEGIN SHOP\n\
             @SYSTEM_AUTOSAVE\n\
             SAVED = 1\n\
             RETURN\n\
             @SHOW_SHOP\n\
             RETURN\n\
             @USERSHOP\n\
             RETURN\n");
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::HostRequest { request, .. } => {
                panic!("SYSTEM_AUTOSAVE must own host I/O: {request:?}")
            }
            event => panic!("unexpected shop event: {event:?}"),
        }
    }
    assert_eq!(vm.integer_variable("SAVED"), 1);
}

#[test]
fn host_expression_round_trips_without_restarting_the_instruction() {
    let source = "@SYSTEM_TITLE\nPRINTVL 10 + EXISTFILE(\"data/game.dat\")\nPRINTL done\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::FileExists {
            path: ref requested,
        },
    } = event
    else {
        panic!("expected file existence request");
    };
    assert_eq!(requested, "data/game.dat");

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();

    let resumed = restored.snapshot();
    let mut resumed_again = vm(source);
    resumed_again.apply_snapshot(resumed).unwrap();
    assert_eq!(
        resumed_again.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "11".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "done".into()
                },
                OutputOp::Newline,
            ],
        }
    );
    assert!(matches!(
        resumed_again.run(100),
        VmEvent::Halt { result: 0 }
    ));
}

#[test]
fn host_response_type_mismatch_keeps_the_expression_waiting() {
    let source = "@SYSTEM_TITLE\nPRINTVL 10 + EXISTFILE(\"data/game.dat\")\nPRINTL done\nRETURN\n";
    let mut vm = vm(source);
    let event = vm.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::FileExists { .. },
    } = event
    else {
        panic!("expected file existence request");
    };

    assert!(matches!(
        vm.resume_host(id, HostResponse::Text { value: "wrong".into() }),
        Err(RuntimeFault { code, .. }) if code == "E_HOST_RESPONSE"
    ));
    assert_eq!(vm.run(100), event);

    vm.resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "11".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "done".into()
                },
                OutputOp::Newline,
            ],
        }
    );
}

#[test]
fn resumed_host_request_is_removed_from_pending_event() {
    let source = "@SYSTEM_TITLE\nPRINTL before\nGETTIME\nRETURN\n";
    let mut original = vm(source);
    assert!(matches!(original.run(100), VmEvent::OutputBatch { .. }));
    let snapshot = original.snapshot();
    let Some(VmEvent::HostRequest { id, .. }) = snapshot.pending_event else {
        panic!("expected buffered host request");
    };
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    let restored_id = match restored.restore_event() {
        Some(VmEvent::HostRequest { id, .. }) => id,
        event => panic!("expected restored host request, got {event:?}"),
    };
    assert_eq!(restored_id, id);
    assert_eq!(
        restored
            .resume_host(restored_id, HostResponse::Unit)
            .unwrap_err()
            .code,
        "E_HOST_RESPONSE"
    );
    assert!(
        matches!(restored.restore_event(), Some(VmEvent::HostRequest { id: pending_id, .. }) if pending_id == id)
    );
    restored
        .resume_host(
            restored_id,
            HostResponse::Clock {
                packed: 20300102030405,
                text: "2030/01/02 03:04:05".into(),
                milliseconds: 0,
            },
        )
        .unwrap();
    assert!(!matches!(
        restored.restore_event(),
        Some(VmEvent::HostRequest { .. })
    ));
    assert!(matches!(restored.run(100), VmEvent::Halt { .. }));
}

#[test]
fn terminal_host_error_consumes_pending_host_request() {
    let source = "@SYSTEM_TITLE\nPRINTL before\nGETTIME\nRETURN\n";
    let mut original = vm(source);
    assert!(matches!(original.run(100), VmEvent::OutputBatch { .. }));
    let snapshot = original.snapshot();
    let Some(VmEvent::HostRequest { id, .. }) = snapshot.pending_event else {
        panic!("expected buffered host request");
    };
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    let restored_id = match restored.restore_event() {
        Some(VmEvent::HostRequest { id, .. }) => id,
        event => panic!("expected restored host request, got {event:?}"),
    };
    assert_eq!(restored_id, id);
    assert!(matches!(
        restored.resume_host(
            restored_id,
            HostResponse::Error {
                message: "clock unavailable".into(),
            },
        ),
        Err(RuntimeFault { code, .. }) if code == "E_HOST_REQUEST"
    ));
    assert!(restored.snapshot().halted);
    assert!(matches!(
        restored.restore_event(),
        Some(VmEvent::Halt { .. })
    ));
    assert!(matches!(restored.run(100), VmEvent::Halt { .. }));
}

#[test]
fn expression_clock_errors_are_terminal_and_preserve_the_host_message() {
    for builtin in ["GETTIME", "GETTIMES", "GETSECOND", "GETMILLISECOND"] {
        let mut runtime = vm(&format!("@SYSTEM_TITLE\nPRINTVL {builtin}()\nRETURN\n"));
        let VmEvent::HostRequest { id, request } = runtime.run(100) else {
            panic!("{builtin} did not request the clock");
        };
        assert_eq!(request, HostRequest::Clock);
        let fault = runtime
            .resume_host(
                id,
                HostResponse::Error {
                    message: "clock unavailable".into(),
                },
            )
            .unwrap_err();
        assert_eq!(fault.code, "E_HOST_REQUEST");
        assert_eq!(&*fault.message, "clock unavailable");
        assert!(matches!(
            runtime.restore_event(),
            Some(VmEvent::Halt { .. })
        ));
    }
}

#[test]
fn expression_clock_type_mismatch_keeps_the_request_recoverable() {
    let mut runtime = vm("@SYSTEM_TITLE\nPRINTVL GETTIME()\nRETURN\n");
    let event = runtime.run(100);
    let VmEvent::HostRequest { id, request } = event.clone() else {
        panic!("GETTIME did not request the clock");
    };
    assert_eq!(request, HostRequest::Clock);
    assert!(matches!(
        runtime.resume_host(id, HostResponse::Integer { value: 0 }),
        Err(RuntimeFault { code, .. }) if code == "E_HOST_RESPONSE"
    ));
    assert_eq!(runtime.run(100), event);
}

#[test]
fn body_local_initializer_can_suspend_for_host_expression() {
    let source = "@SYSTEM_TITLE\nVARI WIDTH = STRLENS(GETLINESTR(\"-=\"))\nPRINTVL WIDTH\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::LineString { pattern },
    } = &event
    else {
        panic!("expected line-string request, got {event:?}");
    };
    assert_eq!(pattern, "-=");
    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(
            *id,
            HostResponse::Text {
                value: "-=-=-=".into(),
            },
        )
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "6".into() }, OutputOp::Newline,],
        }
    );
}

#[test]
fn frame_local_initializer_can_suspend_before_parameter_binding() {
    let source = "@SYSTEM_TITLE\nCALL PROBE, 17\nRETURN\n@PROBE(ARG)\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"─\"))\nPRINTVL ARG\nPRINTVL WIDTH\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::LineString { pattern },
    } = &event
    else {
        panic!("expected frame initializer line-string request, got {event:?}");
    };
    assert_eq!(pattern, "─");
    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(
            *id,
            HostResponse::Text {
                value: "──".into()
            },
        )
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["17", "2"]),
        }
    );
}

#[test]
fn entry_local_initializer_can_suspend_before_system_title_body() {
    let source =
        "@SYSTEM_TITLE\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"─\"))\nPRINTVL WIDTH\nRETURN\n";
    let mut runtime = vm(source);
    let event = runtime.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::LineString { pattern },
    } = event
    else {
        panic!("expected startup line-string request, got {event:?}");
    };
    assert_eq!(pattern, "─");
    runtime
        .resume_host(
            id,
            HostResponse::Text {
                value: "──".into()
            },
        )
        .unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["2"]),
        }
    );
}

#[test]
fn synchronous_short_circuit_initializer_keeps_nested_expression_call() {
    let source = "#DIM FLAG\n@SYSTEM_TITLE\nFLAG = 0\nPRINTVL PROBE()\nRETURN\n@PROBE()\n#FUNCTION\n#DIM DYNAMIC WIDTH = FLAG && STRLENSU(GETLINESTR(\"─\"))\nRETURNF 7\n";
    let mut runtime = vm(source);
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["7"]),
        }
    );
}

#[test]
fn background_image_forms_preserve_literal_macro_names() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "ERB/DEFS.ERH".into(),
                text: "#DEFINE TOKEN OTHER\n#DEFINE DEPTH 3\n#DEFINE OPACITY 127\n#DEFINE LOOPWORD LOOPWORD\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: concat!(
                    "@SYSTEM_TITLE\n",
                    "SETBGIMAGE TOKEN{DEPTH,2}, {DEPTH,2}, {OPACITY}\n",
                    "REMOVEBGIMAGE TOKEN{DEPTH,2}\n",
                    "SETBGIMAGE LOOPWORD\n",
                    "REMOVEBGIMAGE LOOPWORD\n",
                    "RETURN\n",
                ).into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    }).unwrap();
    assert!(program.skipped_functions.is_empty());
    let mut vm = Vm::new(program);
    for expected in [
        HostRequest::SetBackgroundImage {
            name: "TOKEN 3".into(),
            depth: 3,
            opacity: 127,
        },
        HostRequest::RemoveBackgroundImage {
            name: "TOKEN 3".into(),
        },
        HostRequest::SetBackgroundImage {
            name: "LOOPWORD".into(),
            depth: 0,
            opacity: 255,
        },
        HostRequest::RemoveBackgroundImage {
            name: "LOOPWORD".into(),
        },
    ] {
        let VmEvent::HostRequest { id, request } = vm.run(100) else {
            panic!("expected background image request");
        };
        assert_eq!(request, expected);
        vm.resume_host(id, HostResponse::Unit).unwrap();
    }
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn audio_commands_cross_the_typed_host_boundary() {
    let mut vm = vm("@SYSTEM_TITLE\nPLAYBGM \"title.ogg\"\nSETBGMVOLUME 75\nSTOPBGM\nRETURN\n");
    vm.result = 41;
    let VmEvent::HostRequest {
        id,
        request:
            HostRequest::Audio {
                command,
                path,
                value,
            },
    } = vm.run(100)
    else {
        panic!("expected audio request");
    };
    assert_eq!(command, AudioCommand::PlayBgm);
    assert_eq!(path.as_deref(), Some("title.ogg"));
    assert_eq!(value, None);
    vm.resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();
    assert_eq!(vm.result, 41);

    let VmEvent::HostRequest {
        id,
        request:
            HostRequest::Audio {
                command,
                path,
                value,
            },
    } = vm.run(100)
    else {
        panic!("expected volume request");
    };
    assert_eq!(command, AudioCommand::SetBgmVolume);
    assert_eq!(path, None);
    assert_eq!(value, Some(75));
    vm.resume_host(id, HostResponse::Unit).unwrap();
    assert_eq!(vm.result, 41);

    assert!(matches!(
        vm.run(100),
        VmEvent::HostRequest {
            request: HostRequest::Audio {
                command: AudioCommand::StopBgm,
                ..
            },
            ..
        }
    ));
}

#[test]
fn audio_host_failures_fault_at_the_command_span() {
    let mut vm = vm("@SYSTEM_TITLE\nPLAYSOUND \"broken.ogg\", 3\nRETURN\n");
    let VmEvent::HostRequest { id, .. } = vm.run(100) else {
        panic!("expected audio request");
    };
    let fault = vm
        .resume_host(
            id,
            HostResponse::Error {
                message: "incompatible sound file".into(),
            },
        )
        .unwrap_err();
    assert_eq!(fault.code, "E_AUDIO_HOST");
    assert_eq!(fault.span.line, 2);
}

#[test]
fn host_command_arguments_share_the_expression_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nAWAIT SLOW(5)\nPLAYBGM SLOW(7)\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 10\nNEXT\nRETURNF V\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).unwrap();
    let timer_id = loop {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::HostRequest {
                id,
                request: HostRequest::Timer { milliseconds: 5 },
            } => break id,
            event => panic!("unexpected event: {event:?}"),
        }
    };
    vm.resume_host(timer_id, HostResponse::Unit).unwrap();
    loop {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::HostRequest {
                request:
                    HostRequest::Audio {
                        command: AudioCommand::PlayBgm,
                        path,
                        value: None,
                    },
                ..
            } => {
                assert_eq!(path.as_deref(), Some("7"));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
}

#[test]
fn graphics_commands_cross_the_typed_host_boundary() {
    let mut vm = vm("@SYSTEM_TITLE\nGCREATE 4, 32, 16\nGCLEAR 4, 0xFF112233\nRETURN\n");
    let VmEvent::HostRequest {
        id,
        request:
            HostRequest::Graphics {
                command: GraphicsCommand::Created,
                arguments,
                ..
            },
    } = vm.run(100)
    else {
        panic!("expected create guard");
    };
    assert_eq!(arguments, [Value::Int(4)]);
    vm.resume_host(id, HostResponse::Integer { value: 0 })
        .unwrap();
    let VmEvent::HostRequest {
        id,
        request: HostRequest::Graphics {
            command, arguments, ..
        },
    } = vm.run(100)
    else {
        panic!("expected graphics request");
    };
    assert_eq!(command, GraphicsCommand::Create);
    assert_eq!(arguments, [Value::Int(4), Value::Int(32), Value::Int(16)]);
    vm.resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();

    let VmEvent::HostRequest {
        id,
        request:
            HostRequest::Graphics {
                command: GraphicsCommand::Created,
                ..
            },
    } = vm.run(100)
    else {
        panic!("expected clear guard");
    };
    vm.resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();
    assert!(matches!(
        vm.run(100),
        VmEvent::HostRequest {
            request: HostRequest::Graphics {
                command: GraphicsCommand::Clear,
                ..
            },
            ..
        }
    ));
}

#[test]
fn graphics_pixel_x_is_checked_before_y_after_the_resource_guard() {
    let cases = [
        (
            "PRINTVL SPRITEGETCOLOR(\"S\", 2147483648, TOUCH())",
            true,
            true,
            true,
        ),
        (
            "PRINTVL GGETCOLOR(7, 2147483648, TOUCH())",
            false,
            true,
            true,
        ),
        (
            "SPRITEGETCOLOR \"S\", 2147483648, TOUCH()",
            true,
            true,
            true,
        ),
        ("GGETCOLOR 7, 2147483648, TOUCH()", false, true, true),
        ("GGETCOLOR 7, -2147483649, TOUCH()", false, true, true),
        (
            "PRINTVL SPRITEGETCOLOR(\"S\", 2147483648, TOUCH())",
            true,
            false,
            false,
        ),
        (
            "PRINTVL GGETCOLOR(7, 2147483648, TOUCH())",
            false,
            false,
            false,
        ),
        (
            "PRINTVL SPRITEGETCOLOR(\"S\", 0, TOUCH())",
            true,
            true,
            false,
        ),
        ("PRINTVL GGETCOLOR(7, 0, TOUCH())", false, true, false),
        (
            "PRINTVL GGETCOLOR(7, 2147483647, TOUCH())",
            false,
            true,
            false,
        ),
    ];
    for (statement, sprite, exists, should_fault) in cases {
        for restore in [false, true] {
            let source = format!(
                "#DIM SIDE\n@SYSTEM_TITLE\n{statement}\nRETURN\n@TOUCH\n#FUNCTION\nSIDE += 1\nRETURNF 0\n"
            );
            let mut runtime = vm(&source);
            let mut terminal = false;
            for _ in 0..500 {
                match runtime.run(if restore { 1 } else { 1_000 }) {
                    VmEvent::HostRequest { id, request } => {
                        let response = match request {
                            HostRequest::SpriteCreated { .. } if sprite => {
                                HostResponse::SpriteCreated {
                                    value: i64::from(exists),
                                    generation: u64::from(exists),
                                }
                            }
                            HostRequest::Graphics {
                                command: GraphicsCommand::Created,
                                ..
                            } if !sprite => HostResponse::Integer {
                                value: i64::from(exists),
                            },
                            HostRequest::Graphics {
                                command: GraphicsCommand::SpriteGetColor | GraphicsCommand::GetColor,
                                ..
                            } if exists && !should_fault => HostResponse::Integer { value: 1 },
                            request => panic!("{statement}: unexpected request {request:?}"),
                        };
                        runtime.resume_host(id, response).unwrap();
                        continue;
                    }
                    VmEvent::Fault { fault } => {
                        assert!(should_fault, "{statement}: {fault:?}");
                        assert_eq!(fault.code, "E_HOST_REQUEST");
                        terminal = true;
                        break;
                    }
                    VmEvent::Halt { .. } => {
                        assert!(!should_fault, "{statement}");
                        terminal = true;
                        break;
                    }
                    VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
                    event => panic!("{statement}: unexpected event {event:?}"),
                }
                if restore {
                    runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
                }
            }
            assert!(terminal, "{statement}, restore={restore}");
            assert_eq!(
                runtime.integer_variable("SIDE"),
                i64::from(exists && !should_fault)
            );
        }
    }
}

#[test]
fn sprite_commands_cross_the_typed_host_boundary() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nSPRITECREATE \"S\", 4\nSPRITESETPOS \"S\", 1, 2\nSPRITEMOVE \"S\", 3, 4\nSPRITEANIMECREATE \"A\", 8, 8\nSPRITEANIMEADDFRAME \"A\", 4, 0, 0, 8, 8, 0, 0, 10\nSPRITEGETCOLOR \"S\", 0, 0\nSPRITEDISPOSE \"S\"\nSPRITEDISPOSEALL 0\nRETURN\n",
    );
    let expected = [
        GraphicsCommand::SpriteCreate,
        GraphicsCommand::SpriteSetPosition,
        GraphicsCommand::SpriteMove,
        GraphicsCommand::SpriteAnimeCreate,
        GraphicsCommand::SpriteAnimeAddFrame,
        GraphicsCommand::SpriteGetColor,
        GraphicsCommand::SpriteDispose,
        GraphicsCommand::SpriteDisposeAll,
    ];
    for expected in expected {
        let (id, command) = loop {
            match vm.run(100) {
                VmEvent::HostRequest {
                    id,
                    request: HostRequest::SpriteCreated { .. },
                } => {
                    let creating = matches!(
                        expected,
                        GraphicsCommand::SpriteCreate | GraphicsCommand::SpriteAnimeCreate
                    );
                    vm.resume_host(
                        id,
                        HostResponse::Integer {
                            value: i64::from(!creating),
                        },
                    )
                    .unwrap();
                }
                VmEvent::HostRequest {
                    id,
                    request:
                        HostRequest::Graphics {
                            command: GraphicsCommand::Created,
                            ..
                        },
                } => {
                    vm.resume_host(id, HostResponse::Integer { value: 1 })
                        .unwrap();
                }
                VmEvent::HostRequest {
                    id,
                    request: HostRequest::Graphics { command, .. },
                } => break (id, command),
                event => panic!("expected sprite graphics request: {event:?}"),
            }
        };
        assert_eq!(command, expected);
        vm.resume_host(id, HostResponse::Integer { value: 1 })
            .unwrap();
    }
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn project_config_drives_replace_dependent_semantics() {
    let config = ProjectConfig {
        money_label: "원".into(),
        money_first: false,
        draw_line_string: "=".into(),
        exp_levels: vec![0, 2, 8],
        ..ProjectConfig::default()
    };
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: brera_core::ExtendedDataConfig::default(),
        translations: brera_core::TranslationTables::default(),
        renames: Vec::new(),
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTSL MONEYSTR(12)\nPRINTVL GETEXPLV(7, 2)\nDRAWLINE\nRETURN\n"
                .into(),
            layer: 0,
        }],
    })
    .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "12원".into()
                },
                OutputOp::Newline,
                OutputOp::Text { text: "1".into() },
                OutputOp::Newline,
                OutputOp::Rule {
                    pattern: Some("=".into())
                },
            ]
        }
    );
}

#[test]
fn forbidden_variables_fault_when_accessed() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: vec![BundleVariable {
            name: "GLOBAL".into(),
            indices: Vec::new(),
            value: None,
            dimensions: None,
            forbidden: true,
        }],
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: brera_core::ExtendedDataConfig::default(),
        translations: brera_core::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTVL GLOBAL:0\nRETURN\n".into(),
            layer: 0,
        }],
    })
    .unwrap();
    let mut vm = Vm::new(program);
    assert!(matches!(
        vm.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_FORBIDDEN_VARIABLE"
    ));
}

#[test]
fn frame_array_initializers_write_each_value_before_the_next() {
    for expr in [
        "A:0 + (0 && STRLENS(GETLINESTR(\"x\")))",
        "A:0 + STRLENS(GETLINESTR(\"x\"))",
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nCALL PROBE\nRETURN\n@PROBE\n#DIM DYNAMIC A, 2 = 5, {expr}\nPRINTVL A:0\nPRINTVL A:1\nRETURN\n"
        );
        let mut runtime = vm(&source);
        let expected = if expr.contains("0 &&") { "5" } else { "7" };
        let mut output = Vec::new();
        loop {
            let event = runtime.run(1);
            let mut restored = vm(&source);
            restored.apply_snapshot(runtime.snapshot()).unwrap();
            runtime = restored;
            match event {
                VmEvent::Yield => {}
                VmEvent::HostRequest { .. } => {
                    let VmEvent::HostRequest { id, .. } = runtime.run(1) else {
                        panic!("expected restored host request");
                    };
                    runtime
                        .resume_host(id, HostResponse::Text { value: "xx".into() })
                        .unwrap();
                }
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Halt { .. } => {
                    assert_eq!(output, text_lines(&["5", expected]));
                    break;
                }
                event => panic!("unexpected event: {event:?}"),
            }
        }
    }
}

#[test]
fn frame_array_initializers_share_the_run_budget() {
    let values = std::iter::once("0 && STRLENS(GETLINESTR(\"x\"))")
        .chain(std::iter::repeat_n("A:0 + 1", 127))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "@SYSTEM_TITLE\nCALL PROBE\nRETURN\n@PROBE\n#DIM DYNAMIC A, 128 = {values}\nPRINTVL A:127\nRETURN\n"
    );
    for budget in [1, 10_000] {
        let mut runtime = vm(&source);
        let program = runtime.program.clone();
        let mut yields = 0;
        let mut output = Vec::new();
        for _ in 0..1_024 {
            let event = runtime.run(budget);
            runtime = Vm::restore(program.clone(), runtime.snapshot()).unwrap();
            match event {
                VmEvent::Yield => yields += 1,
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
        }
        assert_eq!(output, text_lines(&["1"]));
        if budget == 1 {
            assert!(yields >= 127, "initializer work must consume the budget");
        } else {
            assert!(yields <= 1, "initializer yielded {yields} times");
        }
    }
}
