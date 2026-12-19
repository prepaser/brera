use super::*;
use crate::vm::ExpressionSink;
use crate::vm::train::{TrainStage, TrainTask};

#[test]
fn snapshot_restores_tail_forwarded_reference_parameters() {
    for arguments in ["DATA, DATA", "ALIAS, DATA"] {
        let source = "@SYSTEM_TITLE\nCALL OUTER\nRETURN\n\
                      @OUTER\n#DIM DYNAMIC BUFFER, 2\nBUFFER = 7, 8\n\
                      CALL BRIDGE, BUFFER\nPRINTFORML {BUFFER:0},{BUFFER:1}\nRETURN\n\
                      @BRIDGE(DATA)\n#DIM REF DATA\n#DIM REF ALIAS\n\
                      REF ALIAS, DATA\nJUMP LAST, TAIL_ARGS\nRETURN\n\
                      @LAST(LEFT, RIGHT)\n#DIM REF LEFT\n#DIM REF RIGHT\n\
                      INPUT\nLEFT:0 = 9\nRIGHT:1 = 10\nRETURN\n"
            .replace("TAIL_ARGS", arguments);
        let mut original = vm(&source);
        let generation = run_to_input(&mut original);
        let snapshot = original.snapshot();
        assert!(snapshot.call_stack.iter().any(|frame| {
            frame
                .tail_reference_sources
                .iter()
                .any(|variable| original.program.variable_layouts[*variable as usize].reference)
        }));
        assert_eq!(
            original.evaluate_expression("1 + 2").unwrap(),
            Value::Int(3)
        );
        let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
        restored.resume_input(generation, Value::Int(0)).unwrap();
        assert_eq!(
            restored.run(100),
            VmEvent::OutputBatch {
                ops: text_lines(&["9,10"]),
            }
        );
        assert!(matches!(restored.run(100), VmEvent::Halt { .. }));
        assert!(restored.data.reference_storages.is_empty());
    }
}

fn extended_document(entry: SaveEntry) -> crate::SaveDocument {
    crate::SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![entry],
        user_character_variables: Vec::new(),
    }
}

#[test]
fn loading_a_registered_map_over_the_snapshot_count_rolls_back() {
    let config = ExtendedDataConfig {
        save_maps: vec!["overflow".into()],
        ..ExtendedDataConfig::default()
    };
    let mut runtime = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    for index in 0..super::persistence::MAX_SNAPSHOT_STRING_MAPS {
        runtime
            .data
            .string_maps
            .insert(format!("map-{index}").into(), StringMap::new());
    }
    let before = runtime.data.string_maps.clone();
    let document = extended_document(SaveEntry {
        key: "overflow".into(),
        value: SavePayload::Map(Vec::new()),
    });
    assert!(runtime.load_document(0, &document).is_err());
    assert_eq!(runtime.data.string_maps, before);
}

#[test]
fn failed_load_restores_translation_memory_after_initializers() {
    let config = ExtendedDataConfig {
        save_maps: vec!["overflow".into()],
        ..ExtendedDataConfig::default()
    };
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        translations: brera_core::TranslationTables {
            tables: [(
                "ALL".into(),
                vec![
                    ("original".into(), "translated".into()),
                    ("other".into(), "other-translated".into()),
                ],
            )]
            .into(),
            ..brera_core::TranslationTables::default()
        },
        extended_data: config,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIMS CONST ORIGINAL = \"original\"\n#DIMS HOLD = @\"%ORIGINAL,0%\"\n#DIMS SENT = \"other\"\n@SYSTEM_TITLE\nPRINTSL STRFORM(\"%SENT,0%\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile translation rollback fixture");
    let mut runtime = Vm::new(program);
    loop {
        if matches!(runtime.run(100_000), VmEvent::Halt { .. }) {
            break;
        }
    }
    assert_eq!(
        runtime.data.translation_memory.last_ret.as_deref(),
        Some("other-translated")
    );
    for index in 0..super::persistence::MAX_SNAPSHOT_STRING_MAPS {
        runtime
            .data
            .string_maps
            .insert(format!("map-{index}").into(), StringMap::new());
    }
    let before = runtime.data.translation_memory.clone();
    let document = extended_document(SaveEntry {
        key: "overflow".into(),
        value: SavePayload::Map(Vec::new()),
    });
    assert!(runtime.load_document(0, &document).is_err());
    assert_eq!(runtime.data.translation_memory, before);
}

#[test]
fn failed_load_restores_output_from_initializers() {
    let mut runtime = vm(
        "#DIM GLOBAL SWITCH\n#DIM GLOBAL ZERO\n@SYSTEM_TITLE\n#DIMS WARNING = UNICODE(SWITCH ? 1 # 65)\n#DIM FAIL = SWITCH ? 1 / ZERO # 0\nINPUT\nPRINTVL LINECOUNT\nRETURN\n",
    );
    let generation = run_to_input(&mut runtime);
    runtime.set_internal(runtime.variable_ids["SWITCH"], Vec::new(), Value::Int(1));
    let snapshot = runtime.snapshot();
    let before = snapshot.output.clone();
    let mut control = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    let document = crate::SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: Vec::new(),
        user_character_variables: Vec::new(),
    };

    assert!(matches!(
        runtime.load_document(0, &document),
        Err(SaveError::Initialization(message)) if message.contains("E_DIV_ZERO")
    ));
    assert_eq!(runtime.snapshot().output, before);
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    control.resume_input(generation, Value::Int(0)).unwrap();
    let expected = control.run(100);
    assert!(matches!(expected, VmEvent::OutputBatch { .. }));
    assert_eq!(runtime.run(100), expected);
}

#[test]
fn failed_load_restores_dynamic_initializer_state() {
    let mut runtime = vm(
        "#DIMS GLOBAL SOURCE\n#DIM GLOBAL TRIGGER\n#DIM GLOBAL ZERO\n\
         @SYSTEM_TITLE\n\
         #DIM LENGTH = STRLENS(STRFORM(SOURCE))\n\
         #DIM FAIL = TRIGGER ? 1 / ZERO # 0\n\
         INPUT\nRETURN\n",
    );
    let generation = run_to_input(&mut runtime);
    runtime
        .compile_dynamic_form("existing", Span::default())
        .unwrap();
    runtime
        .mutate_variables(&[
            ("SOURCE".into(), Value::String("fresh literal")),
            ("TRIGGER".into(), Value::Int(1)),
        ])
        .unwrap();
    let before = runtime.snapshot();
    let forms = runtime.dynamic_forms.clone();
    let document = crate::SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: Vec::new(),
        user_character_variables: Vec::new(),
    };

    assert!(matches!(
        runtime.load_document(0, &document),
        Err(SaveError::Initialization(message)) if message.contains("E_DIV_ZERO")
    ));
    assert_eq!(runtime.snapshot().runtime_strings, before.runtime_strings);
    assert_eq!(runtime.dynamic_forms, forms);
    assert_eq!(
        runtime.inspect(),
        Vm::restore(runtime.program.clone(), before)
            .unwrap()
            .inspect()
    );
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
}

#[test]
fn loading_a_registered_xml_over_the_snapshot_budget_rolls_back() {
    let config = ExtendedDataConfig {
        save_xmls: vec!["overflow".into()],
        ..ExtendedDataConfig::default()
    };
    let mut runtime = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    let body = "x".repeat(super::persistence::MAX_SNAPSHOT_XML_BYTES - 14);
    let existing = format!("<root>{body}</root>");
    runtime
        .data
        .xml_documents
        .insert("existing".into(), existing);
    let before = runtime.data.xml_documents.clone();
    let document = extended_document(SaveEntry {
        key: "overflow".into(),
        value: SavePayload::Xml("<root />".into()),
    });
    assert!(runtime.load_document(0, &document).is_err());
    assert_eq!(runtime.data.xml_documents, before);
}

#[test]
fn loading_a_registered_data_table_over_the_snapshot_count_rolls_back() {
    let config = ExtendedDataConfig {
        save_data_tables: vec!["overflow".into()],
        ..ExtendedDataConfig::default()
    };
    let mut runtime = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    for index in 0..super::persistence::MAX_SNAPSHOT_TABLES {
        runtime
            .data
            .data_tables
            .insert(format!("table-{index}").into(), DataTable::new());
    }
    let before = runtime.data.data_tables.clone();
    let (schema, data) = crate::data_table_xml::to_xml("overflow", &DataTable::new()).unwrap();
    let document = extended_document(SaveEntry {
        key: "overflow".into(),
        value: SavePayload::DataTable { schema, data },
    });
    assert!(runtime.load_document(0, &document).is_err());
    assert_eq!(runtime.data.data_tables, before);
}

fn vm_with_instruction_chunk_boundary() -> Vm {
    let mut source = String::from("@SYSTEM_TITLE\n");
    for _ in 0..4_100 {
        source.push_str("PRINTL x\n");
    }
    source.push_str("INPUT\nRETURN\n");
    vm(&source)
}

#[test]
fn scheduler_crosses_chunks_with_forward_and_backward_jumps() {
    let mut source = String::from("@SYSTEM_TITLE\nFOR I, 0, 2\n");
    for _ in 0..4_100 {
        source.push_str("X += 1\n");
    }
    source.push_str("NEXT\nINPUT\nRETURN\n");
    let mut runtime = vm(&source);
    for _ in 0..4 {
        match runtime.run(20_000) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => {
                assert_eq!(runtime.integer_variable("X"), 8_200);
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("chunk loop did not suspend");
}

#[test]
fn string_selectcase_temporaries_survive_snapshots() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nSELECTCASE \"literal\"\nCASE \"literal\"\nENDSELECT\nSELECTCASE SUBSTRING(\"value\", 0, 1)\nCASE \"v\"\nENDSELECT\nSELECTCASE TEXT_VALUE()\nCASE \"value\"\nENDSELECT\nINPUT\nRETURN\n@TEXT_VALUE\n#FUNCTIONS\nRETURNF \"value\"\n",
    );
    let event = loop {
        match vm.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => break event,
        }
    };
    assert!(matches!(event, VmEvent::NeedInput { .. }));
    Vm::restore(vm.program.clone(), vm.snapshot()).expect("typed SELECTCASE snapshot");
}

#[test]
fn hot_reload_maps_a_pc_across_instruction_store_chunks() {
    let mut runtime = vm_with_instruction_chunk_boundary();
    run_to_input(&mut runtime);
    assert!(runtime.snapshot().pc as usize > 4096);
    runtime.hot_reload(runtime.program.clone()).unwrap();
}

#[test]
fn snapshots_restore_a_pc_across_instruction_store_chunks() {
    let mut runtime = vm_with_instruction_chunk_boundary();
    run_to_input(&mut runtime);
    let snapshot = runtime.snapshot();
    assert!(snapshot.pc as usize > 4096);
    let restored = Vm::restore(runtime.program.clone(), snapshot.clone()).unwrap();
    assert_eq!(restored.snapshot(), snapshot);
}

#[test]
fn mixed_selectcase_expression_is_rejected_during_compilation() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nSELECTCASE 1 ? \"text\" # 0\nCASE \"text\"\nENDSELECT\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid function body diagnostics should be isolated");
    assert!(
        program
            .skipped_functions
            .iter()
            .flat_map(|function| &function.diagnostics)
            .any(|diagnostic| diagnostic.code == "E_VERIFY_TERNARY_TYPE")
    );
}

#[test]
fn snapshot_compacts_default_dense_state_with_a_call_frame() {
    let mut vm = vm(
        "#DIM BIG_A, 1000000\n#DIM BIG_B, 1000000\n#DIMS TEXT, 2\n#DIM ARG, 100\n#DIMS ARGS, 100\n@SYSTEM_TITLE\nARG:0 = 7\nARGS:0 =\nCALL CHILD\nPRINTVL ARG:0\nRETURN\n@CHILD\nINPUT\nRETURN\n",
    );
    let args = vm.variable_ids["ARGS"];
    assert!(vm.materialize_dense(args));
    let generation = loop {
        match vm.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::NeedInput { generation, .. } => break generation,
            event => panic!("unexpected dense snapshot event: {event:?}"),
        }
    };
    let variables = [
        *vm.variable_ids
            .iter()
            .find_map(|(name, variable)| (name == "BIG_A").then_some(variable))
            .expect("first dense variable") as usize,
        *vm.variable_ids
            .iter()
            .find_map(|(name, variable)| (name == "BIG_B").then_some(variable))
            .expect("second dense variable") as usize,
    ];
    assert!(vm.materialize_dense(variables[0] as u32));
    vm.data.dense_variables[variables[1]] = vm.data.dense_variables[variables[0]].clone();
    vm.data.dense_dirty[variables[1]] = Some(vec![false; 1_000_000]);
    vm.data.dense_dirty_indices[variables[1]] = Some(Vec::new());
    vm.set_internal(variables[0] as u32, vec![42], Value::Int(7));
    vm.set_internal(vm.variable_ids["TEXT"], vec![0], Value::String("preserved"));
    let view = serde_json::to_vec(&vm.snapshot_view()).unwrap();
    let compact = serde_json::to_vec(&vm.snapshot_compact()).unwrap();
    let difference = view
        .iter()
        .zip(&compact)
        .position(|(view, compact)| view != compact)
        .unwrap_or(view.len().min(compact.len()));
    assert!(
        view.len() == compact.len() && difference == view.len(),
        "snapshot view differs from compact snapshot at byte {difference}: view={:?}, compact={:?}, lengths=({}, {})",
        view.get(difference),
        compact.get(difference),
        view.len(),
        compact.len(),
    );
    assert!(vm.data.dense_variables[args as usize].is_some());
    assert!(
        vm.call_stack
            .iter()
            .flat_map(|frame| &frame.frame_state)
            .any(|state| state.variable == args && state.dense.is_some())
    );
    let snapshot = vm.snapshot();
    let arg = vm.variable_ids["ARG"];
    assert!(
        vm.call_stack
            .iter()
            .flat_map(|frame| &frame.frame_state)
            .any(|state| state.variable == args)
    );
    assert!(snapshot.dense_variables[arg as usize].is_some());
    assert!(snapshot.dense_variables[args as usize].is_none());
    assert!(
        snapshot
            .call_stack
            .iter()
            .flat_map(|frame| &frame.frame_state)
            .filter(|state| state.variable == args)
            .all(|state| state.dense.is_none()
                && state.dense_dirty.is_none()
                && state.dense_dirty_indices.is_none())
    );
    assert_eq!(
        snapshot.dense_variables[variables[0]].as_ref().unwrap()[42],
        Value::Int(7)
    );
    for variable in variables {
        if variable == variables[1] {
            assert!(snapshot.dense_variables[variable].is_none());
        }
        assert!(
            snapshot
                .call_stack
                .iter()
                .flat_map(|frame| &frame.frame_state)
                .filter(|state| state.variable as usize == variable)
                .all(|state| state.dense.is_none())
        );
    }
    let mut restored = Vm::restore(vm.program.clone(), snapshot).expect("compacted dense snapshot");
    assert_eq!(restored.get(variables[0] as u32, &[42]), &Value::Int(7));
    assert_eq!(
        restored.get(vm.variable_ids["TEXT"], &[0]),
        &Value::String("preserved")
    );
    restored.resume_input(generation, Value::Int(0)).unwrap();
    let mut halted = false;
    let mut output = String::new();
    for _ in 0..100 {
        match restored.run(100) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                halted = true;
                break;
            }
            event => panic!("restored dense snapshot did not return: {event:?}"),
        }
    }
    assert!(halted);
    assert_eq!(output, "7");
}

#[test]
fn snapshot_compaction_preserves_dense_values_over_sparse_defaults() {
    let mut runtime = vm(
        "#DIM SAVEDATA A, 1000\n#DIM I\n#DIM CHECK\n@SYSTEM_TITLE\nINPUT\nA:0 = 0\nVARSET A, 0\nCHECK = A:10\nCALL RECURSE, 1\nRETURN\n@RECURSE, ARG\n#DIM DYNAMIC TEMP, 997800\nFOR I, 0, 256\nTEMP:I = 1\nNEXT\nIF ARG > 0\nCALL RECURSE, ARG - 1\nELSE\nINPUT\nENDIF\nRETURN\n",
    );
    let generation = run_to_input(&mut runtime);
    let document = crate::SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: vec![SaveEntry {
            key: "A".into(),
            value: SavePayload::SparseIntArray {
                dimensions: vec![1000],
                default: 7,
                default_ranges: Vec::new(),
                values: Vec::new(),
            },
        }],
        user_character_variables: Vec::new(),
    };
    runtime.load_document(0, &document).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    run_to_input(&mut runtime);
    let variable = runtime.variable_ids["A"];
    assert_eq!(runtime.get(variable, &[10]), &Value::Int(0));
    assert!(
        runtime
            .data
            .sparse_defaults
            .iter()
            .any(|(id, _, _, _)| id == variable)
    );
    runtime.data.variables[variable as usize] = Value::Int(9);

    let snapshot = runtime.snapshot();
    assert!(snapshot.dense_variables[variable as usize].is_none());
    assert!(
        !snapshot
            .sparse_defaults
            .iter()
            .any(|entry| entry.variable == variable)
    );
    let restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    assert_eq!(restored.get(variable, &[10]), &Value::Int(0));

    let encoded = rmp_serde::to_vec_named(&runtime.snapshot_view()).unwrap();
    let snapshot = rmp_serde::from_slice::<crate::VmSnapshot>(&encoded).unwrap();
    let restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    assert_eq!(restored.get(variable, &[10]), &Value::Int(0));
    assert_eq!(runtime.get(variable, &[10]), &Value::Int(0));
}

#[test]
fn snapshot_compaction_keeps_nonzero_integer_defaults_dense() {
    let mut program = vm(
        "#DIM VALUES, 4\n#DIM BIG_A, 1000000\n#DIM BIG_B, 1000000\n@SYSTEM_TITLE\nINPUT\nRETURN\n",
    )
    .program;
    let variable = program
        .variables
        .iter()
        .position(|name| name == "VALUES")
        .unwrap();
    std::sync::Arc::make_mut(&mut program).variable_layouts[variable].default_int = 7;
    let mut vm = Vm::new(program);
    vm.data.dense_variables[variable] = Some(vec![Value::Int(7); 4]);
    let big_a = vm.variable_ids["BIG_A"] as usize;
    let big_b = vm.variable_ids["BIG_B"] as usize;
    vm.data.dense_variables[big_b] = vm.data.dense_variables[big_a].clone();
    vm.data.dense_dirty[big_b] = Some(vec![false; 1_000_000]);
    vm.data.dense_dirty_indices[big_b] = Some(Vec::new());
    let snapshot = vm.snapshot();
    assert!(snapshot.dense_variables[variable].is_some());
    assert!(snapshot.dense_variables[big_a].is_none());
    assert!(snapshot.dense_variables[big_b].is_none());
    let restored = Vm::restore(vm.program.clone(), snapshot).expect("nonzero defaults restore");
    assert_eq!(restored.get(variable as u32, &[0]), &Value::Int(7));
}

#[test]
fn execution_summary_survives_continuation_snapshots() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTL before\nINPUT\nRETURN\n");
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
    assert!(
        vm.inspect_execution()
            .builtins
            .iter()
            .any(|name| name == "PRINTL")
    );
    let snapshot = vm.snapshot();
    vm.apply_snapshot(snapshot).unwrap();
    let summary = vm.inspect_execution();
    assert_eq!(summary.functions, ["SYSTEM_TITLE"]);
    assert!(summary.builtins.iter().any(|name| name == "PRINTL"));
}

#[test]
fn default_title_load_cancel_returns_to_the_title() {
    let mut vm = default_title_vm("@EVENTFIRST\nINPUT\nRETURN\n", 1);
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected title input");
    };
    vm.resume_input(generation, Value::Int(1)).unwrap();
    for (path, remaining) in [("save00.sav", 1), ("save99.sav", 0)] {
        let VmEvent::HostRequest { id, request } = vm.run(100) else {
            panic!("expected save read");
        };
        assert_eq!(
            request,
            HostRequest::ReadSaveHeader {
                path: path.into(),
                scan_remaining: Some(remaining)
            }
        );
        vm.resume_host(id, HostResponse::SaveData { document: None })
            .unwrap();
    }
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected load menu input");
    };
    vm.resume_input(generation, Value::Int(100)).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected restored title");
    };
    assert!(output_text(&ops).contains("Default title"));
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
}

#[test]
fn hot_reload_preserves_stable_state_and_runs_new_code() {
    let mut runtime =
        vm("#DIM STATE\n@SYSTEM_TITLE\nSTATE = 7\nINPUT\nPRINTL old\nPRINTVL STATE\nRETURN\n");
    let VmEvent::NeedInput { generation, .. } = runtime.run(100) else {
        panic!("expected input");
    };
    let candidate =
        vm("#DIM STATE\n@SYSTEM_TITLE\nSTATE = 7\nINPUT\nPRINTL new\nPRINTVL STATE\nRETURN\n")
            .program;
    runtime.hot_reload(candidate).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["new", "7"])
        }
    );
}

#[test]
fn hot_reload_preserves_execution_diagnostics() {
    let source = "@SYSTEM_TITLE\nDRAWLINE -\nINPUT\nRETURN\n";
    let mut runtime = vm(source);
    assert!(matches!(runtime.run(100), VmEvent::OutputBatch { .. }));
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
    let execution = runtime.inspect_execution();
    let approximations = runtime.inspect_approximations();
    runtime.hot_reload(vm(source).program).unwrap();
    assert_eq!(runtime.inspect_execution(), execution);
    assert_eq!(runtime.inspect_approximations(), approximations);
}

#[test]
fn hot_reload_rejects_layout_changes_without_mutating_the_vm() {
    let mut runtime = vm("#DIM STATE, 2\n@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n");
    let VmEvent::NeedInput { generation, .. } = runtime.run(100) else {
        panic!("expected input");
    };
    let candidate = vm("#DIM STATE, 3\n@SYSTEM_TITLE\nINPUT\nPRINTL new\nRETURN\n").program;
    assert!(matches!(
        runtime.hot_reload(candidate),
        Err(HotReloadError::Layout(_))
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["old"])
        }
    );
}

#[test]
fn hot_reload_rejects_readonly_initial_value_changes() {
    let bundle = |value: &str| ProgramBundle {
        initial_variables: vec![BundleVariable {
            name: "ABLNAME".into(),
            indices: vec![2],
            value: Some(InitialValue::String(value.into())),
            dimensions: None,
            forbidden: false,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nINPUT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    };
    let mut runtime = Vm::new(compile_bundle(bundle("old")).unwrap());
    run_to_input(&mut runtime);
    let error = runtime.hot_reload(compile_bundle(bundle("new")).unwrap());
    assert!(matches!(
        error,
        Err(HotReloadError::Layout(issues))
            if issues.iter().any(|issue| matches!(
                issue,
                brera_core::ProgramLayoutIssue::State { component }
                    if component == "initialVariables"
            ))
    ));
}

#[test]
fn hot_reload_rejects_gamebase_version_definition_changes() {
    let bundle = |defined| ProgramBundle {
        gamebase_version_defined: defined,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nINPUT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    };
    let mut runtime = Vm::new(compile_bundle(bundle(false)).unwrap());
    run_to_input(&mut runtime);
    let error = runtime.hot_reload(compile_bundle(bundle(true)).unwrap());
    assert!(matches!(
        error,
        Err(HotReloadError::Layout(issues))
            if issues.iter().any(|issue| matches!(
                issue,
                brera_core::ProgramLayoutIssue::State { component }
                    if component == "gamebaseVersionDefined"
            ))
    ));
}

#[test]
fn hot_reload_rejects_active_parameter_target_changes() {
    let current =
        "@SYSTEM_TITLE\nCALL WORK, 7\nRETURN\n@WORK(ARG:0)\nINPUT\nPRINTVL ARG:0\nRETURN\n";
    let candidate =
        "@SYSTEM_TITLE\nCALL WORK, 7\nRETURN\n@WORK(ARG:1)\nINPUT\nPRINTVL ARG:1\nRETURN\n";
    let mut runtime = vm(current);
    let VmEvent::NeedInput { generation, .. } = runtime.run(100) else {
        panic!("expected input");
    };

    assert!(matches!(
        runtime.hot_reload(vm(candidate).program),
        Err(HotReloadError::Layout(_))
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["7"])
        }
    );
}

#[test]
fn hot_reload_preserves_breakpoints_and_rejects_constant_changes() {
    let source = "#DIM CONST LIMIT = 1\n@SYSTEM_TITLE\nINPUT\nPRINTVL LIMIT\nRETURN\n";
    let mut runtime = vm(source);
    assert_eq!(
        runtime.configure_debugger(vec![DebugBreakpoint {
            id: 9,
            source: 0,
            line: 4,
            condition: None,
            enabled: true,
        }]),
        vec![DebugBreakpointResolution {
            id: 9,
            resolved: true,
        }]
    );
    let VmEvent::NeedInput { generation, .. } = runtime.run(100) else {
        panic!("expected input");
    };
    runtime.hot_reload(vm(source).program).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(
        runtime.run(100),
        VmEvent::DebugPause {
            breakpoint_id: Some(9),
            ..
        }
    ));

    let mut incompatible = vm(source);
    assert!(matches!(incompatible.run(100), VmEvent::NeedInput { .. }));
    assert!(matches!(
        incompatible.hot_reload(
            vm("#DIM CONST LIMIT = 2\n@SYSTEM_TITLE\nINPUT\nPRINTVL LIMIT\nRETURN\n").program
        ),
        Err(HotReloadError::Layout(_))
    ));
}

#[test]
fn hot_reload_requires_stable_and_mappable_execution() {
    let source = "#DIM STATE\n@SYSTEM_TITLE\nSTATE = 7\nINPUT\nRETURN\n";
    let mut running = vm(source);
    assert_eq!(
        running.hot_reload(vm(source).program),
        Err(HotReloadError::Unstable)
    );

    let mut waiting = vm(source);
    let VmEvent::NeedInput { generation, .. } = waiting.run(100) else {
        panic!("expected input");
    };
    let shifted = vm("#DIM STATE\n@SYSTEM_TITLE\nSTATE = 7\n\nINPUT\nRETURN\n").program;
    waiting.hot_reload(shifted).unwrap();
    waiting.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(waiting.run(100), VmEvent::Halt { .. }));

    let mut changed = vm(source);
    assert!(matches!(changed.run(100), VmEvent::NeedInput { .. }));
    let shifted =
        vm("#DIM STATE\n@SYSTEM_TITLE\nSTATE = 7\nPRINTL changed\nINPUT\nRETURN\n").program;
    assert!(matches!(
        changed.hot_reload(shifted),
        Err(HotReloadError::ProgramCounter {
            kind: "current",
            ..
        })
    ));
}

#[test]
fn animation_timer_survives_snapshots_and_skips_timed_input() {
    let mut vm = vm("@SYSTEM_TITLE\nX = SETANIMETIMER(1)\nINPUT\nTINPUT 25, 0\nRETURN\n");
    let VmEvent::NeedInput {
        generation,
        animation_interval_ms,
        ..
    } = vm.run(100)
    else {
        panic!("expected input");
    };
    assert_eq!(animation_interval_ms, Some(10));
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).unwrap();
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected timed input countdown output");
    };
    assert!(ops.iter().any(|op| {
        matches!(op, OutputOp::SingleLine { text } if text.to_string_lossy().starts_with("Remaining "))
    }));
    let VmEvent::NeedInput {
        animation_interval_ms,
        timeout_ms,
        ..
    } = vm.run(100)
    else {
        panic!("expected timed input");
    };
    assert_eq!(timeout_ms, Some(25));
    assert_eq!(animation_interval_ms, None);
}

#[test]
fn sortchara_survives_incremental_snapshots() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nADDVOIDCHARA\nNAME:0 = \"C\"\nNAME:1 = \"A\"\nNAME:2 = \"B\"\nCFLAG:0:2 = 3\nCFLAG:1:2 = 1\nCFLAG:2:2 = 2\nMASTER = -1\nSORTCHARA CFLAG:0:SLOW(2)\nPRINTFORM %NAME:0%,%NAME:1%,%NAME:2%\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 5\nNEXT\nRETURNF V\n",
    );
    let mut output = Vec::new();
    for _ in 0..300 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore SORTCHARA snapshot");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![OutputOp::Text {
                        text: "A,B,C".into()
                    }]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("SORTCHARA expression did not complete");
}

#[test]
fn snapshot_restores_a_scheduled_expression_function() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL SLOW()\nRETURN\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 10\nNEXT\nRETURNF 8\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut restored = Vm::restore(program, vm.snapshot()).expect("restore snapshot");
    for _ in 0..100 {
        match restored.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "8".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("restored expression function did not complete");
}

#[test]
fn snapshot_restores_right_first_division_expression() {
    let source = "#DIM COUNTER\n@SYSTEM_TITLE\nPRINTVL NEXTVALUE() / NEXTVALUE()\nPRINTVL COUNTER\nRETURN\n@NEXTVALUE()\n#FUNCTION\n#DIM I\nCOUNTER += 1\nFOR I, 0, 10\nNEXT\nRETURNF COUNTER\n";
    let mut vm = vm(source);
    let program = vm.program.clone();
    let mut output = Vec::new();
    for _ in 0..300 {
        match vm.run(1) {
            VmEvent::Yield => {
                vm = Vm::restore(program.clone(), vm.snapshot())
                    .expect("restore right-first expression snapshot");
            }
            VmEvent::OutputBatch { ops } => {
                output.extend(ops);
            }
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["2", "2"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("right-first division expression did not complete");
}

#[test]
fn compound_and_times_continuations_survive_incremental_snapshots() {
    let cases = [
        (
            "dynamic-add",
            "#DIM A, 4\n#DIM I\n@SYSTEM_TITLE\nA = 0, 0, 0, 0\nA:IDX() += RHS()\nPRINTFORML {I}:{A:0}:{A:1}\nRETURN\n@IDX()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nI += 1\nRETURNF I % 2\n@RHS()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nI += 1\nRETURNF I\n",
            "3:0:2",
        ),
        (
            "dynamic-multiply",
            "#DIM A, 2\n#DIM ORDER\n@SYSTEM_TITLE\nA:1 = 2\nA:IDX() *= RHS()\nPRINTFORML {ORDER}:{A:0}:{A:1}\nRETURN\n@IDX()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nORDER = ORDER * 10 + 1\nRETURNF 1\n@RHS()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nORDER = ORDER * 10 + 2\nRETURNF 5\n",
            "121:0:10",
        ),
        (
            "dynamic-divide",
            "#DIM A, 2\n#DIM ORDER\n@SYSTEM_TITLE\nA:1 = 20\nA:IDX() /= RHS()\nPRINTFORML {ORDER}:{A:0}:{A:1}\nRETURN\n@IDX()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nORDER = ORDER * 10 + 1\nRETURNF 1\n@RHS()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nORDER = ORDER * 10 + 2\nRETURNF 2\n",
            "211:0:10",
        ),
        (
            "dynamic-remainder",
            "#DIM A, 2\n#DIM ORDER\n@SYSTEM_TITLE\nA:1 = 20\nA:IDX() %= RHS()\nPRINTFORML {ORDER}:{A:0}:{A:1}\nRETURN\n@IDX()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nORDER = ORDER * 10 + 1\nRETURNF 1\n@RHS()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nORDER = ORDER * 10 + 2\nRETURNF 3\n",
            "211:0:2",
        ),
        (
            "literal-add-const",
            "#DIM A, 2\n#DIM I\n@SYSTEM_TITLE\nA:1 = 20\nA:IDX() += 1\nPRINTFORML {I}:{A:0}:{A:1}\nRETURN\n@IDX()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nI += 1\nRETURNF 1\n",
            "1:0:21",
        ),
        (
            "folded-add-const",
            "#DIM A, 2\n#DIM I\n@SYSTEM_TITLE\nA:IDX() += 1 + 1\nPRINTFORML {I}:{A:0}:{A:1}\nRETURN\n@IDX()\n#FUNCTION\nI += 1\nRETURNF 1\n",
            "1:0:2",
        ),
        (
            "literal-subtract-min",
            "#DIM A, 2\n#DIM I\n@SYSTEM_TITLE\nA:IDX() -= -9223372036854775808\nPRINTFORML {I}:{A:0}:{A:1}\nRETURN\n@IDX()\n#FUNCTION\nI += 1\nRETURNF 1\n",
            "1:0:-9223372036854775808",
        ),
        (
            "static-times",
            "#DIM A, 2\n#DIM I\n@SYSTEM_TITLE\nA:1 = 10\nTIMES A:IDX(), 2.0\nPRINTFORML {I}:{A:0}:{A:1}\nRETURN\n@IDX()\n#FUNCTION\n#DIM J\nFOR J, 0, 5\nNEXT\nI += 1\nRETURNF 1\n",
            "2:0:20",
        ),
    ];
    for (name, source, expected) in cases {
        let mut baseline = vm(source);
        let mut baseline_output = Vec::new();
        loop {
            match baseline.run(1_000) {
                VmEvent::OutputBatch { ops } => baseline_output.extend(ops),
                VmEvent::Halt { .. } => break,
                VmEvent::Yield => {}
                event => panic!("{name} baseline event: {event:?}"),
            }
        }

        let mut restored = vm(source);
        let program = restored.program.clone();
        let mut restored_output = Vec::new();
        for _ in 0..2_000 {
            match restored.run(1) {
                VmEvent::Yield => {
                    restored = Vm::restore(program.clone(), restored.snapshot())
                        .unwrap_or_else(|error| panic!("{name} restore: {error:?}"));
                }
                VmEvent::OutputBatch { ops } => restored_output.extend(ops),
                VmEvent::Halt { .. } => break,
                event => panic!("{name} restored event: {event:?}"),
            }
        }
        assert_eq!(baseline_output, restored_output, "{name} trace");
        assert_eq!(output_text(&baseline_output), expected, "{name} output");
    }
}

#[test]
fn snapshot_restores_a_scheduled_parameter_default() {
    let source = "#DIM OUT\n@SYSTEM_TITLE\nCALL SHOW, 5\nPRINTVL OUT\nRETURN\n\
                 @SHOW, ARG:0, ARG:1 = SLOW(ARG:0)\nOUT = ARG:1\nRETURN\n\
                 @SLOW(ARG:0)\n#FUNCTION\n#DIM I\nFOR I, 0, 10\nNEXT\nRETURNF ARG:0 + 1\n";
    let mut original = vm(source);
    let mut snapshot = None;
    for _ in 0..100 {
        assert_eq!(original.run(1), VmEvent::Yield);
        let candidate = original.snapshot();
        if candidate.pending_expressions.iter().any(|pending| {
            matches!(
                pending,
                PendingExpression::Values {
                    continuation,
                    ..
                } if matches!(continuation.as_ref(), ExpressionContinuation::CallDefault { .. })
            )
        }) {
            snapshot = Some(candidate);
            break;
        }
    }
    let mut restored = Vm::restore(
        original.program.clone(),
        snapshot.expect("default expression should remain pending"),
    )
    .expect("restore parameter default");
    for _ in 0..300 {
        match restored.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "6".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("restored parameter default did not complete");
}

#[test]
fn snapshot_restores_a_dynamic_expression_method() {
    let source = "@SYSTEM_TITLE\nPRINTVL GETMETH(\"SLOW\", 0, 4)\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 10\nNEXT\nRETURNF V\n";
    let mut original = vm(source);
    assert_eq!(original.run(3), VmEvent::Yield);
    let program = vm(source).program;
    let mut restored = Vm::restore(program, original.snapshot()).expect("restore dynamic method");
    for _ in 0..100 {
        match restored.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "4".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("restored dynamic expression method did not complete");
}

#[test]
fn snapshot_restores_dynamic_varset_arguments() {
    let source = "#DIM VALUES, 4\n#DIM DUMMY\n@SYSTEM_TITLE\nDUMMY = VARSETEX(\"VALUES\", SLOW(7), 1, SLOW(1), SLOW(3))\nPRINTFORML {VALUES:0},{VALUES:1},{VALUES:2},{VALUES:3}\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 10\nNEXT\nRETURNF V\n";
    let mut original = vm(source);
    assert_eq!(original.run(4), VmEvent::Yield);
    let program = vm(source).program;
    let mut restored = Vm::restore(program, original.snapshot()).expect("restore dynamic VARSET");
    for _ in 0..200 {
        match restored.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![
                        OutputOp::Text {
                            text: "0,7,7,0".into()
                        },
                        OutputOp::Newline
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("restored dynamic VARSET did not complete");
}

#[test]
fn snapshot_rejects_malformed_dynamic_varset_apply_state() {
    let source =
        "#DIM VALUES, 300\n#DIM DUMMY\n@SYSTEM_TITLE\nDUMMY = VARSETEX(\"VALUES\", 7)\nRETURN\n";
    let mut original = vm(source);
    assert!(matches!(original.run(1_000), VmEvent::Yield));
    let mut malformed = original.snapshot();
    let frame = malformed.pending_expressions[0]
        .machine_mut()
        .frames
        .last_mut()
        .expect("VARSETEX continuation frame");
    let ExpressionSink::DynamicVarSetApply { first, .. } = &mut frame.sink else {
        panic!("expected VARSETEX continuation sink");
    };
    *first = -1;
    assert!(matches!(
        Vm::restore(original.program.clone(), malformed),
        Err(SnapshotError::Malformed("pending expression"))
    ));
}

#[test]
fn dynamic_and_enumeration_expressions_survive_incremental_snapshots() {
    let mut vm = vm(
        "#DIM A, 3\n#DIMS NAMES, 2\n@SYSTEM_TITLE\nA:1 = 5\nPRINTVL GETVAR(SLOWSTR(\"A:SLOWINDEX()\"))\nPRINTVL SETVAR(SLOWSTR(\"A:SLOWINDEX()\"), SLOW(9))\nPRINTVL A:1\nPRINTVL ENUMFUNCBEGINSWITH(SLOWSTR(\"FOO\"), NAMES)\nPRINTSL NAMES:0\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWINDEX()\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF 1\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n@FOO_FIRST\nRETURN\n@FOO_SECOND\nRETURN\n",
    );
    let mut output = Vec::new();
    for _ in 0..500 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore expression snapshot");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![
                        OutputOp::Text { text: "5".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "1".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "9".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "2".into() },
                        OutputOp::Newline,
                        OutputOp::Text {
                            text: "FOO_FIRST".into()
                        },
                        OutputOp::Newline,
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("dynamic expression sequence did not halt");
}

#[test]
fn array_multi_sort_ex_survives_incremental_snapshots_and_keeps_lazy_key() {
    let mut vm = vm(
        "#DIM KEY, 3\n#DIM VALUES, 3\n#DIMS NAMES, 2\n@SYSTEM_TITLE\nKEY:0 = 3\nKEY:1 = 1\nKEY:2 = 2\nVALUES:0 = 30\nVALUES:1 = 10\nVALUES:2 = 20\nNAMES:0 = \"KEY\"\nNAMES:1 = \"VALUES\"\nPRINTVL ARRAYMSORTEX(SLOWSTR(\"KEY\"), NAMES, SLOW(1), SLOW(3))\nPRINTFORML {KEY:0},{KEY:1},{KEY:2}:{VALUES:0},{VALUES:1},{VALUES:2}\nPRINTVL ARRAYMSORTEX(SLOWSTR(\"MISSING\"), NAMES, SLOW(1), SLOW(0))\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..500 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore ARRAYMSORTEX");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![
                        OutputOp::Text { text: "1".into() },
                        OutputOp::Newline,
                        OutputOp::Text {
                            text: "1,2,3:10,20,30".into()
                        },
                        OutputOp::Newline,
                        OutputOp::Text { text: "0".into() },
                        OutputOp::Newline,
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("ARRAYMSORTEX expression sequence did not halt");
}

#[test]
fn string_join_expressions_survive_incremental_snapshots() {
    let mut vm = vm(
        "#DIMS MATRIX, 2, 3\n@SYSTEM_TITLE\nMATRIX:1:0 = \"x\"\nMATRIX:1:1 = \"y\"\nMATRIX:1:2 = \"z\"\nPRINTSL STRJOIN(MATRIX:SLOW(1):0, SLOWSTR(\"|\"), SLOW(1), SLOW(2))\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..400 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore STRJOIN");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![OutputOp::Text { text: "y|z".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("STRJOIN expression sequence did not halt");
}

#[test]
fn array_aggregate_expressions_survive_incremental_snapshots() {
    let mut vm = vm(
        "#DIM MATRIX, 2, 3\n@SYSTEM_TITLE\nMATRIX:1:0 = 4\nMATRIX:1:1 = 5\nMATRIX:1:2 = 6\nPRINTVL SUMARRAY(MATRIX:SLOW(1):0, SLOW(1), SLOW(3))\nADDVOIDCHARA\nADDVOIDCHARA\nADDVOIDCHARA\nCFLAG:0:2 = 10\nCFLAG:1:2 = 20\nCFLAG:2:2 = 30\nPRINTVL MAXCARRAY(CFLAG:SLOW(2), SLOW(0), SLOW(3))\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n",
    );
    let mut output = Vec::new();
    for _ in 0..500 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore array aggregate");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![
                        OutputOp::Text { text: "11".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "30".into() },
                        OutputOp::Newline,
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("array aggregate expression sequence did not halt");
}

#[test]
fn array_count_expressions_survive_incremental_snapshots() {
    let mut vm = vm(
        "#DIM A, 5\n@SYSTEM_TITLE\nA = 1, 2, 2, 5, 9\nPRINTVL MATCH(A, SLOW(2), SLOW(0), SLOW(5))\nPRINTVL INRANGEARRAY(A, SLOW(2), SLOW(9), SLOW(0), SLOW(5))\nADDVOIDCHARA\nADDVOIDCHARA\nADDVOIDCHARA\nCFLAG:0:1 = 5\nCFLAG:1:1 = 5\nCFLAG:2:1 = 9\nPRINTVL CMATCH(CFLAG:SLOW(1), SLOW(5), SLOW(0), SLOW(3))\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n",
    );
    let mut output = Vec::new();
    for _ in 0..700 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore array count");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![
                        OutputOp::Text { text: "2".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "3".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "2".into() },
                        OutputOp::Newline,
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("array count expression sequence did not halt");
}

#[test]
fn character_find_expressions_survive_incremental_snapshots() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nADDVOIDCHARA\nADDVOIDCHARA\nCFLAG:0:5 = 0\nCFLAG:1:5 = 9\nCFLAG:2:5 = 0\nCFLAG:3:5 = 9\nPRINTVL FINDCHARA(CFLAG:SLOW(5), SLOW(9), SLOW(0), SLOW(4))\nPRINTVL FINDLASTCHARA(CFLAG:SLOW(5), SLOW(9), SLOW(0), SLOW(4))\nPRINTVL FINDCHARA(CFLAG:SLOW(5), SLOW(9), SLOW(2), SLOW(2))\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n",
    );
    let mut output = Vec::new();
    for _ in 0..700 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore character search");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![
                        OutputOp::Text { text: "1".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "3".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "-1".into() },
                        OutputOp::Newline,
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("character search expression sequence did not halt");
}

#[test]
fn array_find_expressions_survive_incremental_snapshots() {
    let mut vm = vm(
        "#DIM A, 5\n#DIMS S, 3\n@SYSTEM_TITLE\nA = 4, 7, 4, 9, 4\nS:0 = \"alpha\"\nS:1 = \"beta\"\nS:2 = \"alphabet\"\nPRINTVL FINDELEMENT(A, SLOW(4), SLOW(0), SLOW(5))\nPRINTVL FINDLASTELEMENT(A, SLOW(4), SLOW(0), SLOW(5))\nPRINTVL FINDELEMENT(S, SLOWSTR(\"^b.*a$\"), SLOW(0), SLOW(3), SLOW(1))\nADDVOIDCHARA\nCFLAG:0:2 = 9\nPRINTVL FINDELEMENT(CFLAG:SLOW(0):0, SLOW(9))\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..900 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore array search");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![
                        OutputOp::Text { text: "0".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "4".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "1".into() },
                        OutputOp::Newline,
                        OutputOp::Text { text: "2".into() },
                        OutputOp::Newline,
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("array search expression sequence did not halt");
}

#[test]
fn map_get_keys_expressions_survive_incremental_snapshots() {
    let mut vm = vm(
        "#DIMS KEYS, 2\n@SYSTEM_TITLE\nRESULT = MAP_CREATE(\"map\")\nRESULT = MAP_SET(\"map\", \"b\", \"2\")\nRESULT = MAP_SET(\"map\", \"a\", \"1\")\nPRINTSL MAP_GETKEYS(SLOWSTR(\"map\"))\nPRINTFORML [{MAP_GETKEYS(SLOWSTR(\"map\"), KEYS, SLOW(1))}]\nPRINTVL RESULT\nPRINTSL KEYS:0\nPRINTSL KEYS:1\nPRINTFORML [{MAP_GETKEYS(SLOWSTR(\"missing\"), KEYS, SLOW(1))}]\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..900 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore MAP_GETKEYS");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["b,a", "[]", "2", "b", "a", "[]"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("MAP_GETKEYS expression sequence did not halt");
}

#[test]
fn snapshot_rejects_data_table_row_add_wait_without_its_table() {
    let mut vm =
        vm("@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nPRINTVL DT_ROW_ADD(\"db\")\nRETURN\n");
    loop {
        if matches!(vm.run(100), VmEvent::HostRequest { .. }) {
            break;
        }
    }
    let mut snapshot = vm.snapshot();
    snapshot
        .data_tables
        .shift_remove(&brera_core::EraString::from("db"));
    assert!(matches!(
        Vm::restore(vm.program.clone(), snapshot),
        Err(SnapshotError::Malformed(_))
    ));
}

#[test]
fn data_table_select_survives_incremental_snapshots() {
    let mut vm = vm(
        "#DIM IDS, 4\n@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nRESULT = DT_ROW_ADD(\"db\")\nPRINTVL DT_SELECT(SLOWSTR(\"db\"), SLOWSTR(\"id >= 1\"), SLOWSTR(\"id DESC\"), IDS)\nPRINTVL IDS:0\nRETURN\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..500 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore DT_SELECT");
            }
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore DT row add");
                vm.resume_host(id, HostResponse::Integer { value: 1 })
                    .expect("resume DT row add");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["1", "1"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("DT_SELECT expression sequence did not halt");
}

#[test]
fn data_table_xml_survives_incremental_snapshots() {
    let mut vm = vm(
        "#DIMS XML, 2\n@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nRESULT = DT_ROW_ADD(\"db\")\nPRINTVL STRLENS(DT_TOXML(SLOWSTR(\"db\"), XML)) > 0\nPRINTVL STRLENS(XML:0) > 0\nRETURN\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..500 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore DataTable XML");
            }
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore DT row add");
                vm.resume_host(id, HostResponse::Integer { value: 1 })
                    .expect("resume DT row add");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["1", "1"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("DataTable XML expression sequence did not halt");
}

#[test]
fn data_table_xml_writes_an_indexed_schema_target() {
    let mut vm = vm(
        "#DIMS XML, 2\n@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nRESULT = DT_ROW_ADD(\"db\")\nPRINTVL STRLENS(DT_TOXML(\"db\", XML:1)) > 0\nPRINTVL STRLENS(XML:0) > 0\nPRINTVL STRLENS(XML:1) > 0\nRETURN\n",
    );
    let mut output = Vec::new();
    for _ in 0..100 {
        match vm.run(100) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => vm
                .resume_host(id, HostResponse::Integer { value: 1 })
                .expect("resume DataTable row timestamp"),
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["1", "1", "0"]));
                return;
            }
            event => panic!("unexpected indexed DT_TOXML event: {event:?}"),
        }
    }
    panic!("indexed DT_TOXML did not halt");
}

#[test]
fn xml_get_survives_incremental_snapshots() {
    let mut vm = vm(
        "#DIMS OUT, 2\n@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(7, \"<root><item>a</item><item>b</item></root>\")\nRESULT = XML_DOCUMENT(\"named\", \"<root><item /></root>\")\nPRINTVL XML_GET(SLOW(7), SLOWSTR(\"/root/item\"), SLOW(1), SLOW(1))\nPRINTFORML {RESULTS:0}|{RESULTS:1}\nPRINTVL XML_GET_BYNAME(SLOWSTR(\"named\"), SLOWSTR(\"/root/item\"), OUT, SLOW(4))\nPRINTSL OUT:0\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..900 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore XML_GET");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["2", "a|b", "1", "item"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("XML_GET expression sequence did not halt");
}

#[test]
fn xml_set_survives_incremental_snapshots() {
    let mut vm = vm(
        "#DIMS XML, 2\n@SYSTEM_TITLE\nXML:1 = \"<root><item>a</item><item>b</item></root>\"\nPRINTVL XML_SET(XML:SLOW(1), SLOWSTR(\"/root/item\"), SLOWSTR(\"x\"), SLOW(1), SLOW(1))\nPRINTVL XML_REMOVENODE(XML:SLOW(1), SLOWSTR(\"/root/item[2]\"))\nPRINTSL XML:1\nRESULT = XML_DOCUMENT(\"named\", \"<root><item>a</item></root>\")\nPRINTVL XML_SET_BYNAME(SLOWSTR(\"named\"), SLOWSTR(\"/root/item\"), SLOWSTR(\"y\"), SLOW(0), SLOW(1))\nPRINTSL XML_TOSTR(\"named\")\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..1_200 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore XML_SET");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    text_lines(&[
                        "2",
                        "1",
                        "<root><item>x</item></root>",
                        "1",
                        "<root><item>y</item></root>",
                    ])
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("XML_SET expression sequence did not halt");
}

#[test]
fn xml_add_survives_incremental_snapshots() {
    let mut vm = vm(
        "#DIMS XML, 2\n@SYSTEM_TITLE\nXML:1 = \"<root><x /><x /></root>\"\nPRINTVL XML_ADDNODE(XML:SLOW(1), SLOWSTR(\"/root/x\"), SLOWSTR(\"<y />\"), SLOW(0), SLOW(1))\nPRINTSL XML:1\nRESULT = XML_DOCUMENT(\"named\", \"<root />\")\nPRINTVL XML_ADDATTRIBUTE_BYNAME(SLOWSTR(\"named\"), SLOWSTR(\"/root\"), SLOWSTR(\"id\"), SLOWSTR(\"1\"), SLOW(0), SLOW(0))\nPRINTSL XML_TOSTR(\"named\")\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..1_500 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore XML_ADD");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    text_lines(&[
                        "2",
                        "<root><x /><x><y /></x></root>",
                        "1",
                        "<root id=\"1\" />",
                    ])
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("XML_ADD expression sequence did not halt");
}

#[test]
fn xml_replace_survives_incremental_snapshots() {
    let mut vm = vm(
        "#DIMS XML, 2\n@SYSTEM_TITLE\nXML:1 = \"<root><x /><x /></root>\"\nPRINTVL XML_REPLACE(XML:SLOW(1), SLOWSTR(\"/root/x\"), SLOWSTR(\"<y />\"), SLOW(1))\nPRINTSL XML:1\nRESULT = XML_DOCUMENT(\"named\", \"<root />\")\nPRINTVL XML_REPLACE(SLOWSTR(\"named\"), SLOWSTR(\"<done a='1' />\"))\nPRINTSL XML_TOSTR(\"named\")\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..1_200 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore XML_REPLACE");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    text_lines(&["2", "<root><y /></root>", "1", "<done a=\"1\" />",])
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("XML_REPLACE expression sequence did not halt");
}

#[test]
fn replace_extensions_survive_incremental_snapshots() {
    let mut vm = vm(
        "#DIMS ITEMS, 2\n@SYSTEM_TITLE\nITEMS:0 = \"A\"\nITEMS:1 = \"B\"\nPRINTSL REPLACE(SLOWSTR(\"x1 x2 x3\"), SLOWSTR(\"x[0-9]\"), ITEMS, SLOW(1))\nPRINTSL REPLACE(SLOWSTR(\"a[b\"), SLOWSTR(\"[\"), SLOWSTR(\"-\"), SLOW(2))\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..700 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore REPLACE");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["A B ", "a-b"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("REPLACE expression sequence did not halt");
}

#[test]
fn regex_match_expressions_survive_incremental_snapshots() {
    let mut vm = vm(
        "#DIM GROUPS, 2\n#DIMS MATCHES, 4\n@SYSTEM_TITLE\nPRINTVL REGEXPMATCH(SLOWSTR(\"aa\"), SLOWSTR(\"(a)\"), SLOW(1))\nPRINTVL RESULT:1\nPRINTSL RESULTS:0\nPRINTSL RESULTS:1\nPRINTVL REGEXPMATCH(SLOWSTR(\"aa\"), SLOWSTR(\"(a)\"), GROUPS:SLOW(1), MATCHES)\nPRINTVL GROUPS:1\nPRINTSL MATCHES:0\nPRINTSL MATCHES:1\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..1_200 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore REGEXPMATCH");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    text_lines(&["2", "2", "a", "a", "2", "2", "a", "a"])
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("REGEXPMATCH expression sequence did not halt");
}

#[test]
fn printv_arguments_share_the_expression_scheduler_and_snapshot() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTV SLOW(), \"!\"\nPRINTL\nRETURN\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 20\nNEXT\nRETURNF 7\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let mut output = Vec::new();
    for _ in 0..150 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore PRINTV continuation");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(
                    output,
                    vec![
                        OutputOp::Text { text: "7!".into() },
                        OutputOp::Text {
                            text: String::new().into()
                        },
                        OutputOp::Newline
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("output command expression did not complete");
}

#[test]
fn printdata_expression_survives_snapshot_restore() {
    let source = "@SYSTEM_TITLE\nPRINTDATAL\nDATAFORM value={SLOW()}\nENDDATA\nRETURN\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 20\nNEXT\nRETURNF 7\n";
    let mut vm = vm(source);
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let snapshot = vm.snapshot();
    let mut restored = Vm::restore(program, snapshot).unwrap();
    for _ in 0..150 {
        match restored.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![
                        OutputOp::Text {
                            text: "value=7".into()
                        },
                        OutputOp::Newline,
                    ]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("restored PRINTDATA expression did not complete");
}

#[test]
fn message_skip_state_survives_snapshot_restore() {
    let mut original =
        vm("@SYSTEM_TITLE\nSKIPLOG -1\nINPUT\nPRINTVL MESSKIP()\nPRINTVL MOUSESKIP()\nRETURN\n");
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input");
    };
    let mut restored =
        Vm::restore(original.program.clone(), original.snapshot()).expect("restore message skip");
    restored
        .resume_input(generation, Value::Int(0))
        .expect("resume input");
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "1"])
        }
    );
}

#[test]
fn macro_message_skip_stop_survives_snapshot_restore() {
    let mut original = vm("@SYSTEM_TITLE\nWAIT\nRETURN\n");
    original.set_macro_message_skip(true);
    original.set_macro_message_skip(false);
    let mut restored =
        Vm::restore(original.program.clone(), original.snapshot()).expect("restore macro skip");

    let VmEvent::NeedInput { stop_messkip, .. } = restored.run(100) else {
        panic!("expected WAIT after restore");
    };
    assert_eq!(stop_messkip, Some(true));
    assert!(!restored.macro_message_skip);
}

#[test]
fn rand_uses_snapshot_compatible_sfmt_state() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL RAND(1000000)\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "331407".into()
                },
                OutputOp::Newline
            ]
        }
    );
    assert_eq!(vm.snapshot().rng.state().1, 2);
}

#[test]
fn snapshot_restores_reference_bindings() {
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
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM DATA, 2\n\
                       @SYSTEM_TITLE\n\
                       CALL EDIT(DATA)\n\
                       PRINTVL DATA:1\n\
                       RETURN\n\
                       @EDIT(DATA)\n\
                       #DIM REF DATA\n\
                       INPUT\n\
                       DATA:1 = RESULT\n\
                       RETURN\n"
                .into(),
            layer: 0,
        }],
    })
    .unwrap();
    let mut vm = Vm::new(program.clone());
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected input");
    };
    let mut restored = Vm::restore(program, vm.snapshot()).unwrap();
    restored
        .resume_input(generation, Value::Int(9))
        .expect("input resumes");
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["9"])
        }
    );
}

#[test]
fn recursive_reference_snapshot_views_preserve_multiple_backings() {
    let mut original = vm(
        "#DIM ROOT, 1\n@SYSTEM_TITLE\nCALL RECURSE, 3, ROOT\nPRINTVL ROOT:0\nRETURN\n\
         @RECURSE(ARG, DATA)\n#DIM DYNAMIC BUFFER, 1\n#DIM REF DATA\n\
         BUFFER:0 = ARG\nIF ARG > 1\nCALL RECURSE, ARG - 1, BUFFER\nELSE\nINPUT\nDATA:0 = 77\nENDIF\nPRINTVL BUFFER:0\nRETURN\n",
    );
    let generation = run_to_input(&mut original);
    let compact = original.snapshot_compact();
    assert_eq!(compact.reference_storages.len(), 2);
    let streamed = serde_json::to_vec(&original.snapshot_view()).unwrap();
    assert_eq!(streamed, serde_json::to_vec(&compact).unwrap());
    for snapshot in [
        original.snapshot(),
        compact,
        serde_json::from_slice(&streamed).unwrap(),
    ] {
        let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
        restored.hot_reload(original.program.clone()).unwrap();
        restored.resume_input(generation, Value::Int(0)).unwrap();
        assert_eq!(
            restored.run(1_000),
            VmEvent::OutputBatch {
                ops: text_lines(&["1", "77", "3", "0"])
            }
        );
        assert!(matches!(restored.run(1_000), VmEvent::Halt { .. }));
        assert!(restored.data.reference_storages.is_empty());
    }
}

#[test]
fn snapshot_restores_string_maps() {
    let mut original = vm("@SYSTEM_TITLE\n\
             RESULT = MAP_CREATE(\"cfg\")\n\
             RESULT = MAP_SET(\"cfg\", \"key\", \"value\")\n\
             INPUT\n\
             PRINTSL MAP_GET(\"cfg\", \"key\")\n\
             RETURN\n");
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input");
    };
    let mut restored =
        Vm::restore(original.program.clone(), original.snapshot()).expect("snapshot restores");
    restored
        .resume_input(generation, Value::Int(0))
        .expect("input resumes");
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["value"])
        }
    );
}

#[test]
fn snapshot_restores_xml_documents() {
    let mut original = vm("@SYSTEM_TITLE\n\
             RESULT = XML_DOCUMENT(\"cfg\", \"<root><value>1</value></root>\")\n\
             INPUT\n\
             PRINTSL XML_TOSTR(\"cfg\")\n\
             RETURN\n");
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input");
    };
    let mut restored =
        Vm::restore(original.program.clone(), original.snapshot()).expect("snapshot restores");
    restored
        .resume_input(generation, Value::Int(0))
        .expect("input resumes");
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["<root><value>1</value></root>"])
        }
    );
}

#[test]
fn snapshot_restores_data_tables() {
    let mut original = vm("@SYSTEM_TITLE\n\
             RESULT = DT_CREATE(\"cfg\")\n\
             RESULT = DT_COLUMN_ADD(\"cfg\", \"Name\", \"string\", 0)\n\
             DT_COLUMN_OPTIONS \"cfg\", \"Name\", DEFAULT, \"saved\"\n\
             RESULT = DT_NOCASE(\"cfg\", 1)\n\
             INPUT\n\
             PRINTFORML {DT_EXIST(\"cfg\")}/{DT_COLUMN_LENGTH(\"cfg\")}/{DT_COLUMN_EXIST(\"cfg\", \"name\")}/{DT_ROW_LENGTH(\"cfg\")}\n\
             PRINTVL DT_ROW_ADD(\"cfg\")\n\
             PRINTSL DT_CELL_GETS(\"cfg\", 0, \"name\")\n\
             RETURN\n");
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input");
    };
    let mut restored =
        Vm::restore(original.program.clone(), original.snapshot()).expect("snapshot restores");
    restored
        .resume_input(generation, Value::Int(0))
        .expect("input resumes");
    let mut output = Vec::new();
    for _ in 0..10 {
        match restored.run(100) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => restored
                .resume_host(id, HostResponse::Integer { value: 1 })
                .expect("resume DT row add"),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["1/2/5/0", "1", "saved"]));
                return;
            }
            VmEvent::Yield => {}
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("restored DataTable sequence did not halt");
}

#[test]
fn snapshot_restores_an_input_continuation() {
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
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nINPUT\nPRINTVL RESULT\nRETURN\n".into(),
            layer: 0,
        }],
    })
    .unwrap();
    let mut original = Vm::new(program.clone());
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input");
    };
    let mut restored = Vm::restore(program, original.snapshot()).unwrap();
    assert!(matches!(
        restored.run(100),
        VmEvent::NeedInput {
            generation: restored_generation,
            ..
        } if restored_generation == generation
    ));
    restored.resume_input(generation, Value::Int(42)).unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "42".into() }, OutputOp::Newline]
        }
    );
}

#[test]
fn snapshot_rejects_legacy_versions_and_other_programs() {
    let first = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: brera_core::ExtendedDataConfig::default(),
        translations: brera_core::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/A.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
    })
    .unwrap();
    let second = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: brera_core::ExtendedDataConfig::default(),
        translations: brera_core::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/B.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
    })
    .unwrap();
    let mut snapshot = Vm::new(first.clone()).snapshot();
    snapshot.version = 5;
    assert!(matches!(
        Vm::restore(first.clone(), snapshot.clone()),
        Err(SnapshotError::Version(5))
    ));
    snapshot.version = SNAPSHOT_VERSION;
    assert!(matches!(
        Vm::restore(second, snapshot),
        Err(SnapshotError::Program)
    ));
}

#[test]
fn snapshot_restores_arrays_backed_by_sparse_storage() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/A.ERB".into(),
            text: "#DIM BIG_A, 1000000\n#DIM BIG_B, 1000000\n#DIM BIG_C, 1000000\n@SYSTEM_TITLE\nBIG_C:999999 = 7\nINPUT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut original = Vm::new(program.clone());
    let VmEvent::NeedInput { .. } = original.run(100) else {
        panic!("expected input");
    };
    let restored = Vm::restore(program, original.snapshot()).expect("restore sparse array");
    assert_eq!(
        restored.get(restored.variable_ids["BIG_C"], &[999_999]),
        &Value::Int(7)
    );
}

#[test]
fn sparse_save_defaults_survive_load_save_and_snapshot_without_materializing() {
    let mut program = vm("#DIM SAVEDATA BIG, 4\n@SYSTEM_TITLE\nRETURN\n").program;
    let variable = program
        .variables
        .iter()
        .position(|name| name == "BIG")
        .expect("sparse variable") as u32;
    std::sync::Arc::make_mut(&mut program).variable_layouts[variable as usize].dimensions =
        vec![3_000_000];
    let mut runtime = Vm::new(program.clone());
    let layout = runtime.program.variable_layouts[variable as usize].clone();
    runtime.load_typed_entry(
        &SaveEntry {
            key: "BIG".into(),
            value: SavePayload::SparseIntArray {
                dimensions: vec![2_000_000],
                default: 7,
                default_ranges: Vec::new(),
                values: vec![(1, 0)],
            },
        },
        variable,
        &layout,
        None,
    );
    assert_eq!(runtime.get(variable, &[0]), &Value::Int(7));
    assert_eq!(runtime.get(variable, &[1]), &Value::Int(0));
    assert_eq!(runtime.get(variable, &[2_999_999]), &Value::Int(0));
    let document = runtime.save_document("sparse".into()).unwrap();
    let payload = document
        .variables
        .iter()
        .find(|entry| entry.key == "BIG")
        .map(|entry| &entry.value);
    assert!(matches!(
        payload,
        Some(SavePayload::SparseIntArray {
            dimensions,
            default,
            default_ranges,
            values,
            ..
        }) if dimensions == &vec![3_000_000]
            && *default == 0
            && default_ranges.len() == 1
            && default_ranges[0].dimensions == vec![2_000_000]
            && default_ranges[0].value == 7
            && values == &vec![(1, 0)]
    ));
    let mut loaded = Vm::new(runtime.program.clone());
    loaded.load_typed_entry(
        &SaveEntry {
            key: "BIG".into(),
            value: payload.expect("saved payload").clone(),
        },
        variable,
        &layout,
        None,
    );
    assert_eq!(loaded.get(variable, &[0]), &Value::Int(7));
    assert_eq!(loaded.get(variable, &[1]), &Value::Int(0));
    assert_eq!(loaded.get(variable, &[2_999_999]), &Value::Int(0));
    let restored = Vm::restore(program, runtime.snapshot()).expect("restore sparse default");
    assert_eq!(restored.get(variable, &[0]), &Value::Int(7));
    assert_eq!(restored.get(variable, &[1]), &Value::Int(0));
    assert_eq!(restored.get(variable, &[2_999_999]), &Value::Int(0));
}

#[test]
fn sparse_save_default_ranges_round_trip_multiple_baselines() {
    let mut program = vm("#DIM SAVEDATA BIG, 4\n@SYSTEM_TITLE\nRETURN\n").program;
    let variable = program
        .variables
        .iter()
        .position(|name| name == "BIG")
        .expect("sparse variable") as u32;
    std::sync::Arc::make_mut(&mut program).variable_layouts[variable as usize].dimensions =
        vec![5_000_000];
    let layout = program.variable_layouts[variable as usize].clone();
    let payload = SavePayload::SparseIntArray {
        dimensions: vec![5_000_000],
        default: 0,
        default_ranges: vec![
            crate::SparseIntDefaultRange {
                dimensions: vec![3_000_000],
                value: 10,
            },
            crate::SparseIntDefaultRange {
                dimensions: vec![2_000_000],
                value: 7,
            },
        ],
        values: Vec::new(),
    };
    let mut runtime = Vm::new(program.clone());
    runtime.load_typed_entry(
        &SaveEntry {
            key: "BIG".into(),
            value: payload,
        },
        variable,
        &layout,
        None,
    );
    assert_eq!(runtime.get(variable, &[0]), &Value::Int(7));
    assert_eq!(runtime.get(variable, &[2_000_000]), &Value::Int(10));
    assert_eq!(runtime.get(variable, &[4_000_000]), &Value::Int(0));
    let document = runtime.save_document("ranges".into()).unwrap();
    let mut restored = Vm::new(program);
    restored.load_document(0, &document).unwrap();
    assert_eq!(restored.get(variable, &[0]), &Value::Int(7));
    assert_eq!(restored.get(variable, &[2_000_000]), &Value::Int(10));
    assert_eq!(restored.get(variable, &[4_000_000]), &Value::Int(0));
}

#[test]
fn sparse_save_defaults_survive_successive_array_growth() {
    let mut program = vm("#DIM SAVEDATA BIG, 4\n@SYSTEM_TITLE\nRETURN\n").program;
    let variable = program
        .variables
        .iter()
        .position(|name| name == "BIG")
        .unwrap() as u32;
    let mut document = None;
    for (length, default) in [(2_000_001, 7), (3_000_000, 10), (5_000_000, 0)] {
        let layout =
            &mut std::sync::Arc::make_mut(&mut program).variable_layouts[variable as usize];
        layout.dimensions = vec![length];
        layout.default_int = default;
        let mut runtime = Vm::new(program.clone());
        if let Some(document) = &document {
            runtime.load_document(0, document).unwrap();
        } else {
            runtime.set_internal(variable, vec![1], Value::Int(0));
        }
        assert_eq!(runtime.get(variable, &[0]).as_int(), 7);
        assert_eq!(runtime.get(variable, &[1]).as_int(), 0);
        if length > 2_000_001 {
            assert_eq!(runtime.get(variable, &[2_500_000]).as_int(), 10);
        }
        if length > 3_000_000 {
            assert_eq!(runtime.get(variable, &[4_000_000]).as_int(), 0);
        }
        let streamed = serde_json::to_vec(&runtime.snapshot_view()).unwrap();
        let owned = serde_json::to_vec(&runtime.snapshot_compact()).unwrap();
        assert_eq!(streamed, owned);
        let restored =
            Vm::restore(program.clone(), serde_json::from_slice(&streamed).unwrap()).unwrap();
        assert_eq!(restored.get(variable, &[0]).as_int(), 7);
        assert_eq!(restored.get(variable, &[1]).as_int(), 0);
        document = Some(runtime.save_document("growth".into()).unwrap());
    }
    let mut restored = Vm::new(program);
    restored
        .load_document(0, document.as_ref().unwrap())
        .unwrap();
    assert_eq!(restored.get(variable, &[0]).as_int(), 7);
    assert_eq!(restored.get(variable, &[1]).as_int(), 0);
    assert_eq!(restored.get(variable, &[2_500_000]).as_int(), 10);
    assert_eq!(restored.get(variable, &[4_000_000]).as_int(), 0);
}

#[test]
fn sparse_load_replaces_dense_cells_and_preserves_character_zero_overrides() {
    let mut runtime = vm("#DIM SAVEDATA BIG, 4\n@SYSTEM_TITLE\nCFLAG:0:0 = 0\nRETURN\n");
    let variable = runtime.variable_ids["BIG"];
    runtime.set_internal(variable, vec![0], Value::Int(99));
    let layout = runtime.program.variable_layouts[variable as usize].clone();
    let payload = SavePayload::SparseIntArray {
        dimensions: vec![4],
        default: 3,
        default_ranges: vec![crate::SparseIntDefaultRange {
            dimensions: vec![2],
            value: 7,
        }],
        values: vec![(1, 0)],
    };
    runtime.load_typed_entry(
        &SaveEntry {
            key: "BIG".into(),
            value: payload.clone(),
        },
        variable,
        &layout,
        None,
    );
    assert_eq!(runtime.get(variable, &[0]).as_int(), 7);
    assert_eq!(runtime.get(variable, &[1]).as_int(), 0);
    assert_eq!(runtime.get(variable, &[3]).as_int(), 3);
    runtime.materialize_dense(variable);
    assert_eq!(runtime.get(variable, &[0]).as_int(), 7);
    assert_eq!(runtime.get(variable, &[1]).as_int(), 0);
    assert_eq!(runtime.get(variable, &[3]).as_int(), 3);

    let variable = runtime.variable_ids["CFLAG"];
    let mut layout = runtime.program.variable_layouts[variable as usize].clone();
    layout.dimensions = vec![4];
    std::sync::Arc::make_mut(&mut runtime.program).variable_layouts[variable as usize] =
        layout.clone();
    runtime.data.character_count = 2;
    runtime.set_internal(variable, vec![1, 0], Value::Int(99));
    runtime.load_typed_entry(
        &SaveEntry {
            key: "CFLAG".into(),
            value: payload,
        },
        variable,
        &layout,
        Some(0),
    );
    let document = runtime.save_document("characters".into()).unwrap();
    let mut restored = Vm::new(runtime.program.clone());
    restored.load_document(0, &document).unwrap();
    assert_eq!(restored.get(variable, &[0, 0]).as_int(), 7);
    assert_eq!(restored.get(variable, &[0, 1]).as_int(), 0);
    assert_eq!(restored.get(variable, &[0, 3]).as_int(), 3);
    assert_eq!(restored.get(variable, &[1, 0]).as_int(), 99);
}

#[test]
fn large_sparse_fills_survive_binary_load_and_snapshots() {
    let mut runtime = vm(
        "#DIM SAVEDATA IDS, 65536\n@SYSTEM_TITLE\nVARSET IDS, -1\nIDS:2 = 0\nIDS:5 = 42\nINPUT\nRETURN\n",
    );
    let id = runtime.variable_ids["IDS"];
    std::sync::Arc::make_mut(&mut runtime.data.frame_dense_lengths)[id as usize] = None;
    run_to_input(&mut runtime);
    let check = |vm: &Vm| {
        assert_eq!(vm.data.indexed_variables.variable(id).unwrap().len(), 2);
        let restored = Vm::restore(vm.program.clone(), vm.snapshot()).unwrap();
        assert_eq!(restored.get(id, &[2]), &Value::Int(0));
        assert_eq!(restored.get(id, &[5]), &Value::Int(42));
        assert_eq!(restored.get(id, &[65535]), &Value::Int(-1));
    };
    check(&runtime);
    let mut values = vec![-1; 65536];
    values[2] = 0;
    values[5] = 42;
    let document = extended_document(SaveEntry {
        key: "IDS".into(),
        value: SavePayload::IntArray {
            dimensions: vec![65536],
            values,
        },
    });
    runtime.load_document(0, &document).unwrap();
    check(&runtime);
}

#[test]
fn varset_clears_sparse_default_regions_without_affecting_other_characters() {
    let mut runtime = vm("#DIM SAVEDATA BIG, 4\n@SYSTEM_TITLE\nCFLAG:0:0 = 0\nRETURN\n");
    let variable = runtime.variable_ids["BIG"];
    let layout = runtime.program.variable_layouts[variable as usize].clone();
    runtime.data.dense_variables[variable as usize] = None;
    std::sync::Arc::make_mut(&mut runtime.data.frame_dense_lengths)[variable as usize] = None;
    runtime
        .data
        .sparse_defaults
        .insert(variable, Vec::new(), vec![4], Value::Int(7));
    runtime
        .varset(
            variable,
            Vec::new(),
            Value::Int(0),
            Some(1),
            Some(2),
            Span::default(),
        )
        .unwrap();
    assert_eq!(runtime.get(variable, &[0]).as_int(), 7);
    assert_eq!(runtime.get(variable, &[1]).as_int(), 0);
    runtime
        .varset(
            variable,
            Vec::new(),
            Value::Int(0),
            None,
            None,
            Span::default(),
        )
        .unwrap();
    assert_eq!(runtime.get(variable, &[0]).as_int(), 0);
    assert_eq!(runtime.get(variable, &[3]).as_int(), 0);
    assert!(
        runtime
            .sparse_default_ranges(variable, None, &layout)
            .is_empty()
    );

    let variable = runtime.variable_ids["CFLAG"];
    runtime.data.character_count = 2;
    runtime
        .data
        .sparse_defaults
        .insert(variable, vec![0], vec![4], Value::Int(7));
    runtime
        .data
        .sparse_defaults
        .insert(variable, vec![1], vec![4], Value::Int(9));
    runtime
        .varset(
            variable,
            vec![0],
            Value::Int(0),
            Some(1),
            Some(2),
            Span::default(),
        )
        .unwrap();
    assert_eq!(runtime.get(variable, &[0, 0]).as_int(), 7);
    assert_eq!(runtime.get(variable, &[0, 1]).as_int(), 0);
    runtime
        .varset(
            variable,
            vec![0],
            Value::Int(0),
            None,
            None,
            Span::default(),
        )
        .unwrap();
    assert_eq!(runtime.get(variable, &[0, 0]).as_int(), 0);
    assert_eq!(runtime.get(variable, &[1, 0]).as_int(), 9);
}

#[test]
fn restored_dense_dirty_indices_are_materialized_on_demand() {
    let mut original = vm("#DIM VALUES, 4\n@SYSTEM_TITLE\nVALUES = 1, 0, 0, 0\nINPUT\nRETURN\n");
    assert!(matches!(original.run(100), VmEvent::NeedInput { .. }));
    let variable = original.variable_ids["VALUES"] as usize;
    let mut restored =
        Vm::restore(original.program.clone(), original.snapshot()).expect("restore dense array");
    assert_eq!(restored.data.dense_dirty_indices[variable], None);
    restored.set_internal(variable as u32, vec![1], Value::Int(9));
    assert_eq!(
        restored.data.dense_dirty[variable],
        Some(vec![true, true, false, false])
    );
    assert_eq!(restored.data.dense_dirty_indices[variable], None);
    restored.clear_dense_dirty(variable as u32);
    assert_eq!(restored.data.dense_dirty[variable], Some(vec![false; 4]));
    restored.mark_dense_dirty(variable as u32);
    assert_eq!(restored.data.dense_dirty[variable], Some(vec![true; 4]));
    assert_eq!(restored.data.dense_dirty_indices[variable], None);
    restored.clear_dense_dirty(variable as u32);
    assert_eq!(restored.data.dense_dirty[variable], Some(vec![false; 4]));
}

#[test]
fn restored_dirty_cells_survive_scheduled_integer_writes() {
    let mut original =
        vm("#DIM VALUES, 4\n@SYSTEM_TITLE\nVALUES:0 = 1\nINPUT\nVALUES:1 += 9\nINPUT\nRETURN\n");
    assert!(matches!(original.run(100), VmEvent::NeedInput { .. }));
    let variable = original.variable_ids["VALUES"] as usize;
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    let Some(VmEvent::NeedInput { generation, .. }) = restored.restore_event() else {
        panic!("restored input");
    };
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(restored.run(100), VmEvent::NeedInput { .. }));
    assert_eq!(restored.get(variable as u32, &[0]), &Value::Int(1));
    assert_eq!(restored.get(variable as u32, &[1]), &Value::Int(9));
    assert_eq!(restored.data.dense_dirty_indices[variable], None);
    restored.mark_dense_dirty(variable as u32);
    assert_eq!(restored.data.dense_dirty_indices[variable], None);
    restored.clear_dense_dirty(variable as u32);
    assert_eq!(restored.data.dense_dirty[variable], Some(vec![false; 4]));
}

#[test]
fn snapshot_rejects_a_malformed_present_dense_array() {
    let original = vm("#DIM VALUES, 2\n@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut snapshot = original.snapshot();
    let variable = original.variable_ids["VALUES"] as usize;
    snapshot.dense_variables[variable] = Some(vec![Value::Int(0)]);
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::DenseVariableLayout { variable, expected: 2, actual: 1 })
            if variable == "VALUES"
    ));

    let mut snapshot = original.snapshot();
    snapshot.dense_variables[variable] = Some(vec![Value::String("wrong"); 2]);
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("dense variable"))
    ));
}

#[test]
fn snapshot_rejects_duplicate_reference_bindings_and_excessive_dense_state() {
    let mut original = vm(
        "#DIM A, 1\n#DIM B, 1\n#DIM REF R, 0\n@SYSTEM_TITLE\nREFBYNAME R, \"A\"\nINPUT\nRETURN\n",
    );
    assert!(matches!(original.run(100), VmEvent::NeedInput { .. }));
    let mut duplicate = original.snapshot();
    let mut binding = duplicate.reference_bindings[0];
    binding.target = original.variable_ids["B"];
    duplicate.reference_bindings.push(binding);
    assert!(matches!(
        Vm::restore(original.program.clone(), duplicate),
        Err(SnapshotError::Malformed("reference binding"))
    ));

    let original = vm("#DIM VALUES, 1\n@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut dense = original.snapshot();
    dense.dense_variables[original.variable_ids["VALUES"] as usize] = Some(vec![
        Value::Int(0);
        super::persistence::MAX_SNAPSHOT_DENSE_VALUES
            + 1
    ]);
    assert!(matches!(
        Vm::restore(original.program.clone(), dense),
        Err(SnapshotError::Malformed("snapshot budget"))
    ));
}

#[test]
fn snapshot_restores_canonical_runtime_string_tail() {
    let original = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut snapshot = original.snapshot();
    snapshot.runtime_strings.push("runtime-only".into());
    let restored =
        Vm::restore(original.program.clone(), snapshot).expect("restore runtime strings");
    assert_eq!(
        restored.dynamic_strings.values(),
        restored.snapshot().runtime_strings
    );

    let mut duplicate = original.snapshot();
    duplicate.runtime_strings.push("runtime-only".into());
    duplicate.runtime_strings.push("runtime-only".into());
    assert!(matches!(
        Vm::restore(original.program.clone(), duplicate),
        Err(SnapshotError::Malformed("runtime string table"))
    ));

    let mut oversized = original.snapshot();
    oversized
        .runtime_strings
        .extend((0..=super::MAX_DYNAMIC_RUNTIME_STRINGS).map(|index| format!("runtime-{index}")));
    assert!(matches!(
        Vm::restore(original.program.clone(), oversized),
        Err(SnapshotError::Malformed("snapshot budget"))
    ));
}

#[test]
fn snapshot_preserves_duplicate_program_string_slots() {
    let mut program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTSL \"first\"\nPRINTSL \"second\"\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert!(program.strings.len() > 1);
    program.strings[1] = program.strings[0].clone();

    let original = Vm::new(program.clone());
    for (id, value) in program.strings.iter().enumerate() {
        assert_eq!(
            original.dynamic_strings.get(id as u32),
            Some(value.as_str())
        );
    }
    let snapshot = original.snapshot();
    assert_eq!(snapshot.runtime_strings, program.strings);

    let restored = Vm::restore(program, snapshot.clone()).expect("duplicate string snapshot");
    assert_eq!(restored.snapshot(), snapshot);
}

#[test]
fn failed_dynamic_compilation_does_not_change_string_snapshot() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    runtime
        .compile_dynamic_expression("\"committed\"", Span::default())
        .expect("valid dynamic literal");
    let before = runtime.snapshot();
    for source in [")", "\"transient\" + )"] {
        assert!(
            runtime
                .compile_dynamic_expression(source, Span::default())
                .is_err(),
            "expected invalid expression: {source}"
        );
        assert_eq!(runtime.snapshot(), before);
        assert_eq!(runtime.dynamic_strings.id("transient"), None);
    }
}

#[test]
fn frame_replacement_rejects_oversized_legacy_layouts() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL LOCAL_TEST\nRETURN\n@LOCAL_TEST\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let variable = program
        .variables
        .iter()
        .position(|name| name == "LOCAL")
        .expect("LOCAL variable") as usize;
    program.variable_layouts[variable].dimensions = vec![1_000_001];
    let mut vm = Vm::new(program);
    let event = match vm.run(100) {
        VmEvent::OutputBatch { .. } => vm.run(100),
        event => event,
    };
    assert!(matches!(
        event,
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_VARIABLE_SIZE"
    ));
}

#[test]
fn snapshot_rejects_malformed_pending_expression_state() {
    let original = vm("#DIM VALUE, 2\n@SYSTEM_TITLE\nRETURN\n");
    let mut snapshot = original.snapshot();
    snapshot
        .pending_expressions
        .push(PendingExpression::Values {
            machine: ExpressionMachine::new(vec![ExprOp::Int(2)].into()),
            expressions: vec![vec![ExprOp::Int(2)].into()],
            next: 1,
            values: Vec::new(),
            continuation: Box::new(ExpressionContinuation::Times {
                variable: original.variable_ids["VALUE"],
                index_count: 0,
                denominator: 0,
            }),
            span: Span::default(),
        });
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("pending expression"))
    ));

    let mut snapshot = original.snapshot();
    let target: ExprCode = vec![ExprOp::Int(0)].into();
    snapshot
        .pending_expressions
        .push(PendingExpression::Values {
            machine: ExpressionMachine::new(target.clone()),
            expressions: vec![target.clone()],
            next: 1,
            values: Vec::new(),
            continuation: Box::new(ExpressionContinuation::TimesTarget {
                variable: original.variable_ids["VALUE"],
                target: vec![target],
                numerator: vec![ExprOp::Int(2)].into(),
                denominator: 0,
                static_factor: None,
            }),
            span: Span::default(),
        });
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("pending expression"))
    ));

    let indexed_target: ExprCode = vec![ExprOp::Int(0)].into();
    let mut snapshot = original.snapshot();
    snapshot
        .pending_expressions
        .push(PendingExpression::Values {
            machine: ExpressionMachine::new(indexed_target.clone()),
            expressions: vec![indexed_target.clone()],
            next: 1,
            values: Vec::new(),
            continuation: Box::new(ExpressionContinuation::TimesRead {
                variable: original.variable_ids["VALUE"],
                target: vec![indexed_target],
                indices: vec![2],
                denominator: 1,
                static_factor: None,
            }),
            span: Span::default(),
        });
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("pending expression"))
    ));

    let mut snapshot = original.snapshot();
    let bare_target: ExprCode = Vec::new().into();
    snapshot
        .pending_expressions
        .push(PendingExpression::Values {
            machine: ExpressionMachine::new(bare_target.clone()),
            expressions: vec![bare_target],
            next: 1,
            values: Vec::new(),
            continuation: Box::new(ExpressionContinuation::TimesRead {
                variable: original.variable_ids["VALUE"],
                target: Vec::new(),
                indices: Vec::new(),
                denominator: 1,
                static_factor: None,
            }),
            span: Span::default(),
        });
    assert!(Vm::restore(original.program.clone(), snapshot).is_ok());

    let mut snapshot = original.snapshot();
    snapshot
        .pending_expressions
        .push(PendingExpression::Values {
            machine: ExpressionMachine::new(vec![ExprOp::Int(0)].into()),
            expressions: vec![vec![ExprOp::Int(0)].into()],
            next: 1,
            values: Vec::new(),
            continuation: Box::new(ExpressionContinuation::BitUpdateBit {
                variable: original.variable_ids["VALUE"],
                indices: vec![2],
                bits: vec![vec![ExprOp::Int(0)].into()],
                next: 1,
                operation: brera_core::BitOperation::Set,
            }),
            span: Span::default(),
        });
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("pending expression"))
    ));
}

#[test]
fn snapshot_rejects_malformed_frame_initializer_continuation() {
    let source = "@SYSTEM_TITLE\nCALL PROBE\nRETURN\n@PROBE\n#DIM DYNAMIC WIDTH = STRLENS(GETLINESTR(\"-=\"))\nRETURN\n";
    let mut runtime = vm(source);
    assert!(matches!(runtime.run(100), VmEvent::HostRequest { .. }));
    let mut snapshot = runtime.snapshot();
    let mut invalid_value = snapshot.clone();
    for pending in &mut invalid_value.pending_expressions {
        if let PendingExpression::Values { continuation, .. } = pending
            && let ExpressionContinuation::FrameInitializer { value_index, .. } =
                continuation.as_mut()
        {
            *value_index = usize::MAX;
        }
    }
    assert!(matches!(
        Vm::restore(runtime.program.clone(), invalid_value),
        Err(SnapshotError::Malformed("pending frame initializer call"))
    ));
    let mut found = false;
    for pending in &mut snapshot.pending_expressions {
        let PendingExpression::Values { continuation, .. } = pending else {
            continue;
        };
        if let ExpressionContinuation::FrameInitializer { variable_index, .. } =
            continuation.as_mut()
        {
            *variable_index = usize::MAX;
            found = true;
        }
    }
    assert!(found, "expected a frame initializer continuation");
    let result = Vm::restore(runtime.program.clone(), snapshot);
    assert!(matches!(
        result,
        Err(SnapshotError::Malformed("pending frame initializer call"))
    ));
}

#[test]
fn snapshot_round_trips_event_frame_initializer_host_wait() {
    let source = "@SYSTEM_TITLE\nBEGIN FIRST\nRETURN\n@EVENTFIRST\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"─\"))\nPRINTVL WIDTH\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest { id, .. } = event else {
        panic!("expected event frame initializer host request, got {event:?}");
    };
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    assert_eq!(restored.restore_event(), Some(event.clone()));
    restored
        .resume_host(
            id,
            HostResponse::Text {
                value: "──".into()
            },
        )
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["2"]),
        }
    );
}

#[test]
fn snapshot_round_trips_startup_frame_initializer_host_wait() {
    let source =
        "@SYSTEM_TITLE\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"─\"))\nPRINTVL WIDTH\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest { id, .. } = event else {
        panic!("expected startup frame initializer host request, got {event:?}");
    };
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(
            id,
            HostResponse::Text {
                value: "──".into()
            },
        )
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["2"]),
        }
    );
}

#[test]
fn snapshot_round_trips_next_event_frame_initializer_host_wait() {
    let source = "@SYSTEM_TITLE\nCALLEVENT EVENTFIRST\nPRINTL done\nRETURN\n@EVENTFIRST\nPRINTL first\nRETURN\n@EVENTFIRST\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"─\"))\nPRINTVL WIDTH\nRETURN\n";
    let mut original = vm(source);
    let event = loop {
        match original.run(100) {
            event @ VmEvent::HostRequest { .. } => break event,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected next event frame initializer host request, got {event:?}"),
        }
    };
    let VmEvent::HostRequest { id, .. } = &event else {
        unreachable!()
    };
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    assert_eq!(restored.restore_event(), Some(event.clone()));
    restored
        .resume_host(
            *id,
            HostResponse::Text {
                value: "──".into()
            },
        )
        .unwrap();
    let mut output = String::new();
    for _ in 0..10 {
        match restored.run(100) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected restored next event result: {event:?}"),
        }
    }
    assert!(output.contains("2"));
    assert!(output.contains("done"));
}

#[test]
fn snapshot_round_trips_post_load_event_frame_initializer_host_wait() {
    let source = "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\nLOADDATA 0\nRETURN\n@EVENTLOAD\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"─\"))\nPRINTVL WIDTH\nPRINTL loaded\nRETURN\n@SHOW_SHOP\nPRINTL shop\nRETURN\n@USERSHOP\nRETURN\n";
    let mut original = vm(source);
    let document = original.save_document("slot".into()).unwrap();
    let load_id = loop {
        match original.run(1_000) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::ReadSaveData { .. },
                ..
            } => break id,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected LOADDATA host request, got {event:?}"),
        }
    };
    original
        .resume_host(
            load_id,
            HostResponse::SaveData {
                document: Some(document),
            },
        )
        .unwrap();
    let event = loop {
        match original.run(1_000) {
            event @ VmEvent::HostRequest {
                request: HostRequest::LineString { .. },
                ..
            } => break event,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected post-load line-string request, got {event:?}"),
        }
    };
    let VmEvent::HostRequest { id, .. } = &event else {
        unreachable!();
    };
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    assert_eq!(restored.restore_event(), Some(event.clone()));
    restored
        .resume_host(
            *id,
            HostResponse::Text {
                value: "──".into()
            },
        )
        .unwrap();
    let mut output = String::new();
    for _ in 0..16 {
        match restored.run(1_000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => break,
            event => panic!("unexpected post-load result: {event:?}"),
        }
    }
    assert!(output.contains("2"));
    assert!(output.contains("loaded"));
    assert!(output.contains("shop"));
}

#[test]
fn mutation_continuations_survive_incremental_snapshots() {
    let mut vm = vm("#DIM A, 4\n\
         #DIM B, 2\n\
         @SYSTEM_TITLE\n\
         ADDVOIDCHARA\n\
         TARGET = 0\n\
         CFLAG:0:1 = 10\n\
         B = 10, 0\n\
         SETBIT A:SLOW(1), SLOW(1), SLOW(2)\n\
         ARRAYSHIFT A, SLOW(1), SLOW(9), SLOW(0), SLOW(2)\n\
         TIMES B, SLOW(2)/1\n\
         TIMES CFLAG:SLOW(1), SLOW(2)/1\n\
         PRINTFORML {A:0},{A:1},{A:2},{B:0},{CFLAG:1}\n\
         RETURN\n\
         @SLOW(V)\n\
         #FUNCTION\n\
         #DIM I\n\
         FOR I, 0, 10\n\
         NEXT\n\
         RETURNF V\n");
    let mut output = Vec::new();
    for _ in 0..2_000 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore mutation snapshot");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["9,0,0,20,20"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("mutation continuations did not complete");
}

#[test]
fn snapshot_rejects_malformed_call_continuation_job_index() {
    let source = "@SYSTEM_TITLE\nCALL F(GETTIME())\nRETURN\n@F(ARG)\nRETURN\n";
    let mut original = vm(source);
    let host_id = loop {
        match original.run(1_000) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => break id,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected clock request, got {event:?}"),
        }
    };

    let mut malformed = original.snapshot();
    let mut found = false;
    for pending in &mut malformed.pending_expressions {
        let PendingExpression::Values { continuation, .. } = pending else {
            continue;
        };
        let ExpressionContinuation::Call { jobs, prepared, .. } = continuation.as_mut() else {
            continue;
        };
        jobs.first_mut().expect("scheduled call job").index = prepared.len();
        found = true;
        break;
    }
    assert!(found, "clock argument call continuation was not captured");
    let malformed = rmp_serde::from_slice(
        &rmp_serde::to_vec_named(&malformed).expect("encode malformed snapshot"),
    )
    .expect("decode malformed snapshot");
    assert!(matches!(
        Vm::restore(original.program.clone(), malformed),
        Err(SnapshotError::Malformed("pending call"))
    ));

    let mut restored = Vm::restore(original.program.clone(), original.snapshot())
        .expect("valid call continuation should restore");
    restored
        .resume_host(
            host_id,
            HostResponse::Clock {
                packed: 2_030_010_203_040_500,
                text: "2030/01/02 03:04:05".into(),
                milliseconds: 0,
            },
        )
        .expect("clock response");
    for _ in 0..100 {
        match restored.run(1_000) {
            VmEvent::Halt { .. } => return,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected event after valid continuation restore: {event:?}"),
        }
    }
    panic!("valid call continuation did not halt");
}

#[test]
fn snapshot_rejects_malformed_function_argument_sink_index() {
    let source = "@SYSTEM_TITLE\nPRINTVL F(GETTIME())\nRETURN\n@F(ARG)\n#FUNCTION\nRETURNF ARG\n";
    let mut original = vm(source);
    let host_id = loop {
        match original.run(1_000) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => break id,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected clock request, got {event:?}"),
        }
    };
    let valid = original.snapshot();
    let mut malformed = valid.clone();
    let mut found = false;
    for pending in &mut malformed.pending_expressions {
        for frame in &mut pending.machine_mut().frames {
            let ExpressionSink::FunctionArgument { jobs, values, .. } = &mut frame.sink else {
                continue;
            };
            jobs.first_mut().expect("function argument job").index = values.len();
            found = true;
            break;
        }
        if found {
            break;
        }
    }
    assert!(found, "function argument sink was not captured");
    let malformed = rmp_serde::from_slice(
        &rmp_serde::to_vec_named(&malformed).expect("encode malformed snapshot"),
    )
    .expect("decode malformed snapshot");
    assert!(matches!(
        Vm::restore(original.program.clone(), malformed),
        Err(SnapshotError::Malformed("pending expression"))
    ));
    let mut restored = Vm::restore(original.program.clone(), valid).expect("valid sink restore");
    restored
        .resume_host(
            host_id,
            HostResponse::Clock {
                packed: 2_030_010_203_040_500,
                text: "2030/01/02 03:04:05".into(),
                milliseconds: 0,
            },
        )
        .expect("clock response");
    for _ in 0..100 {
        match restored.run(1_000) {
            VmEvent::Halt { .. } => return,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected event after valid sink restore: {event:?}"),
        }
    }
    panic!("valid function argument sink did not halt");
}

#[test]
fn snapshot_rejects_malformed_data_table_pair_sink_index() {
    let source = "@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nPRINTVL DT_ROW_ADD(\"db\", SLOWSTR(\"column\"), SLOWSTR(\"value\"))\nRETURN\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n";
    let mut original = vm(source);
    let valid = loop {
        match original.run(1) {
            VmEvent::Yield | VmEvent::OutputBatch { .. } => {
                let snapshot = original.snapshot();
                if snapshot.pending_expressions.iter().any(|pending| {
                    pending.machine().frames.iter().any(|frame| {
                        matches!(
                            &frame.sink,
                            ExpressionSink::DataTableRowPairName { .. }
                                | ExpressionSink::DataTableRowPairValue { .. }
                        )
                    })
                }) {
                    break snapshot;
                }
            }
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => {
                original
                    .resume_host(id, HostResponse::Integer { value: 1 })
                    .unwrap();
            }
            event => panic!("expected a data table pair sink, got {event:?}"),
        }
    };
    let mut malformed = valid.clone();
    let mut found = false;
    for pending in &mut malformed.pending_expressions {
        for frame in &mut pending.machine_mut().frames {
            match &mut frame.sink {
                ExpressionSink::DataTableRowPairName { state }
                | ExpressionSink::DataTableRowPairValue { state, .. } => {
                    state.next = state.pairs.len();
                    found = true;
                    break;
                }
                _ => {}
            }
        }
        if found {
            break;
        }
    }
    assert!(found, "data table pair sink was not captured");
    let malformed = rmp_serde::from_slice(
        &rmp_serde::to_vec_named(&malformed).expect("encode malformed snapshot"),
    )
    .expect("decode malformed snapshot");
    assert!(matches!(
        Vm::restore(original.program.clone(), malformed),
        Err(SnapshotError::Malformed("pending expression"))
    ));
    Vm::restore(original.program.clone(), valid).expect("valid data table sink restore");
}

#[test]
fn snapshot_rejects_malformed_character_varset_continuation() {
    let source = "@SYSTEM_TITLE\nADDVOIDCHARA\nCVARSET CFLAG, SLOW(0), SLOW(7)\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n";
    let mut original = vm(source);
    let valid = loop {
        match original.run(1) {
            VmEvent::Yield | VmEvent::OutputBatch { .. } => {
                let snapshot = original.snapshot();
                if snapshot.pending_expressions.iter().any(|pending| {
                    matches!(
                        pending,
                        PendingExpression::Values {
                            continuation,
                            ..
                        } if matches!(
                            continuation.as_ref(),
                            ExpressionContinuation::CharacterVarSet { .. }
                        )
                    )
                }) {
                    break snapshot;
                }
            }
            event => panic!("expected a CVARSET continuation, got {event:?}"),
        }
    };
    let mut malformed = valid.clone();
    let mut found = false;
    for pending in &mut malformed.pending_expressions {
        let PendingExpression::Values { continuation, .. } = pending else {
            continue;
        };
        let ExpressionContinuation::CharacterVarSet { variable, .. } = continuation.as_mut() else {
            continue;
        };
        *variable = u32::MAX;
        found = true;
        break;
    }
    assert!(found, "CVARSET continuation was not captured");
    let malformed = rmp_serde::from_slice(
        &rmp_serde::to_vec_named(&malformed).expect("encode malformed snapshot"),
    )
    .expect("decode malformed snapshot");
    assert!(matches!(
        Vm::restore(original.program.clone(), malformed),
        Err(SnapshotError::Malformed("pending expression"))
    ));
    Vm::restore(original.program.clone(), valid).expect("valid CVARSET restore");
}

#[test]
fn snapshot_rejects_malformed_scalar_and_sparse_variables() {
    let original = vm(
        "#DIM VALUE\n#DIM A, 1000000\n#DIM B, 1000000\n#DIM BIG, 1000000\n@SYSTEM_TITLE\nINPUT\nRETURN\n",
    );
    let value = original.variable_ids["VALUE"] as usize;
    let big = original.variable_ids["BIG"];

    let mut scalar = original.snapshot();
    scalar.variables[value] = Value::String("wrong");
    assert!(matches!(
        Vm::restore(original.program.clone(), scalar),
        Err(SnapshotError::ScalarVariableLayout {
            variable,
            expected: "integer",
            actual: "string",
        }) if variable == "VALUE"
    ));

    let mut sparse = original.snapshot();
    sparse.indexed_variables.push(IndexedValue {
        variable: big,
        indices: vec![0],
        value: Value::String("wrong"),
    });
    assert!(matches!(
        Vm::restore(original.program.clone(), sparse),
        Err(SnapshotError::Malformed("indexed variable"))
    ));

    let mut duplicate = original.snapshot();
    duplicate.indexed_variables.extend([
        IndexedValue {
            variable: big,
            indices: vec![0],
            value: Value::Int(1),
        },
        IndexedValue {
            variable: big,
            indices: vec![0],
            value: Value::Int(2),
        },
    ]);
    assert!(matches!(
        Vm::restore(original.program.clone(), duplicate),
        Err(SnapshotError::Malformed("indexed variable"))
    ));
}

#[test]
fn snapshot_rejects_malformed_data_tables() {
    let original = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut snapshot = original.snapshot();
    let mut table = DataTable::new();
    table
        .rows
        .push(crate::data_table::DataRow { values: vec![] });
    snapshot.data_tables.insert("broken".into(), table);
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed(
            "DataTable row has an invalid width"
        ))
    ));

    let mut snapshot = original.snapshot();
    let mut table = DataTable::new();
    table.add_row(&[]).unwrap();
    table.next_id = 1;
    snapshot.data_tables.insert("broken".into(), table);
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed(
            "DataTable next id is inconsistent"
        ))
    ));

    let mut snapshot = original.snapshot();
    let mut table = DataTable::new();
    table.add_column("name".into(), crate::data_table::DataKind::String, true);
    table
        .add_row(&[(
            "name".into(),
            crate::data_table::DataValue::String("same".into()),
        )])
        .unwrap();
    table
        .add_row(&[(
            "name".into(),
            crate::data_table::DataValue::String("same".into()),
        )])
        .unwrap();
    table.constraints.push(crate::data_table::UniqueConstraint {
        columns: vec![1],
        primary_key: false,
    });
    snapshot.data_tables.insert("broken".into(), table);
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed(
            "DataTable unique constraint has duplicate values"
        ))
    ));

    let mut snapshot = original.snapshot();
    let mut table = DataTable::new();
    table.add_column("name".into(), crate::data_table::DataKind::String, true);
    table.add_row(&[]).unwrap();
    table.add_row(&[]).unwrap();
    table.constraints.push(crate::data_table::UniqueConstraint {
        columns: vec![1],
        primary_key: false,
    });
    snapshot.data_tables.insert("broken".into(), table);
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed(
            "DataTable unique constraint has duplicate values"
        ))
    ));

    let mut snapshot = original.snapshot();
    snapshot.data_tables.insert(
        brera_core::EraString::from("x".repeat(super::persistence::MAX_SNAPSHOT_TABLE_BYTES + 1)),
        DataTable::new(),
    );
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("snapshot budget"))
    ));

    let mut snapshot = original.snapshot();
    let mut table = DataTable::new();
    table.rows = vec![crate::data_table::DataRow { values: Vec::new() }; 1_000_001];
    snapshot.data_tables.insert("broken".into(), table);
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("snapshot budget"))
    ));
}

#[test]
fn snapshot_accepts_canonical_data_tables() {
    let original = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut snapshot = original.snapshot();
    let mut table = DataTable::new();
    table.add_row(&[]).unwrap();
    snapshot.data_tables.insert("valid".into(), table);
    assert!(Vm::restore(original.program.clone(), snapshot).is_ok());
}

#[test]
fn snapshot_rejects_impossible_pending_events_and_restores_terminal_quit() {
    let mut original = vm("@SYSTEM_TITLE\nRETURN\n");
    let mut snapshot = original.snapshot();
    snapshot.pending_event = Some(VmEvent::Halt { result: 999 });
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("pending event"))
    ));

    assert!(matches!(original.run(100), VmEvent::Halt { .. }));
    assert!(Vm::restore(original.program.clone(), original.snapshot()).is_ok());

    for (builtin, restart, confirm) in [
        ("QUIT", false, true),
        ("QUIT_AND_RESTART", true, true),
        ("FORCE_QUIT", false, false),
        ("FORCE_QUIT_AND_RESTART", true, false),
    ] {
        let mut original = vm(&format!(
            "@SYSTEM_TITLE\nPRINTL before\n{builtin}\nRETURN\n"
        ));
        assert!(matches!(original.run(100), VmEvent::OutputBatch { .. }));
        let snapshot = original.snapshot();
        assert!(snapshot.halted);
        assert_eq!(
            snapshot.pending_event,
            Some(VmEvent::Quit { restart, confirm })
        );
        let mut restored = Vm::restore(original.program.clone(), snapshot.clone())
            .expect("terminal quit snapshot restores");
        assert_eq!(restored.run(100), VmEvent::Quit { restart, confirm });
        assert!(matches!(restored.run(100), VmEvent::Halt { .. }));

        let mut non_halted = snapshot;
        non_halted.halted = false;
        assert!(matches!(
            Vm::restore(original.program.clone(), non_halted),
            Err(SnapshotError::Malformed("pending event"))
        ));
    }
}

#[test]
fn snapshot_rejects_call_frame_storage_mismatches() {
    let source = "@SYSTEM_TITLE\nLOCAL:0 = 5\nCALL F\nPRINTVL LOCAL:0\nRETURN\n@F\nINPUT\nRETURN\n";
    let mut original = vm(source);
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected nested input");
    };
    let snapshot = original.snapshot();

    let mut restored = Vm::restore(original.program.clone(), snapshot.clone()).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["5"])
        }
    );

    let mut malformed = snapshot;
    let variable = original.variable_ids["LOCAL"];
    let state = malformed
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
        .find(|state| state.variable == variable)
        .expect("saved LOCAL frame state");
    state.dense = Some(vec![Value::Int(99)]);
    state.dense_dirty = Some(vec![false]);
    state.dense_dirty_indices = Some(Vec::new());
    assert!(matches!(
        Vm::restore(original.program.clone(), malformed),
        Err(SnapshotError::Malformed("call frame dense variable"))
    ));
}

#[test]
fn snapshot_rejects_out_of_range_call_frame_sparse_indices() {
    let source = "@SYSTEM_TITLE\nCALL F\nRETURN\n@F\nINPUT\nRETURN\n";
    let mut original = vm(source);
    assert!(matches!(original.run(100), VmEvent::NeedInput { .. }));
    let variable = original.variable_ids["LOCAL"];
    let length = original.program.variable_layouts[variable as usize].dimensions[0];
    let mut snapshot = original.snapshot();
    snapshot.dense_variables[variable as usize] = None;
    let state = snapshot
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
        .find(|state| state.variable == variable)
        .expect("saved LOCAL frame state");
    state.dense = None;
    state.dense_dirty = None;
    state.dense_dirty_indices = None;
    state.sparse = vec![(vec![i64::from(length - 1)], Value::Int(7))];
    assert!(Vm::restore(original.program.clone(), snapshot.clone()).is_ok());

    let state = snapshot
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
        .find(|state| state.variable == variable)
        .expect("saved LOCAL frame state");
    state.sparse = vec![(vec![i64::from(length)], Value::Int(7))];
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("call frame sparse variable"))
    ));
}

#[test]
fn snapshot_rejects_out_of_range_call_frame_character_indices() {
    let source = "@SYSTEM_TITLE\nCALL F\nRETURN\n@F\nINPUT\nRETURN\n";
    let mut original = vm(source);
    assert!(matches!(original.run(100), VmEvent::NeedInput { .. }));
    let variable = original.variable_ids["LOCAL"];
    let mut snapshot = original.snapshot();
    snapshot.character_count = 1;
    snapshot.dense_variables[variable as usize] = None;
    std::sync::Arc::make_mut(&mut original.program).variable_layouts[variable as usize].character =
        true;
    snapshot.continuation_compatibility = Vm::new(original.program.clone())
        .snapshot()
        .continuation_compatibility;
    let state = snapshot
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
        .find(|state| state.variable == variable)
        .expect("saved LOCAL frame state");
    state.dense = None;
    state.dense_dirty = None;
    state.dense_dirty_indices = None;
    state.sparse = vec![(vec![0, 0], Value::Int(7))];
    assert!(Vm::restore(original.program.clone(), snapshot.clone()).is_ok());

    let state = snapshot
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
        .find(|state| state.variable == variable)
        .expect("saved LOCAL frame state");
    state.sparse = vec![(vec![1, 0], Value::Int(7))];
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("call frame sparse variable"))
    ));
}

#[test]
fn snapshot_rejects_program_counters_outside_their_functions() {
    let source = "@SYSTEM_TITLE\nCALL F\nRETURN\n@F\nINPUT\nRETURN\n@OTHER\nRETURN\n";
    let mut original = vm(source);
    let VmEvent::NeedInput { .. } = original.run(100) else {
        panic!("expected nested input");
    };
    let snapshot = original.snapshot();
    assert!(Vm::restore(original.program.clone(), snapshot.clone()).is_ok());

    let other = original
        .program
        .function(original.function_ids["OTHER"])
        .expect("OTHER function");
    let mut current = snapshot.clone();
    current.pc = other.entry + 1;
    assert!(matches!(
        Vm::restore(original.program.clone(), current),
        Err(SnapshotError::Malformed("program counter"))
    ));

    let mut caller = snapshot;
    caller
        .call_stack
        .last_mut()
        .expect("caller frame")
        .return_pc = other.entry + 1;
    assert!(matches!(
        Vm::restore(original.program.clone(), caller),
        Err(SnapshotError::Malformed("program counter"))
    ));

    let system = vm("@EVENTLOAD\nRETURN\n");
    let system_snapshot = system.snapshot();
    assert_eq!(system_snapshot.current_function, None);
    assert!(Vm::restore(system.program.clone(), system_snapshot).is_ok());
}

#[test]
fn snapshot_rejects_non_callable_functions_and_current_function_end() {
    let source = "@SYSTEM_TITLE\nCALL F\nRETURN\n@F\nINPUT\nRETURN\n@BROKEN\nNOT_A_COMMAND\n";
    let mut original = vm(source);
    assert!(matches!(original.run(100), VmEvent::NeedInput { .. }));
    let broken = original
        .program
        .functions
        .iter()
        .find(|function| function.source_name == "BROKEN")
        .expect("skipped function")
        .id;
    assert!(!original.program.function(broken).unwrap().callable);

    let snapshot = original.snapshot();

    let mut current = snapshot.clone();
    current.current_function = Some(broken);
    current.pc = original.program.function(broken).unwrap().entry;
    assert!(matches!(
        Vm::restore(original.program.clone(), current),
        Err(SnapshotError::Malformed("program address or variable id"))
    ));

    let mut caller = snapshot.clone();
    let frame = caller.call_stack.last_mut().expect("caller frame");
    frame.function = Some(broken);
    frame.return_pc = original.program.function(broken).unwrap().entry;
    assert!(matches!(
        Vm::restore(original.program.clone(), caller),
        Err(SnapshotError::Malformed("program address or variable id"))
    ));

    let mut dispatch = snapshot.clone();
    dispatch
        .call_stack
        .last_mut()
        .expect("caller frame")
        .dispatch_remaining = vec![broken];
    assert!(matches!(
        Vm::restore(original.program.clone(), dispatch),
        Err(SnapshotError::Malformed("call frame dispatch"))
    ));

    let mut end = snapshot;
    let current = end.current_function.expect("active function");
    end.pc = original.program.function(current).unwrap().end;
    assert!(matches!(
        Vm::restore(original.program, end),
        Err(SnapshotError::Malformed("program counter"))
    ));
}

#[test]
fn snapshot_backfills_compact_call_frame_dirty_metadata() {
    let source = "@SYSTEM_TITLE\nLOCAL:0 = 5\nCALL F\nPRINTVL LOCAL:0\nRETURN\n@F\nINPUT\nRETURN\n";
    let mut original = vm(source);
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected nested input");
    };
    let mut snapshot = original.snapshot();
    let variable = original.variable_ids["LOCAL"];
    let state = snapshot
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
        .find(|state| state.variable == variable)
        .expect("saved LOCAL frame state");
    state.dense_dirty = None;
    state.dense_dirty_indices = None;

    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["5"])
        }
    );
}

#[test]
fn snapshot_preserves_button_only_input_values() {
    let mut original =
        vm("@SYSTEM_TITLE\nPRINTBUTTON \"seven\", 7\nBINPUT 0\nPRINTVL RESULT\nRETURN\n");
    assert!(matches!(original.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected button-only input");
    };
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    assert_eq!(
        restored
            .resume_input(generation, Value::Int(8))
            .unwrap_err()
            .code,
        "E_BINPUT_VALUE"
    );
    restored.resume_input(generation, Value::Int(7)).unwrap();
    assert!(matches!(restored.run(100), VmEvent::OutputBatch { .. }));
}

#[test]
fn snapshot_preserves_save_game_menu_state() {
    let config = ProjectConfig {
        save_data_count: 1,
        ..ProjectConfig::default()
    };
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            project_config: Some(config),
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nBEGIN SHOP\n@EVENTSHOP\nSAVEGAME\nPRINTL resumed\nRETURN\n@SHOW_SHOP\nRETURN\n"
                    .into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap();
    let mut original = Vm::new(program);
    let VmEvent::HostRequest { id, request } = original.run(100) else {
        panic!("expected save slot read");
    };
    assert_eq!(
        request,
        HostRequest::ReadSaveHeader {
            path: "save00.sav".into(),
            scan_remaining: Some(0),
        }
    );
    original
        .resume_host(id, HostResponse::SaveData { document: None })
        .unwrap();
    assert!(matches!(original.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected save menu input");
    };
    let snapshot = original.snapshot();
    assert!(snapshot.save_game.is_some());
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(100)).unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["resumed"])
        }
    );
}

#[test]
fn default_title_load_enters_the_shop_input_loop() {
    let mut vm = default_title_vm("@SHOW_SHOP\nPRINTL shop\n@USERSHOP\nRETURN\n", 1);
    assert!(matches!(vm.run(1_000), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(1_000) else {
        panic!("expected title input");
    };
    let document = vm.save_document("slot zero".into()).unwrap();
    vm.resume_input(generation, Value::Int(1)).unwrap();
    for expected in [Some(document.clone()), None] {
        let VmEvent::HostRequest { id, request } = vm.run(1_000) else {
            panic!("expected save slot read");
        };
        assert!(matches!(request, HostRequest::ReadSaveHeader { .. }));
        vm.resume_host(id, HostResponse::SaveData { document: expected })
            .unwrap();
    }
    assert!(matches!(vm.run(1_000), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(1_000) else {
        panic!("expected load menu input");
    };
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::HostRequest {
        id,
        request: HostRequest::ReadSaveData { .. },
    } = vm.run(1_000)
    else {
        panic!("expected selected slot read");
    };
    vm = Vm::restore(vm.program.clone(), vm.snapshot()).unwrap();
    vm.resume_host(
        id,
        HostResponse::SaveData {
            document: Some(document.clone()),
        },
    )
    .unwrap();
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::HostRequest {
                id,
                request: HostRequest::ReadSaveData { .. },
            } => vm
                .resume_host(
                    id,
                    HostResponse::SaveData {
                        document: Some(document.clone()),
                    },
                )
                .unwrap(),
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected post-load title event: {event:?}"),
        }
    }
    assert_eq!(vm.system_phase, super::RuntimePhase::Shop);
}

#[test]
fn snapshot_preserves_continuous_training_state() {
    let mut original = vm(
        "#DIM SELECTCOM, 4\n@SYSTEM_TITLE\nSELECTCOM:1 = 7\nSELECTCOM:2 = 9\nCALLTRAIN 2\nINPUT\nRETURN\n",
    );
    let VmEvent::NeedInput { .. } = original.run(100) else {
        panic!("expected input after CALLTRAIN");
    };
    assert_eq!(original.train_control.commands, [7, 9]);
    assert!(original.train_control.active);
    let restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    assert_eq!(restored.train_control, original.train_control);
}

#[test]
fn snapshot_rejects_invalid_train_counters_after_wire_round_trip() {
    let mut original = vm("#DIMS TRAINNAME, 2\n\
         @SYSTEM_TITLE\n\
         TRAINNAME:0 = \"FIRST\"\n\
         TRAINNAME:1 = \"SECOND\"\n\
         BEGIN TRAIN\n\
         @EVENTTRAIN\n\
         RETURN\n\
         @SHOW_STATUS\n\
         RETURN\n\
         @COM_ABLE0\n\
         INPUT\n\
         RETURN 1\n\
         @COM_ABLE1\n\
         RETURN 1\n\
         @SHOW_USERCOM\n\
         RETURN\n");
    let (_, kind) = next_train_snapshot_input(&mut original);
    assert_eq!(kind, crate::InputKind::Integer);
    let snapshot = original.snapshot();
    let task = snapshot.train_task.as_ref().expect("train task");
    assert_eq!(task.stage, TrainStage::WaitComAble);
    assert_eq!(task.scan_index, 1);
    assert_eq!(task.scan_choice, 1);
    assert_eq!(task.printed, 0);
    let round_trip = rmp_serde::from_slice::<crate::VmSnapshot>(
        &rmp_serde::to_vec_named(&snapshot).expect("encode train snapshot"),
    )
    .expect("decode train snapshot");
    let restored = Vm::restore(original.program.clone(), round_trip.clone())
        .expect("normal suspended train snapshot");
    assert_eq!(restored.snapshot().train_task, snapshot.train_task);

    fn rejects(
        program: &std::sync::Arc<brera_core::Program>,
        mut snapshot: crate::VmSnapshot,
        update: impl FnOnce(&mut TrainTask),
    ) {
        update(snapshot.train_task.as_mut().expect("train task"));
        assert!(matches!(
            Vm::restore(program.clone(), snapshot),
            Err(SnapshotError::Malformed("train task state"))
        ));
    }

    rejects(&original.program, round_trip.clone(), |task| {
        task.scan_index = i64::MAX
    });
    rejects(&original.program, round_trip.clone(), |task| {
        task.scan_index = -1
    });
    rejects(&original.program, round_trip.clone(), |task| {
        task.scan_choice = i64::MAX
    });
    rejects(&original.program, round_trip.clone(), |task| {
        task.scan_choice = 0
    });
    rejects(&original.program, round_trip.clone(), |task| {
        task.printed = i64::MAX
    });
}

#[test]
fn snapshot_preserves_pending_train_end_wait() {
    let mut original = vm("#DIMS TRAINNAME, 1\n\
         @SYSTEM_TITLE\n\
         TRAINNAME:0 = \"COMMAND\"\n\
         BEGIN TRAIN\n\
         @EVENTTRAIN\n\
         RETURN\n\
         @SHOW_STATUS\n\
         RETURN\n\
         @COM_ABLE0\n\
         RETURN 1\n\
         @SHOW_USERCOM\n\
         RETURN\n\
         @USERCOM\n\
         RETURN\n\
         @EVENTCOM\n\
         RETURN\n\
         @COM0\n\
         RETURN 1\n\
         @SOURCE_CHECK\n\
         RETURN\n\
         @EVENTCOMEND\n\
         PRINTL event-com-end\n\
         RETURN\n");
    let (generation, _) = next_train_snapshot_input(&mut original);
    original.resume_input(generation, Value::Int(0)).unwrap();
    for _ in 0..100 {
        match original.run(1) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => panic!("implicit train wait was reached too early"),
            event => panic!("unexpected train event: {event:?}"),
        }
        if original
            .snapshot()
            .train_task
            .as_ref()
            .is_some_and(|task| task.need_wait_to_event_com_end)
        {
            break;
        }
    }
    let snapshot = original.snapshot();
    assert!(
        snapshot
            .train_task
            .as_ref()
            .is_some_and(|task| task.need_wait_to_event_com_end)
    );
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    let (generation, kind) = next_train_snapshot_input(&mut restored);
    assert_eq!(kind, crate::InputKind::EnterKey);
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        next_train_snapshot_input(&mut restored).1,
        crate::InputKind::Integer
    );
}

fn next_train_snapshot_input(vm: &mut Vm) -> (u64, crate::InputKind) {
    for _ in 0..100 {
        match vm.run(1_000) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::NeedInput {
                generation, kind, ..
            } => return (generation, kind),
            event => panic!("unexpected train event: {event:?}"),
        }
    }
    panic!("train fixture did not suspend");
}

#[test]
fn snapshot_preserves_forced_kana_mode() {
    let mut original = vm("@SYSTEM_TITLE\nFORCEKANA 1\nINPUT\nPRINTKL かな\nRETURN\n");
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input after FORCEKANA");
    };
    let snapshot = original.snapshot();
    assert_eq!(snapshot.kana_mode, 1);
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "カナ".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn snapshot_restores_explicit_default_font_through_html_and_reset() {
    let mut original = vm(
        "@SYSTEM_TITLE\nSETFONT \"ＭＳ ゴシック\"\nINPUT\nHTML_PRINT \"inside\"\nSETFONT \"\"\nPRINTL after\nRETURN\n",
    );
    let VmEvent::OutputBatch { .. } = original.run(100) else {
        panic!("expected SETFONT output");
    };
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input");
    };
    let snapshot = original.snapshot();
    assert_eq!(
        snapshot.font_name,
        original.program.project_config.font_name
    );
    assert_eq!(snapshot.font_explicit, Some(true));
    let bytes = rmp_serde::to_vec_named(&snapshot).unwrap();
    let snapshot = rmp_serde::from_slice(&bytes).unwrap();
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::OutputBatch { ops } = restored.run(100) else {
        panic!("expected HTML output");
    };
    let fonts: Vec<_> = ops
        .into_iter()
        .filter_map(|op| match op {
            OutputOp::Font { name } => Some(name),
            _ => None,
        })
        .collect();
    assert!(
        fonts
            .windows(3)
            .any(|window| window == [None, Some("ＭＳ ゴシック".to_owned()), None]),
        "{fonts:?}"
    );

    let mut old = original.snapshot();
    old.font_explicit = None;
    let old_bytes = rmp_serde::to_vec_named(&old).unwrap();
    let old_roundtrip = rmp_serde::from_slice(&old_bytes).unwrap();
    assert!(
        !Vm::restore(original.program.clone(), old_roundtrip)
            .unwrap()
            .font_explicit
    );
    old.font_name = "Other font".into();
    let old_bytes = rmp_serde::to_vec_named(&old).unwrap();
    let old_roundtrip = rmp_serde::from_slice(&old_bytes).unwrap();
    assert!(
        Vm::restore(original.program.clone(), old_roundtrip)
            .unwrap()
            .font_explicit
    );

    let mut empty_argument = vm("@SYSTEM_TITLE\nSETFONT \"Other font\"\nSETFONT\nINPUT\nRETURN\n");
    let VmEvent::OutputBatch { ops } = empty_argument.run(100) else {
        panic!("expected SETFONT output");
    };
    assert!(ops.contains(&OutputOp::Font { name: None }));
    assert!(!empty_argument.font_explicit);
}

#[test]
fn snapshot_preserves_font_style() {
    let mut original = vm(
        "@SYSTEM_TITLE\nSETFONT \"Snapshot Mono\"\nFONTSTYLE 12\nINPUT\nPRINTFORML %GETFONT()%/{GETSTYLE()}\nRETURN\n",
    );
    let VmEvent::OutputBatch { .. } = original.run(100) else {
        panic!("expected style output");
    };
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input after FONTSTYLE");
    };
    let snapshot = original.snapshot();
    assert_eq!(snapshot.font_name, "Snapshot Mono");
    assert_eq!(snapshot.font_style, 12);
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["Snapshot Mono/12"])
        }
    );
}

#[test]
fn snapshot_preserves_tooltip_state() {
    let mut original = vm(
        "@SYSTEM_TITLE\nTOOLTIP_CUSTOM 1\nTOOLTIP_IMG 1\nTOOLTIP_FORMAT 2\nTOOLTIP_SETCOLOR 66051, 263430\nTOOLTIP_SETDELAY 25\nTOOLTIP_SETDURATION 40000\nTOOLTIP_SETFONT \"Snapshot Tooltip\"\nTOOLTIP_SETFONTSIZE 14\nINPUT\nHTML_PRINT \"<nonbutton title='tip'>A</nonbutton>\"\nRETURN\n",
    );
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input after tooltip setup");
    };
    let snapshot = original.snapshot();
    assert_eq!(
        snapshot.tooltip,
        TooltipState {
            custom: true,
            image: true,
            foreground: 0x01_02_03,
            background: 0x04_05_06,
            delay: 25,
            duration: i16::MAX as u32,
            font: "Snapshot Tooltip".into(),
            font_size: 14,
            format: 2,
        }
    );
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::OutputBatch { ops } = restored.run(100) else {
        panic!("expected titled output after snapshot restore");
    };
    assert!(ops.contains(&OutputOp::Tooltip {
        content: Some("tip".into()),
        image: true,
        custom: true,
        foreground: 0x01_02_03,
        background: 0x04_05_06,
        delay: 25,
        duration: i16::MAX as u32,
        font: "Snapshot Tooltip".into(),
        font_size: 14,
        format: 2,
    }));
}

#[test]
fn snapshot_preserves_flow_input_and_hotkey_state() {
    let mut original = vm(
        "@SYSTEM_TITLE\nRESULT = FLOWINPUT(7, 1, 1, 1)\nRESULT = FLOWINPUT(-9)\nRESULT = FLOWINPUTS(1, \"fallback\")\nRESULT = FLOWINPUTS(0)\nRESULT = HOTKEY_STATE_INIT(3)\nRESULT = HOTKEY_STATE(1, -27)\nRETURN\n",
    );
    assert_eq!(original.run(100), VmEvent::Halt { result: 0 });
    let snapshot = original.snapshot();
    assert_eq!(
        snapshot.flow_input,
        FlowInputState {
            default_integer: -9,
            enabled: true,
            allow_skip: true,
            force_skip: true,
            default_string: "fallback".into(),
            string_mode: false,
        }
    );
    assert_eq!(snapshot.hotkey_state, Some(vec![0, -27, 0]));
    let restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    assert_eq!(restored.flow_input.default_integer, -9);
    assert_eq!(restored.hotkey_state, Some(vec![0, -27, 0]));
}

#[test]
fn snapshot_preserves_pending_returnform_strings() {
    let source = "@SYSTEM_TITLE\nCALL VALUE\nPRINTVL RESULT\nRETURN\n@VALUE\nRETURNFORM STRLENS(\"runtime literal\") + SLOW()\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 100\nNEXT\nRETURNF 4\n";
    let fresh_program = vm(source).program;
    let mut original = vm(source);
    let snapshot = loop {
        match original.run(5) {
            VmEvent::Yield
                if original
                    .dynamic_strings
                    .values()
                    .iter()
                    .any(|value| value == "runtime literal") =>
            {
                break original.snapshot();
            }
            VmEvent::Fault { fault } => panic!("{fault:?}"),
            VmEvent::Halt { .. } => panic!("RETURNFORM completed before snapshot"),
            _ => {}
        }
    };
    assert!(snapshot.runtime_strings.len() > fresh_program.strings.len());
    let mut restored = Vm::restore(fresh_program, snapshot).unwrap();
    loop {
        match restored.run(100) {
            VmEvent::OutputBatch { ops } => {
                assert_eq!(ops, text_lines(&["19"]));
                break;
            }
            VmEvent::Yield => {}
            event => panic!("unexpected restored event {event:?}"),
        }
    }
}

#[test]
fn snapshot_preserves_pending_strform_strings() {
    let source = "@SYSTEM_TITLE\n#DIMS TEMPLATE\nTEMPLATE = \"runtime={SLOW()}\"\nPRINTSL STRFORM(TEMPLATE)\nRETURN\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 100\nNEXT\nRETURNF 4\n";
    let fresh_program = vm(source).program;
    let mut original = vm(source);
    let snapshot = loop {
        match original.run(5) {
            VmEvent::Yield
                if original
                    .dynamic_strings
                    .values()
                    .iter()
                    .any(|value| value == "runtime=") =>
            {
                break original.snapshot();
            }
            VmEvent::Fault { fault } => panic!("{fault:?}"),
            VmEvent::Halt { .. } => panic!("STRFORM completed before snapshot"),
            _ => {}
        }
    };
    assert!(snapshot.runtime_strings.len() > fresh_program.strings.len());
    let mut restored = Vm::restore(fresh_program, snapshot).unwrap();
    loop {
        match restored.run(100) {
            VmEvent::OutputBatch { ops } => {
                assert_eq!(ops, text_lines(&["runtime=4"]));
                break;
            }
            VmEvent::Yield => {}
            event => panic!("unexpected restored event {event:?}"),
        }
    }
}

#[test]
fn snapshot_preserves_console_colors() {
    let mut original = vm(
        "@SYSTEM_TITLE\nSETCOLOR 1, 2, 3\nSETBGCOLOR 4, 5, 6\nINPUT\nPRINTFORML {GETCOLOR()}/{GETBGCOLOR()}\nRETURN\n",
    );
    assert!(matches!(original.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected input after color changes");
    };
    let snapshot = original.snapshot();
    assert_eq!(snapshot.foreground_color, 0x01_02_03);
    assert_eq!(snapshot.background_color, 0x04_05_06);
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["66051/263430"])
        }
    );
}

#[test]
fn snapshot_preserves_single_event_tail_owner() {
    let mut original = vm(
        "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\n#SINGLE\nPRINTL first\nJUMP HELPER\n@EVENTFIRST\nPRINTL second\nRETURN\n@HELPER\nINPUT\nRETURN 1\n",
    );
    let generation = run_to_input(&mut original);
    assert!(
        original
            .call_stack
            .iter()
            .any(|frame| frame.event_dispatch && frame.event_single)
    );
    let view = serde_json::to_value(original.snapshot_view()).unwrap();
    assert!(
        view["callStack"]
            .as_array()
            .unwrap()
            .iter()
            .any(|frame| frame["eventSingle"] == serde_json::Value::Bool(true))
    );
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(restored.run(100), VmEvent::Halt { .. }));
}

#[test]
fn snapshot_restore_rebases_input_generations() {
    let mut runtime = vm("@SYSTEM_TITLE\nINPUT\nINPUT\nRETURN\n");
    let VmEvent::NeedInput {
        generation: first_generation,
        ..
    } = runtime.run(100)
    else {
        panic!("expected first input");
    };
    let snapshot = runtime.snapshot();
    runtime
        .resume_input(first_generation, Value::Int(0))
        .unwrap();
    let VmEvent::NeedInput {
        generation: abandoned_generation,
        ..
    } = runtime.run(100)
    else {
        panic!("expected second input");
    };
    let abandoned_snapshot = runtime.snapshot();

    runtime.apply_snapshot(snapshot).unwrap();
    assert_eq!(
        serde_json::to_vec(&runtime.snapshot_view()).unwrap(),
        serde_json::to_vec(&runtime.snapshot_compact()).unwrap()
    );
    let VmEvent::NeedInput {
        generation: restored_generation,
        ..
    } = runtime.restore_event().expect("restored input wait")
    else {
        panic!("expected restored input wait");
    };
    assert!(restored_generation > abandoned_generation);
    assert_eq!(
        runtime
            .snapshot()
            .waiting
            .expect("projected input wait")
            .generation,
        first_generation
    );
    assert!(matches!(
        runtime.resume_input(abandoned_generation, Value::Int(0)),
        Err(RuntimeFault { code, .. }) if code == "E_INPUT_GENERATION"
    ));
    runtime
        .resume_input(restored_generation, Value::Int(0))
        .unwrap();
    let VmEvent::NeedInput {
        generation: replayed_generation,
        ..
    } = runtime.run(100)
    else {
        panic!("expected replayed second input");
    };
    assert!(replayed_generation > abandoned_generation);
    assert_eq!(
        runtime
            .snapshot()
            .waiting
            .expect("projected second wait")
            .generation,
        first_generation + 1
    );
    let replayed_snapshot = runtime.snapshot();
    assert_eq!(replayed_snapshot, abandoned_snapshot);
    assert!(matches!(
        runtime.resume_input(abandoned_generation, Value::Int(0)),
        Err(RuntimeFault { code, .. }) if code == "E_INPUT_GENERATION"
    ));
}

#[test]
fn prepared_snapshot_does_not_mutate_active_vm() {
    let mut runtime = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let VmEvent::NeedInput { generation, .. } = runtime.run(100) else {
        panic!("expected input");
    };
    let snapshot = runtime.snapshot();
    let before = runtime.snapshot();
    let mut candidate = runtime.prepare_snapshot(snapshot).unwrap();
    assert_eq!(runtime.snapshot(), before);
    assert_eq!(candidate.snapshot(), before);
    let Some(VmEvent::NeedInput {
        generation: restored_generation,
        ..
    }) = candidate.restore_event()
    else {
        panic!("expected prepared input");
    };
    assert!(restored_generation > generation);
    assert!(candidate.resume_input(generation, Value::Int(0)).is_err());
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    candidate
        .resume_input(restored_generation, Value::Int(0))
        .unwrap();
}

#[test]
fn snapshot_restore_rebases_host_generations() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let VmEvent::HostRequest { id, .. } = runtime
        .suspend_host(HostRequest::Timer { milliseconds: 1 })
        .unwrap()
    else {
        panic!("expected host request");
    };
    let snapshot = runtime.snapshot();
    runtime.apply_snapshot(snapshot).unwrap();
    assert_eq!(
        serde_json::to_vec(&runtime.snapshot_view()).unwrap(),
        serde_json::to_vec(&runtime.snapshot_compact()).unwrap()
    );
    let VmEvent::HostRequest {
        id: restored_id, ..
    } = runtime.run(1)
    else {
        panic!("expected restored host request");
    };
    assert!(restored_id > id);
    assert_eq!(
        runtime
            .snapshot()
            .host_wait
            .expect("projected host wait")
            .id,
        id
    );
    assert!(matches!(
        runtime.resume_host(id, HostResponse::Unit),
        Err(RuntimeFault { code, .. }) if code == "E_HOST_GENERATION"
    ));
}

#[test]
fn suspend_host_rejects_invalid_contract_without_mutating_wait_state() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    runtime
        .suspend_host(HostRequest::Timer { milliseconds: 1 })
        .unwrap();
    let before = runtime.snapshot();
    let error = runtime
        .suspend_host(HostRequest::Clock)
        .expect_err("Result continuation cannot resume a clock request");
    assert_eq!(error.code, "E_HOST_STATE");
    assert_eq!(runtime.snapshot(), before);
}

#[test]
fn snapshot_restore_rejects_generation_mismatches_before_rebase() {
    let mut input = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    assert!(matches!(input.run(100), VmEvent::NeedInput { .. }));
    let mut malformed_input = input.snapshot();
    malformed_input.input_generation += 1;
    assert_eq!(
        input.apply_snapshot(malformed_input),
        Err(SnapshotError::Malformed("call or input state"))
    );

    let mut host = vm("@SYSTEM_TITLE\nRETURN\n");
    let VmEvent::HostRequest { id, request } = host
        .suspend_host(HostRequest::Timer { milliseconds: 1 })
        .unwrap()
    else {
        panic!("expected host request");
    };
    let mut malformed_host = host.snapshot();
    malformed_host.pending_event = Some(VmEvent::HostRequest {
        id: id + 1,
        request,
    });
    assert_eq!(
        host.apply_snapshot(malformed_host),
        Err(SnapshotError::Malformed("pending event"))
    );
}

#[test]
fn host_wait_round_trips_through_snapshots_and_rejects_stale_responses() {
    let source = "@SYSTEM_TITLE\nRETURN\n";
    let mut original = vm(source);
    let event = original
        .suspend_host(HostRequest::Timer { milliseconds: 1 })
        .unwrap();
    let VmEvent::HostRequest { id, .. } = event else {
        panic!("expected host request");
    };
    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(1), event);
    assert!(matches!(
        restored.resume_host(id + 1, HostResponse::Unit),
        Err(RuntimeFault { code, .. }) if code == "E_HOST_GENERATION"
    ));
    restored.resume_host(id, HostResponse::Unit).unwrap();
    let variables = restored
        .inspect()
        .into_iter()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(variables.get("RESULT"), Some(&Value::Int(1)));
    assert_eq!(
        variables.get("RESULTS"),
        Some(&Value::String(String::new()))
    );
}

#[test]
fn snapshot_rejects_host_requests_unrepresentable_by_their_continuation() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    runtime
        .suspend_host(HostRequest::Timer { milliseconds: 1 })
        .unwrap();
    let mut snapshot = runtime.snapshot();
    let wait = snapshot.host_wait.as_mut().expect("host wait");
    wait.request = HostRequest::WriteFile {
        path: "outside.sav".into(),
        data: vec![1],
    };
    snapshot.pending_event = Some(VmEvent::HostRequest {
        id: wait.id,
        request: wait.request.clone(),
    });
    assert_eq!(
        runtime.apply_snapshot(snapshot),
        Err(SnapshotError::Malformed("host request"))
    );
}

#[test]
fn snapshot_rejects_coherent_mutating_host_requests() {
    let mut runtime = vm("@SYSTEM_TITLE\nSAVETEXT \"hello\", \"test.txt\"\nRETURN\n");
    assert!(matches!(
        runtime.run(100),
        VmEvent::HostRequest {
            request: HostRequest::WriteFile { .. },
            ..
        }
    ));
    assert_eq!(
        runtime.apply_snapshot(runtime.snapshot()),
        Err(SnapshotError::Malformed("host request"))
    );
}

#[test]
fn expression_function_host_request_survives_snapshot_restore() {
    let source = "@SYSTEM_TITLE\nPRINTVL CHECK()\nRETURN\n@CHECK()\n#FUNCTION\nRETURNF EXISTFILE(\"data/game.dat\")\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::FileExists { ref path },
    } = event
    else {
        panic!("expected file existence request");
    };
    assert_eq!(path, "data/game.dat");

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "1".into() }, OutputOp::Newline,],
        }
    );
    assert!(matches!(restored.run(100), VmEvent::Halt { result: 0 }));
}

#[test]
fn line_string_expression_survives_host_snapshot_restore() {
    let source = "@SYSTEM_TITLE\nPRINTSL GETLINESTR(\"-=\")\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::LineString { pattern },
    } = &event
    else {
        panic!("expected line-string request");
    };
    assert_eq!(pattern, "-=");

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(
            *id,
            HostResponse::Text {
                value: "-=-=-=-=-=".into(),
            },
        )
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "-=-=-=-=-=".into()
                },
                OutputOp::Newline,
            ],
        }
    );
}

#[test]
fn snapshot_restores_html_layout_focus_from_project_config() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(ProjectConfig {
            focus_color: 0x123456,
            ..ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTVL HTML_STRINGLEN(\"<shape type='foo' param='1' bcolor='#123456'>\", 1)\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }).unwrap();
    let mut original = Vm::new_without_load_label(program);
    let event = original.run(100);
    assert!(matches!(
        &event,
        VmEvent::HostRequest {
            request: HostRequest::HtmlLayout {
                focus_color: 0x123456,
                ..
            },
            ..
        }
    ));
    let snapshot = original.snapshot();
    let snapshot = rmp_serde::from_slice(&rmp_serde::to_vec_named(&snapshot).unwrap()).unwrap();
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    assert_eq!(restored.run(100), event);
}

#[test]
fn html_substring_expression_survives_host_snapshot_restore() {
    let source =
        "@SYSTEM_TITLE\nPRINTSL HTML_SUBSTRING(\"<b>ABCD</b>\", 3)\nPRINTSL RESULTS:1\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request:
            HostRequest::HtmlLayout {
                operation: crate::HtmlLayoutOperation::Substring,
                ..
            },
    } = &event
    else {
        panic!("expected HTML layout request");
    };

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(
            *id,
            HostResponse::HtmlLayout {
                integer: 0,
                strings: vec!["<b>AB</b>".into(), "<b>CD</b>".into()],
            },
        )
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "<b>AB</b>".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "<b>CD</b>".into()
                },
                OutputOp::Newline,
            ],
        }
    );
}

#[test]
fn client_size_expression_survives_host_snapshot_restore() {
    let source = "@SYSTEM_TITLE\nPRINTVL CLIENTWIDTH()\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::ClientSize { dimension },
    } = &event
    else {
        panic!("expected client-size request");
    };
    assert_eq!(dimension, "width");

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(*id, HostResponse::Integer { value: 1200 })
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1200"])
        }
    );
}

#[test]
fn active_state_expression_survives_host_snapshot_restore() {
    let source = "@SYSTEM_TITLE\nPRINTVL ISACTIVE()\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::ActiveState,
    } = &event
    else {
        panic!("expected active-state request");
    };

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(*id, HostResponse::Integer { value: 1 })
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"])
        }
    );
}

#[test]
fn font_available_expression_survives_host_snapshot_restore() {
    let source = "@SYSTEM_TITLE\nPRINTVL CHKFONT(\"Brera Era Mono\")\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::FontAvailable { name },
    } = &event
    else {
        panic!("expected font-available request");
    };
    assert_eq!(name, "Brera Era Mono");

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(*id, HostResponse::Integer { value: 1 })
        .unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"])
        }
    );
}

#[test]
fn enumfiles_custom_output_survives_host_snapshot_restore() {
    let source = "#DIMS OUTPUT, 2\n@SYSTEM_TITLE\nPRINTVL ENUMFILES(\"csv\", \"*.csv\", 1, OUTPUT)\nPRINTSL OUTPUT:0\nPRINTSL OUTPUT:1\nRETURN\n";
    let mut original = vm(source);
    let event = original.run(100);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::DirectoryExists {
            path: ref requested,
        },
    } = event
    else {
        panic!("expected directory-existence request");
    };
    assert_eq!(requested, "csv");

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();
    let event = restored.run(100);
    let VmEvent::HostRequest {
        id,
        request:
            HostRequest::ListFiles {
                path: ref requested,
                recursive: true,
            },
    } = event
    else {
        panic!("expected recursive file-list request");
    };
    assert_eq!(requested, "csv");

    let mut restored_again = vm(source);
    restored_again.apply_snapshot(restored.snapshot()).unwrap();
    assert_eq!(restored_again.run(100), event);
    restored_again
        .resume_host(
            id,
            HostResponse::Paths {
                paths: vec![
                    "csv/one.csv".into(),
                    "csv/two.csv".into(),
                    "csv/three.csv".into(),
                ],
                found: true,
            },
        )
        .unwrap();
    assert_eq!(
        restored_again.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "2".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "csv\\one.csv".into(),
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "csv\\two.csv".into(),
                },
                OutputOp::Newline,
            ],
        }
    );
}

#[test]
fn game_save_documents_include_only_normal_savedata_and_characters() {
    let source = "#DIM SAVEDATA CUSTOM_SAVE, 2\n\
             #DIM CUSTOM_TEMP, 2\n\
             #DIM GLOBAL SAVEDATA CUSTOM_GLOBAL, 2\n\
             #DIM CHARADATA CUSTOM_CHAR_TEMP, 2\n\
             #DIM CHARADATA SAVEDATA CUSTOM_CHAR_SAVE, 2\n\
             @SYSTEM_TITLE\n\
             CUSTOM_SAVE:0 = 0\n\
             SAVESTR:0 = \"memo\"\n\
             CUSTOM_TEMP:0 = 0\n\
             CUSTOM_GLOBAL:0 = 0\n\
             CFLAG:0:0 = 0\n\
             PRINTV GAMEBASE_GAMECODE\n\
             PRINTV GAMEBASE_VERSION\n\
             RETURN\n";
    let project_config = ProjectConfig {
        system_save_in_binary: true,
        ..ProjectConfig::default()
    };
    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            project_config: Some(project_config),
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap(),
    );
    for (name, indices, value) in [
        ("GAMEBASE_GAMECODE", vec![], 77),
        ("GAMEBASE_VERSION", vec![], 1234),
        ("CUSTOM_SAVE", vec![1], 42),
        ("CUSTOM_TEMP", vec![1], 43),
        ("CUSTOM_GLOBAL", vec![1], 44),
        ("CFLAG", vec![0, 2], 45),
        ("CUSTOM_CHAR_TEMP", vec![0, 1], 46),
        ("CUSTOM_CHAR_SAVE", vec![0, 1], 47),
    ] {
        let variable = vm.variable_ids[name];
        vm.set_internal(variable, indices, Value::Int(value));
    }
    vm.data.character_count = 1;

    let document = vm.save_document("slot".into()).unwrap();
    assert_eq!((document.code, document.version), (77, 1234));
    assert_eq!(document.description, "slot");
    assert!(
        document
            .variables
            .iter()
            .all(|entry| entry.key != "SAVEDATA_TEXT")
    );
    assert!(
        vm.legacy_save_layout()
            .fields
            .iter()
            .all(|field| field.name != "SAVEDATA_TEXT")
    );
    assert!(
        document
            .variables
            .iter()
            .any(|entry| entry.key == "SAVESTR")
    );
    assert_eq!(document.characters.len(), 1);
    assert!(document.variables.iter().any(|entry| {
        entry.key == "CUSTOM_SAVE"
            && matches!(
                &entry.value,
                SavePayload::IntArray { values, .. } if values == &[0, 42]
            )
    }));
    assert!(
        !document
            .variables
            .iter()
            .any(|entry| matches!(entry.key.as_str(), "CUSTOM_TEMP" | "CUSTOM_GLOBAL"))
    );
    assert!(document.characters[0].iter().any(|entry| {
        entry.key == "CFLAG"
            && matches!(
                &entry.value,
                SavePayload::SparseIntArray { values, .. } if values.contains(&(2, 45))
            )
    }));
    assert!(
        document.characters[0]
            .iter()
            .any(|entry| entry.key == "CUSTOM_CHAR_SAVE")
    );
    assert_eq!(document.user_character_variables, ["CUSTOM_CHAR_SAVE"]);
    assert!(
        !document.characters[0]
            .iter()
            .any(|entry| entry.key == "CUSTOM_CHAR_TEMP")
    );

    let character = vm.character_document("character".into(), &[0]);
    assert!(
        character.characters[0]
            .iter()
            .any(|entry| entry.key == "CUSTOM_CHAR_SAVE")
    );
    assert_eq!(character.user_character_variables, ["CUSTOM_CHAR_SAVE"]);
}

#[test]
fn case_sensitive_custom_character_names_remain_user_variables_in_saves() {
    let mut project_config = ProjectConfig {
        system_save_in_binary: true,
        ..ProjectConfig::default()
    };
    project_config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(0));
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(project_config),
        sources: vec![ProgramSource {
            path: "ERB/CASE_SAVE.ERB".into(),
            text: "#DIM CHARADATA SAVEDATA cflag, 2\n@SYSTEM_TITLE\nCFLAG:0:0 = 7\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let builtin = program
        .variables
        .iter()
        .position(|name| name == "CFLAG")
        .unwrap();
    let custom = program
        .variables
        .iter()
        .position(|name| name == "cflag")
        .expect("case-sensitive custom character declaration");
    assert_ne!(builtin, custom);

    let mut vm = Vm::new(program);
    vm.data.character_count = 1;
    assert!(!vm.legacy_save_layout().ignore_case);
    vm.set_internal(builtin as u32, vec![0, 1], Value::Int(7));
    vm.set_internal(custom as u32, vec![0, 1], Value::Int(11));
    let document = vm.save_document("case-sensitive".into()).unwrap();

    assert!(
        document.characters[0]
            .iter()
            .any(|entry| entry.key == "CFLAG")
    );
    assert!(
        document.characters[0]
            .iter()
            .any(|entry| entry.key == "cflag")
    );
    assert_eq!(document.user_character_variables, ["cflag"]);
}

#[test]
fn quick_snapshot_preserves_savedata_text_runtime_state() {
    let mut vm = vm("@SYSTEM_TITLE\nSAVEDATA_TEXT = \"summary\"\nRETURN\n");
    loop {
        match vm.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("expected halt, got {event:?}"),
        }
    }
    let variable = vm.variable_ids["SAVEDATA_TEXT"];
    let snapshot = vm.snapshot();
    assert_eq!(
        snapshot.variables[variable as usize],
        Value::String("summary")
    );
    let restored = Vm::restore(vm.program.clone(), snapshot).unwrap();
    assert_eq!(restored.string_variable("SAVEDATA_TEXT"), "summary");
}

#[test]
fn save_documents_round_trip_varext_storage_classes() {
    let config = ExtendedDataConfig {
        save_maps: vec!["save-map".into()],
        global_maps: vec!["global-map".into()],
        static_maps: vec!["static-map".into()],
        save_xmls: vec!["save-xml".into()],
        global_xmls: vec!["global-xml".into()],
        static_xmls: vec!["static-xml".into()],
        save_data_tables: vec!["save-dt".into()],
        global_data_tables: vec!["global-dt".into()],
        static_data_tables: vec!["static-dt".into()],
    };
    let mut original = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config.clone());
    for name in ["save-map", "global-map", "static-map", "plain-map"] {
        original.data.string_maps.insert(
            name.into(),
            StringMap::from_iter([("key".into(), name.into())]),
        );
    }
    for name in ["save-xml", "global-xml", "static-xml", "plain-xml"] {
        original
            .data
            .xml_documents
            .insert(name.into(), format!("<value>{name}</value>"));
    }
    for name in ["save-dt", "global-dt", "static-dt", "plain-dt"] {
        let mut table = DataTable::new();
        table.add_row(&[]).unwrap();
        original.data.data_tables.insert(name.into(), table);
    }

    let save = original.save_document("slot".into()).unwrap();
    assert!(save.variables.iter().any(|entry| {
        entry.key == "save-map"
            && matches!(&entry.value, SavePayload::Map(values) if values.len() == 1)
    }));
    assert!(
        save.variables.iter().any(|entry| {
            entry.key == "save-xml" && matches!(&entry.value, SavePayload::Xml(_))
        })
    );
    assert!(save.variables.iter().any(|entry| {
        entry.key == "save-dt" && matches!(&entry.value, SavePayload::DataTable { .. })
    }));
    assert!(!save.variables.iter().any(|entry| {
        matches!(
            entry.key.as_str(),
            "global-map"
                | "static-map"
                | "plain-map"
                | "global-xml"
                | "static-xml"
                | "plain-xml"
                | "global-dt"
                | "static-dt"
                | "plain-dt"
        )
    }));

    let global = original.global_document().unwrap();
    assert!(
        global
            .variables
            .iter()
            .any(|entry| entry.key == "global-map")
    );
    assert!(
        global
            .variables
            .iter()
            .any(|entry| entry.key == "global-xml")
    );
    assert!(
        global
            .variables
            .iter()
            .any(|entry| entry.key == "global-dt")
    );
    assert!(!global.variables.iter().any(|entry| {
        matches!(
            entry.key.as_str(),
            "save-map" | "static-map" | "save-xml" | "static-xml" | "save-dt" | "static-dt"
        )
    }));

    let mut restored = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    restored.load_document(4, &save).unwrap();
    assert_eq!(
        restored.data.string_maps[&brera_core::EraString::from("save-map")]
            [&brera_core::EraString::from("key")],
        brera_core::EraString::from("save-map")
    );
    assert_eq!(
        restored.data.xml_documents[&brera_core::EraString::from("save-xml")],
        "<value>save-xml</value>"
    );
    assert_eq!(
        restored.data.data_tables[&brera_core::EraString::from("save-dt")]
            .rows
            .len(),
        1
    );
    for entry in &global.variables {
        restored.load_global_entry(entry).unwrap();
    }
    assert_eq!(
        restored.data.string_maps[&brera_core::EraString::from("global-map")]
            [&brera_core::EraString::from("key")],
        brera_core::EraString::from("global-map")
    );
    assert_eq!(
        restored.data.xml_documents[&brera_core::EraString::from("global-xml")],
        "<value>global-xml</value>"
    );
    assert_eq!(
        restored.data.data_tables[&brera_core::EraString::from("global-dt")]
            .rows
            .len(),
        1
    );
}

#[test]
fn save_document_preserves_extended_namespaces_and_exact_names() {
    let config = ExtendedDataConfig {
        save_maps: vec!["shared".into()],
        save_xmls: vec!["SHARED".into()],
        save_data_tables: vec!["Shared".into()],
        ..ExtendedDataConfig::default()
    };
    let mut vm = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    vm.data.string_maps.insert(
        "shared".into(),
        [("key".into(), "map".into())].into_iter().collect(),
    );
    vm.data
        .xml_documents
        .insert("SHARED".into(), "<value>xml</value>".into());
    let mut table = DataTable::new();
    table.add_row(&[]).unwrap();
    vm.data.data_tables.insert("Shared".into(), table);

    let document = vm.save_document(String::new()).unwrap();
    let entries = document
        .variables
        .iter()
        .filter(|entry| entry.key.eq_ignore_ascii_case("shared"))
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().any(|entry| {
        entry.key == "shared"
            && matches!(&entry.value, SavePayload::Map(values) if values[0].1 == brera_core::EraString::from("map"))
    }));
    assert!(entries.iter().any(|entry| {
        entry.key == "SHARED"
            && matches!(&entry.value, SavePayload::Xml(value) if value == "<value>xml</value>")
    }));
    assert!(entries.iter().any(|entry| {
        entry.key == "Shared" && matches!(&entry.value, SavePayload::DataTable { .. })
    }));
}

#[test]
fn load_document_rejects_invalid_registered_extended_payloads() {
    let config = ExtendedDataConfig {
        save_xmls: vec!["xml".into()],
        ..ExtendedDataConfig::default()
    };
    let mut vm = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    vm.data
        .xml_documents
        .insert("xml".into(), "<value>preserved</value>".into());
    let mut document = vm.save_document(String::new()).unwrap();
    document.variables.push(SaveEntry {
        key: "xml".into(),
        value: SavePayload::Xml("<broken".into()),
    });
    assert!(matches!(
        vm.load_document(0, &document),
        Err(SaveError::ExtendedData { key, .. }) if key == "xml"
    ));
    assert_eq!(
        vm.data.xml_documents[&brera_core::EraString::from("xml")],
        "<value>preserved</value>"
    );

    let config = ExtendedDataConfig {
        save_maps: vec!["map".into()],
        ..ExtendedDataConfig::default()
    };
    let mut vm = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    vm.data.string_maps.insert(
        "map".into(),
        [("preserved".into(), "value".into())].into_iter().collect(),
    );
    let mut document = vm.save_document(String::new()).unwrap();
    document.variables.push(SaveEntry {
        key: "map".into(),
        value: SavePayload::Xml("<value/>".into()),
    });
    assert!(matches!(
        vm.load_document(0, &document),
        Err(SaveError::ExtendedData { key, .. }) if key == "map"
    ));
    assert_eq!(
        vm.data.string_maps[&brera_core::EraString::from("map")]
            [&brera_core::EraString::from("preserved")],
        brera_core::EraString::from("value")
    );
}

#[test]
fn load_document_rejects_duplicate_map_keys_without_mutation() {
    let config = ExtendedDataConfig {
        save_maps: vec!["map".into()],
        global_maps: vec!["global-map".into()],
        ..ExtendedDataConfig::default()
    };
    let mut vm = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    vm.data.string_maps.insert(
        "map".into(),
        [("preserved".into(), "before".into())]
            .into_iter()
            .collect(),
    );
    let before = vm.data.string_maps.clone();

    for values in [
        vec![
            ("same".into(), "first".into()),
            ("same".into(), "last".into()),
        ],
        vec![
            (
                brera_core::EraString::Utf16("same".encode_utf16().collect()),
                "first".into(),
            ),
            ("same".into(), "last".into()),
        ],
        vec![
            (brera_core::EraString::from_utf16([0xd800]), "first".into()),
            (brera_core::EraString::from_utf16([0xd800]), "last".into()),
        ],
    ] {
        let document = extended_document(SaveEntry {
            key: "map".into(),
            value: SavePayload::Map(values),
        });
        assert!(matches!(
            vm.load_document(0, &document),
            Err(SaveError::ExtendedData { key, message })
                if key == "map" && message.contains("duplicate keys")
        ));
        assert_eq!(vm.data.string_maps, before);
    }

    let valid = extended_document(SaveEntry {
        key: "map".into(),
        value: SavePayload::Map(vec![
            (brera_core::EraString::from_utf16([0xd800]), "raw".into()),
            ("�".into(), "replacement".into()),
        ]),
    });
    vm.load_document(0, &valid).unwrap();
    let map = &vm.data.string_maps[&brera_core::EraString::from("map")];
    assert_eq!(map.len(), 2);
    assert_eq!(
        map[&brera_core::EraString::from_utf16([0xd800])],
        brera_core::EraString::from("raw")
    );
    assert_eq!(
        map[&brera_core::EraString::from("�")],
        brera_core::EraString::from("replacement")
    );
}

#[test]
fn load_global_entry_rejects_duplicate_map_keys() {
    let config = ExtendedDataConfig {
        global_maps: vec!["global-map".into()],
        ..ExtendedDataConfig::default()
    };
    let mut vm = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    vm.data.string_maps.insert(
        "global-map".into(),
        [("preserved".into(), "before".into())]
            .into_iter()
            .collect(),
    );
    let entry = SaveEntry {
        key: "global-map".into(),
        value: SavePayload::Map(vec![
            ("same".into(), "first".into()),
            ("same".into(), "last".into()),
        ]),
    };
    assert!(matches!(
        vm.load_global_entry(&entry),
        Err(SaveError::ExtendedData { key, message })
            if key == "global-map" && message.contains("duplicate keys")
    ));
    assert_eq!(
        vm.data.string_maps[&brera_core::EraString::from("global-map")]
            [&brera_core::EraString::from("preserved")],
        brera_core::EraString::from("before")
    );
}

#[test]
fn load_document_accepts_registered_empty_xml_dom() {
    let config = ExtendedDataConfig {
        save_xmls: vec!["xml".into()],
        ..ExtendedDataConfig::default()
    };
    let mut vm = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", config);
    let value = "<?xml version='1.0'?><!--before--><?state ready?>";
    let document = extended_document(SaveEntry {
        key: "xml".into(),
        value: SavePayload::Xml(value.into()),
    });
    vm.load_document(0, &document).unwrap();
    assert_eq!(
        vm.data.xml_documents[&brera_core::EraString::from("xml")],
        value
    );
}

#[test]
fn load_document_rejects_malformed_typed_payloads_atomically() {
    let source = "#DIM SAVEDATA STORED\n@SYSTEM_TITLE\nRETURN\n";
    let mut vm = vm(source);
    let stored = vm.variable_ids["STORED"];
    vm.set_internal(stored, Vec::new(), Value::Int(99));
    let mut document = vm.save_document(String::new()).unwrap();
    document
        .variables
        .iter_mut()
        .find(|entry| entry.key == "STORED")
        .expect("saved STORED")
        .value = SavePayload::String("wrong".into());

    assert!(matches!(
        vm.load_document(0, &document),
        Err(SaveError::InvalidEntry { key, .. }) if key == "STORED"
    ));
    assert_eq!(vm.get(stored, &[]), &Value::Int(99));
}

#[test]
fn load_document_ignores_legacy_savedata_text_metadata() {
    let mut vm = vm("#DIM SAVEDATA STORED\n@SYSTEM_TITLE\nSAVEDATA_TEXT = initial\nRETURN\n");
    vm.set_named_internal("SAVEDATA_TEXT", Value::String("live"));
    let metadata = vm.variable_ids["SAVEDATA_TEXT"] as usize;
    std::sync::Arc::make_mut(&mut vm.program).variable_layouts[metadata].save_data = true;
    let mut document = vm
        .save_document("authoritative description".into())
        .unwrap();
    assert!(
        document
            .variables
            .iter()
            .all(|entry| entry.key != "SAVEDATA_TEXT")
    );
    assert!(
        vm.legacy_save_layout()
            .fields
            .iter()
            .all(|field| field.name != "SAVEDATA_TEXT")
    );
    document.variables.push(SaveEntry {
        key: "SAVEDATA_TEXT".into(),
        value: SavePayload::String("legacy metadata".into()),
    });

    vm.load_document(3, &document).unwrap();
    assert_eq!(vm.string_variable("SAVEDATA_TEXT"), "");
    assert_eq!(
        vm.string_variable("LASTLOAD_TEXT"),
        "authoritative description"
    );
}

#[test]
fn populated_character_save_is_sorted_and_round_trips() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTV CFLAG:0:0\nRETURN\n");
    vm.data.character_count = 1;
    let variable = vm.variable_ids["CFLAG"];
    for index in (0..100).rev() {
        vm.set_internal(variable, vec![0, index], Value::Int(index + 1));
    }
    let document = vm.save_document("slot".into()).unwrap();
    let entry = document.characters[0]
        .iter()
        .find(|entry| entry.key == "CFLAG")
        .unwrap();
    let SavePayload::SparseIntArray { values, .. } = &entry.value else {
        panic!("expected sparse array")
    };
    assert_eq!(
        values,
        &(0..100)
            .map(|index| (index, i64::from(index) + 1))
            .collect::<Vec<_>>()
    );
    vm.load_document(0, &document).unwrap();
    for index in 0..100 {
        assert_eq!(
            vm.get(variable, &[0, i64::from(index)]),
            &Value::Int(i64::from(index) + 1)
        );
    }
}

#[test]
fn load_document_rejects_invalid_metadata_without_changing_state() {
    let mut vm = vm("@SYSTEM_TITLE\nSAVEDATA_TEXT = initial\nRETURN\n");
    vm.set_named_internal("SAVEDATA_TEXT", Value::String("live"));
    let before = vm.snapshot();
    for payload in [
        SavePayload::Int(42),
        SavePayload::StringArray {
            dimensions: vec![1],
            values: vec!["bad".into()],
        },
    ] {
        let mut document = vm.save_document("slot".into()).unwrap();
        document.variables.push(SaveEntry {
            key: "savedata_text".into(),
            value: payload,
        });
        assert!(matches!(
            vm.load_document(0, &document),
            Err(SaveError::InvalidEntry { .. })
        ));
        assert_eq!(vm.snapshot(), before);
    }
    let mut document = vm.save_document("slot".into()).unwrap();
    for key in ["SAVEDATA_TEXT", "savedata_text"] {
        document.variables.push(SaveEntry {
            key: key.into(),
            value: SavePayload::String("duplicate".into()),
        });
    }
    assert!(matches!(
        vm.load_document(0, &document),
        Err(SaveError::InvalidEntry { .. })
    ));
    assert_eq!(vm.snapshot(), before);
}

#[test]
fn load_document_rejects_duplicate_save_keys() {
    let mut vm = vm("#DIM SAVEDATA STORED\n@SYSTEM_TITLE\nRETURN\n");
    let mut document = vm.save_document(String::new()).unwrap();
    let entry = document
        .variables
        .iter()
        .find(|entry| entry.key == "STORED")
        .cloned()
        .expect("saved STORED");
    document.variables.push(SaveEntry {
        key: "stored".into(),
        value: entry.value,
    });

    assert!(matches!(
        vm.load_document(0, &document),
        Err(SaveError::InvalidEntry { key, .. }) if key == "stored"
    ));
}

#[test]
fn caps_hotkey_state_allocations_and_snapshots() {
    let mut runtime = vm("@SYSTEM_TITLE\nPRINTVL HOTKEY_STATE_INIT(1000001)\nRETURN\n");
    assert!(matches!(
        runtime.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_HOTKEY_SIZE"
    ));

    let original = vm("@SYSTEM_TITLE\nRETURN\n");
    let mut snapshot = original.snapshot();
    snapshot.hotkey_state = Some(vec![0; super::MAX_HOTKEY_STATE_VALUES + 1]);
    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("snapshot budget"))
    ));
}

#[test]
fn load_document_keeps_the_active_session_when_an_initializer_fails() {
    let source = "#DIM SAVEDATA STORED\n#DIM BUFFER, 4\n\
                  @SYSTEM_TITLE\n\
                  RETURN\n";
    let mut vm = vm(source);
    let stored = vm.variable_ids["STORED"];
    let buffer = vm.variable_ids["BUFFER"];
    let document = vm.save_document("slot".into()).unwrap();
    vm.set_internal(stored, Vec::new(), Value::Int(99));
    vm.set_internal(buffer, vec![2], Value::Int(42));
    assert!(vm.materialize_dense(buffer));
    let buffer_ptr = vm.data.dense_variables[buffer as usize]
        .as_ref()
        .unwrap()
        .as_ptr();
    let invalid_initializer = vm_with_extended(
        "#DIMS INITIALIZER = \"text\"\n@SYSTEM_TITLE\nRETURN\n",
        ExtendedDataConfig::default(),
    );
    let initializer = invalid_initializer.program.variable_layouts
        [invalid_initializer.variable_ids["INITIALIZER"] as usize]
        .initial_values
        .clone();
    std::sync::Arc::make_mut(&mut vm.program).variable_layouts[stored as usize].initial_values =
        initializer;

    assert!(matches!(
        vm.load_document(0, &document),
        Err(SaveError::Initialization(_))
    ));
    assert_eq!(vm.get(stored, &[]), &Value::Int(99));
    assert_eq!(vm.get(buffer, &[2]), &Value::Int(42));
    assert_eq!(
        vm.data.dense_variables[buffer as usize]
            .as_ref()
            .unwrap()
            .as_ptr(),
        buffer_ptr
    );
}

#[test]
fn failed_load_restores_animation_interval() {
    let mut vm = vm(
        "#DIM GLOBAL SWITCH\n#DIM GLOBAL ZERO\n@SYSTEM_TITLE\n#DIM ANIMATION = SETANIMETIMER(SWITCH ? 20 # 100)\n#DIM FAIL = SWITCH ? 1 / ZERO # 0\nINPUT\nINPUT\nRETURN\n",
    );
    let generation = run_to_input(&mut vm);
    assert_eq!(vm.animation_interval_ms, 100);
    vm.set_internal(vm.variable_ids["SWITCH"], Vec::new(), Value::Int(1));
    let document = crate::SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: Vec::new(),
        user_character_variables: Vec::new(),
    };
    assert!(matches!(
        vm.load_document(0, &document),
        Err(SaveError::Initialization(_))
    ));
    assert_eq!(vm.animation_interval_ms, 100);
    vm.resume_input(generation, Value::Int(0)).unwrap();
    run_to_input(&mut vm);
    assert_eq!(vm.input.waiting().unwrap().animation_interval_ms, Some(100));
}

#[test]
fn failed_load_restores_flow_input_and_hotkey_state() {
    let mut vm = vm(
        "#DIM GLOBAL SWITCH\n#DIM GLOBAL ZERO\n@SYSTEM_TITLE\n#DIM INIT = FLOWINPUT(7, 1, 1, 1) + HOTKEY_STATE_INIT(1)\n#DIM FAIL = SWITCH ? 1 / ZERO # 0\nRESULT = FLOWINPUT(9, 0, 0, 0)\nRESULT = HOTKEY_STATE(0, 99)\nINPUT\nRETURN\n",
    );
    run_to_input(&mut vm);
    vm.mutate_variables(&[("SWITCH".into(), Value::Int(1))])
        .unwrap();
    let before = vm.snapshot();
    let document = crate::SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: Vec::new(),
        user_character_variables: Vec::new(),
    };
    assert!(matches!(
        vm.load_document(0, &document),
        Err(SaveError::Initialization(_))
    ));
    let after = vm.snapshot();
    assert_eq!(after.flow_input, before.flow_input);
    assert_eq!(after.hotkey_state, before.hotkey_state);
}

#[test]
fn load_document_resets_dense_data_and_preserves_global_and_string_suffixes() {
    let mut runtime = vm(
        "#DIM BUFFER, 4\n#DIM GLOBAL GLOBALS, 4\n#DIMS TEXT, 3 = \"head\"\n@SYSTEM_TITLE\nRETURN\n",
    );
    let buffer = runtime.variable_ids["BUFFER"];
    let global = runtime.variable_ids["GLOBALS"];
    let text = runtime.variable_ids["TEXT"];
    runtime.set_internal(buffer, vec![2], Value::Int(42));
    runtime.set_internal(global, vec![2], Value::Int(77));
    runtime.set_internal(text, vec![0], Value::String("changed"));
    runtime.set_internal(text, vec![2], Value::String("tail"));
    for variable in [buffer, global, text] {
        assert!(runtime.materialize_dense(variable));
    }
    let document = crate::SaveDocument {
        legacy_text: false,
        code: 0,
        version: 0,
        description: String::new(),
        characters: Vec::new(),
        variables: Vec::new(),
        user_character_variables: Vec::new(),
    };
    runtime.load_document(0, &document).unwrap();
    assert_eq!(runtime.get(buffer, &[2]), &Value::Int(0));
    assert_eq!(runtime.get(global, &[2]), &Value::Int(77));
    assert_eq!(runtime.get(text, &[0]), &Value::String("head"));
    assert_eq!(runtime.get(text, &[2]), &Value::String("tail"));
}
#[test]
fn game_save_load_rejects_other_games_and_incompatible_versions() {
    let mut vm = vm("@SYSTEM_TITLE\n\
             PRINTV GAMEBASE_GAMECODE\n\
             PRINTV GAMEBASE_VERSION\n\
             PRINTV GAMEBASE_ALLOWVERSION\n\
             RETURN\n");
    std::sync::Arc::make_mut(&mut vm.program).gamebase_version_defined = true;
    vm.set_named_internal("GAMEBASE_GAMECODE", Value::Int(77));
    vm.set_named_internal("GAMEBASE_VERSION", Value::Int(1200));
    vm.set_named_internal("GAMEBASE_ALLOWVERSION", Value::Int(1100));
    let mut document = vm.save_document(String::new()).unwrap();
    document.code = 78;
    assert_eq!(vm.load_document(0, &document), Err(SaveError::GameCode));
    document.code = 77;
    document.version = 1099;
    assert_eq!(
        vm.load_document(0, &document),
        Err(SaveError::Version {
            saved: 1099,
            current: 1200
        })
    );
}

#[test]
fn undefined_gamebase_version_accepts_old_saves_but_checks_version_1000() {
    let mut vm =
        vm("@SYSTEM_TITLE\nPRINTV GAMEBASE_ALLOWVERSION\nPRINTV GAMEBASE_VERSION\nRETURN\n");
    vm.set_named_internal("GAMEBASE_ALLOWVERSION", Value::Int(300));
    vm.set_named_internal("GAMEBASE_VERSION", Value::Int(0));
    let mut document = vm.save_document(String::new()).unwrap();
    document.version = 200;
    assert_eq!(vm.check_save_document(&document).0, 0);
    vm.load_document(0, &document).unwrap();
    vm.set_named_internal("GAMEBASE_ALLOWVERSION", Value::Int(1100));
    document.version = 1000;
    assert_eq!(
        vm.check_save_document(&document),
        (3, "セーブデータのバーションが異なります".into())
    );
}

#[test]
fn snapshot_rejects_system_input_without_an_engine_owner_after_wire_round_trip() {
    let mut original = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    run_to_input(&mut original);
    let mut wire = serde_json::to_value(original.snapshot()).unwrap();
    wire["systemInput"] = serde_json::Value::Bool(true);
    let snapshot: crate::VmSnapshot = serde_json::from_value(wire).unwrap();

    assert!(matches!(
        Vm::restore(original.program.clone(), snapshot),
        Err(SnapshotError::Malformed("call or input state"))
    ));
}

#[test]
fn snapshot_restores_engine_owned_string_input() {
    let mut original = default_title_vm("@EVENTFIRST\nRETURN\n", 1);
    original.flow_input.string_mode = true;
    assert!(matches!(original.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { kind, .. } = original.run(100) else {
        panic!("expected title input");
    };
    assert_eq!(kind, crate::InputKind::String);

    let snapshot = original.snapshot();
    assert!(snapshot.default_title.is_some());
    let round_trip = rmp_serde::from_slice::<crate::VmSnapshot>(
        &rmp_serde::to_vec_named(&snapshot).expect("encode string input snapshot"),
    )
    .expect("decode string input snapshot");
    let restored = Vm::restore(original.program.clone(), round_trip).expect("restore string input");
    assert_eq!(
        restored.snapshot().waiting.map(|wait| wait.kind),
        Some(crate::InputKind::String)
    );
    assert_eq!(
        restored.snapshot().waiting.and_then(|wait| wait.input_site),
        Some("system:title-select".into())
    );
}

#[test]
fn dense_save_load_replaces_existing_defaults_and_array_suffix() {
    let mut runtime = vm("#DIM SAVEDATA A, 4\n@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let variable = runtime.variable_ids["A"];
    let layout = runtime.program.variable_layouts[variable as usize].clone();
    runtime
        .data
        .sparse_defaults
        .insert(variable, Vec::new(), vec![4], Value::Int(7));
    runtime.set_internal(variable, vec![0], Value::Int(11));
    runtime.load_save_array(
        variable,
        &layout,
        None,
        &[2],
        vec![Value::Int(3), Value::Int(4)],
    );
    assert_eq!(runtime.get(variable, &[0]), &Value::Int(3));
    assert_eq!(runtime.get(variable, &[1]), &Value::Int(4));
    assert_eq!(runtime.get(variable, &[2]), &Value::Int(0));
    assert_eq!(runtime.get(variable, &[3]), &Value::Int(0));
    assert!(
        !runtime
            .data
            .sparse_defaults
            .iter()
            .any(|(id, _, _, _)| id == variable)
    );
    assert_eq!(
        runtime.data.dense_dirty_indices[variable as usize].as_deref(),
        Some(&[0, 1][..])
    );
    runtime.load_save_array(
        variable,
        &layout,
        None,
        &[2],
        vec![Value::Int(0), Value::Int(0)],
    );
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    assert_eq!(runtime.get(variable, &[0]), &Value::Int(0));
    assert_eq!(runtime.get(variable, &[3]), &Value::Int(0));
}

#[test]
fn snapshot_view_rejects_unrestorable_dense_recursive_state() {
    let source = |depth| {
        format!(
            "@SYSTEM_TITLE\nCALL F,{depth}\nRETURN\n@F(ARG)\n#DIM DYNAMIC A,1000000\n#DIM DYNAMIC I\nFOR I,0,256\nA:I=1\nNEXT\nIF ARG>0\nCALL F,ARG-1\nELSE\nINPUT\nENDIF\nRETURN\n"
        )
    };
    for depth in [0, 1] {
        let mut runtime = vm(&source(depth));
        loop {
            match runtime.run(100_000) {
                VmEvent::NeedInput { .. } => break,
                VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                event => panic!("expected input, got {event:?}"),
            }
        }
        let result = serde_json::to_writer(std::io::sink(), &runtime.snapshot_view());
        if depth == 0 {
            result.unwrap();
        } else {
            assert!(result.unwrap_err().to_string().contains("snapshot budget"));
        }
    }
}

#[test]
fn snapshot_view_checks_restore_frame_and_output_budgets() {
    let mut runtime = vm("@SYSTEM_TITLE\nCALL F\nRETURN\n@F\nINPUT\nRETURN\n");
    run_to_input(&mut runtime);
    let frame = runtime.call_stack.last().unwrap().clone();
    runtime
        .call_stack
        .resize(super::persistence::MAX_SNAPSHOT_CALL_STACK, frame.clone());
    serde_json::to_writer(std::io::sink(), &runtime.snapshot_view()).unwrap();
    runtime.call_stack.push(frame);
    assert!(
        serde_json::to_writer(std::io::sink(), &runtime.snapshot_view())
            .unwrap_err()
            .to_string()
            .contains("snapshot budget")
    );

    runtime.call_stack.truncate(1);
    runtime.output.clear_button_generation();
    runtime.output.push(OutputOp::Text {
        text: "x"
            .repeat(super::persistence::MAX_SNAPSHOT_OUTPUT_TEXT_BYTES)
            .into(),
    });
    runtime.output.take();
    serde_json::to_writer(std::io::sink(), &runtime.snapshot_view()).unwrap();
    runtime.output.push(OutputOp::Text { text: "x".into() });
    runtime.output.take();
    assert!(
        serde_json::to_writer(std::io::sink(), &runtime.snapshot_view())
            .unwrap_err()
            .to_string()
            .contains("snapshot budget")
    );
}

#[test]
fn snapshot_view_checks_retained_runtime_strings() {
    let mut runtime = vm("@SYSTEM_TITLE\nPRINTVL GETTIME()\nINPUT\nRETURN\n");
    let id = loop {
        match runtime.run(100) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
                ..
            } => break id,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected clock request, got {event:?}"),
        }
    };
    assert!(!runtime.pending_expressions.is_empty());
    let large = "x".repeat(super::persistence::MAX_SNAPSHOT_RUNTIME_STRING_BYTES + 1);
    runtime.dynamic_strings.intern(&large);
    drop(large);
    assert!(
        serde_json::to_writer(std::io::sink(), &runtime.snapshot_view())
            .unwrap_err()
            .to_string()
            .contains("snapshot budget")
    );

    runtime
        .resume_host(
            id,
            HostResponse::Clock {
                packed: 20300102030405,
                text: "2030/01/02 03:04:05".into(),
                milliseconds: 0,
            },
        )
        .unwrap();
    run_to_input(&mut runtime);
    assert!(runtime.pending_expressions.is_empty());
    serde_json::to_writer(std::io::sink(), &runtime.snapshot_view()).unwrap();
}

#[test]
fn snapshot_view_preserves_data_table_select_history() {
    use crate::data_table::{DataKind, DataValue};
    let mut table = DataTable::new();
    table.add_column("x".into(), DataKind::Int64, true);
    table.add_column("y".into(), DataKind::Int64, true);
    for (id, x, y) in [(4, 20, 2), (1, 30, 1), (3, 10, 2), (2, 20, 1)] {
        table
            .add_row_nullable_at(
                id,
                &[
                    ("x".into(), Some(DataValue::Int(x))),
                    ("y".into(), Some(DataValue::Int(y))),
                ],
            )
            .unwrap();
    }
    let fresh = table.clone();
    assert_eq!(
        fresh.select_ids(Some("x > 0 AND y > 0"), None).unwrap(),
        vec![3, 2, 4, 1]
    );
    assert_eq!(table.select_ids(Some("x = 20"), None).unwrap(), vec![4, 2]);

    let mut runtime = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    runtime.replace_data_table("db".into(), table);
    run_to_input(&mut runtime);
    let encoded = rmp_serde::to_vec_named(&runtime.snapshot_view()).unwrap();
    let snapshot = rmp_serde::from_slice(&encoded).unwrap();
    let restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    assert_eq!(
        restored
            .data
            .data_tables
            .get(&brera_core::EraString::from("db"))
            .unwrap()
            .select_ids(Some("x > 0 AND y > 0"), None)
            .unwrap(),
        vec![3, 4, 2, 1]
    );
}

#[test]
fn slot_load_uses_current_extended_storage_registration() {
    let previous = ExtendedDataConfig {
        save_maps: vec!["progress".into(), "dual".into()],
        save_xmls: vec!["doc".into()],
        save_data_tables: vec!["table".into()],
        ..ExtendedDataConfig::default()
    };
    let mut old = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", previous);
    for key in ["progress", "dual"] {
        old.data.string_maps.insert(
            key.into(),
            [("marker".into(), "old".into())].into_iter().collect(),
        );
    }
    old.data.xml_documents.insert("doc".into(), "<old/>".into());
    let mut table = DataTable::new();
    table.add_row(&[]).unwrap();
    old.data.data_tables.insert("table".into(), table);
    let slot = old.save_document(String::new()).unwrap();

    let current = ExtendedDataConfig {
        save_maps: vec!["dual".into()],
        global_maps: vec!["progress".into(), "dual".into()],
        global_xmls: vec!["doc".into()],
        global_data_tables: vec!["table".into()],
        ..ExtendedDataConfig::default()
    };
    let mut vm = vm_with_extended("@SYSTEM_TITLE\nRETURN\n", current);
    for key in ["progress", "dual"] {
        vm.data.string_maps.insert(
            key.into(),
            [("marker".into(), "new".into())].into_iter().collect(),
        );
    }
    vm.data.xml_documents.insert("doc".into(), "<new/>".into());
    vm.data.data_tables.insert("table".into(), DataTable::new());
    vm.load_document(0, &slot).unwrap();
    assert_eq!(
        vm.data.string_maps[&brera_core::EraString::from("progress")]
            [&brera_core::EraString::from("marker")],
        brera_core::EraString::from("new")
    );
    assert_eq!(
        vm.data.string_maps[&brera_core::EraString::from("dual")]
            [&brera_core::EraString::from("marker")],
        brera_core::EraString::from("old")
    );
    assert_eq!(
        vm.data.xml_documents[&brera_core::EraString::from("doc")],
        "<new/>"
    );
    assert_eq!(
        vm.data.data_tables[&brera_core::EraString::from("table")]
            .rows
            .len(),
        0
    );
}

#[test]
fn global_load_ignores_variable_without_savedata() {
    let mut old = vm("#DIM GLOBAL SAVEDATA PROGRESS, 1\n@SYSTEM_TITLE\nRETURN\n");
    let variable = old.variable_ids["PROGRESS"];
    old.set_internal(variable, vec![0], Value::Int(42));
    let global = old.global_document().unwrap();

    let mut current = vm("#DIM GLOBAL PROGRESS, 1\n@SYSTEM_TITLE\nRETURN\n");
    let variable = current.variable_ids["PROGRESS"];
    current.set_internal(variable, vec![0], Value::Int(7));
    current.validate_global_entries(&global.variables).unwrap();
    for entry in &global.variables {
        current.load_global_entry(entry).unwrap();
    }
    assert_eq!(current.get(variable, &[0]), &Value::Int(7));
}
