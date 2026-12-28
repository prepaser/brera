use super::*;

fn load_frame_fixture(runtime: &mut Vm, variables: Vec<SaveEntry>) {
    runtime
        .load_document(
            0,
            &crate::SaveDocument {
                legacy_text: false,
                code: 0,
                version: 0,
                description: String::new(),
                characters: Vec::new(),
                variables,
                user_character_variables: Vec::new(),
            },
        )
        .unwrap();
}

fn frame_output(runtime: &mut Vm) -> String {
    let mut output = String::new();
    for _ in 0..20 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => return output,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("fixture did not halt");
}

fn program_with_frame_initializers() -> std::sync::Arc<brera_core::Program> {
    let mut program = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n").program;
    let program_mut = std::sync::Arc::make_mut(&mut program);
    for (name, value) in [("ARG", 3), ("LOCAL", 7)] {
        let variable = program_mut
            .variables
            .iter()
            .position(|candidate| candidate == name)
            .expect("frame global variable") as usize;
        program_mut.variable_layouts[variable].initial_values =
            vec![smallvec::smallvec![brera_core::ExprOp::Int(value)]];
    }
    program
}

#[test]
fn returning_from_an_array_local_clears_array_search_cache() {
    let mut runtime = vm(
        "#DIM COUNT\n@SYSTEM_TITLE\nCALL CHECK\nCALL CHECK\nRETURN\n@CHECK\nVARI CACHE, 3\nIF COUNT == 0\nCACHE = 4, 1, 2\nELSE\nCACHE = 1, 4, 2\nENDIF\nCOUNT++\nPRINTVL FINDELEMENT(CACHE, 4, 0, 3)\nRETURN\n",
    );
    let mut output = Vec::new();
    for _ in 0..100 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.push(output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output.join("\n"), "0\n1");
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("fixture did not halt");
}

#[test]
fn tail_event_single_survives_multiple_jumps() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\n#SINGLE\nPRINTL first\nJUMP HELPER\n@EVENTFIRST\nPRINTL second\nRETURN\n@HELPER\nPRINTL helper\nJUMP HELPER2\n@HELPER2\nPRINTL helper2\nRETURN 1\n",
    );
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["first", "helper", "helper2"]),
        }
    );
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
}

#[test]
fn single_marker_resets_for_the_next_event_handler() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\n#SINGLE\nPRINTL single\nRETURN 0\n@EVENTFIRST\nPRINTL normal\nRETURN 1\n@EVENTFIRST\n#LATER\nPRINTL later\nRETURN\n",
    );
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["single", "normal", "later"]),
        }
    );
}

#[test]
fn restored_dynamic_frame_arrays_reset_without_dirty_indices() {
    let mut original = vm(
        "#DIM COUNT\n@SYSTEM_TITLE\nBEGIN FIRST\nRETURN\n@EVENTFIRST\n#DIM DYNAMIC TEMP, 2\nPRINTVL TEMP:1\nTEMP:1 = 7\nCOUNT++\nIF COUNT == 1\nINPUT\nBEGIN FIRST\nENDIF\nRETURN\n",
    );
    let _ = run_to_input(&mut original);
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    let generation = match restored.restore_event() {
        Some(VmEvent::NeedInput { generation, .. }) => generation,
        event => panic!("expected restored input, got {event:?}"),
    };
    restored.resume_input(generation, Value::Int(0)).unwrap();
    let mut output = String::new();
    for _ in 0..10 {
        match restored.run(1_000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Halt { .. } => break,
            VmEvent::Yield => {}
            event => panic!("unexpected restored event: {event:?}"),
        }
    }
    assert_eq!(output, "0");
}

#[test]
fn cached_dense_frame_lengths_survive_snapshot_restore() {
    let runtime = vm("@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK\nVARI CACHE, 4\nRETURN\n");
    let variable = runtime
        .program
        .variables
        .iter()
        .position(|name| name.ends_with("_CACHE"))
        .expect("dynamic CACHE variable");
    assert_eq!(runtime.data.frame_dense_lengths[variable], Some(4));
    let restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert_eq!(restored.data.frame_dense_lengths[variable], Some(4));
}

#[test]
fn cached_frame_initializers_preserve_function_order() {
    let runtime = Vm::new(program_with_frame_initializers());
    let names = runtime
        .frame_global_initializers
        .iter()
        .map(|&variable| runtime.program.variables[variable as usize].as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["ARG", "LOCAL"]);
}

#[test]
fn cached_frame_initializers_survive_snapshot_restore() {
    let runtime = Vm::new(program_with_frame_initializers());
    let snapshot = runtime.snapshot();
    let restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    assert_eq!(
        restored.frame_global_initializers,
        runtime.frame_global_initializers
    );
}

#[test]
fn cached_frame_initializer_suspension_survives_restore() {
    let mut program = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n@WORK\nVARI CACHE, 4\nRETURN\n").program;
    let plain = Vm::new(program.clone());
    let function = plain.function_ids["WORK"];
    let title = plain.function_ids["SYSTEM_TITLE"];
    assert!(!plain.frame_has_suspending_initializer(function));

    let local = program
        .variables
        .iter()
        .position(|name| name.ends_with("_CACHE"))
        .unwrap();
    std::sync::Arc::make_mut(&mut program).variable_layouts[local].initial_values =
        vec![smallvec::smallvec![brera_core::ExprOp::Builtin(Box::new(
            brera_core::BuiltinExpr {
                builtin: brera_core::builtin_id::GETTIME,
                arguments: vec![],
            }
        ))]];
    let runtime = Vm::new(program);
    assert!(runtime.frame_has_suspending_initializer(function));
    assert!(!runtime.frame_has_suspending_initializer(title));
    assert!(!runtime.frame_has_suspending_initializer(u32::MAX));
    let restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert!(restored.frame_has_suspending_initializer(function));
    assert!(!restored.frame_has_suspending_initializer(title));
    assert!(!restored.frame_has_suspending_initializer(u32::MAX));
}

#[test]
fn cached_frame_initializers_use_hot_reloaded_layouts() {
    let mut runtime = Vm::new(program_with_frame_initializers());
    run_to_input(&mut runtime);
    let candidate = Vm::new(program_with_frame_initializers());
    let expected = candidate.frame_global_initializers.clone();
    runtime.hot_reload(candidate.program).unwrap();
    assert_eq!(runtime.frame_global_initializers, expected);
}

#[test]
fn eligible_dense_arrays_materialize_only_for_nondefault_writes() {
    let mut runtime = vm("#DIM VALUES, 4\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    assert_eq!(runtime.data.frame_dense_lengths[variable as usize], Some(4));
    assert!(runtime.data.dense_variables[variable as usize].is_none());

    runtime.set_internal(variable, vec![1], Value::Int(0));
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    runtime.set_internal(variable, vec![2], Value::Int(7));
    assert_eq!(
        runtime.data.dense_variables[variable as usize]
            .as_ref()
            .map(|values| values[2].clone()),
        Some(Value::Int(7))
    );
}

#[test]
fn dense_materialization_migrates_existing_sparse_values() {
    let mut runtime = vm("#DIM VALUES, 4\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime
        .data
        .indexed_variables
        .insert(variable, vec![1], Value::Int(11));
    runtime.data.sparse_variable_ids.insert(variable);
    runtime.set_internal(variable, vec![2], Value::Int(22));
    assert!(runtime.data.indexed_variables.variable(variable).is_none());
    assert_eq!(runtime.get(variable, &[1]), &Value::Int(11));
    assert_eq!(runtime.get(variable, &[2]), &Value::Int(22));
}

#[test]
fn lazy_dense_save_keeps_the_dense_payload_shape() {
    let mut runtime = vm("#DIM SAVEDATA VALUES, 4\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    let initial = runtime.save_document("lazy".into()).unwrap();
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    let initial_entry = initial
        .variables
        .iter()
        .find(|entry| entry.key == "VALUES")
        .expect("initial saved VALUES");
    assert!(matches!(
        &initial_entry.value,
        SavePayload::IntArray { values, .. } if values == &[0, 0, 0, 0]
    ));
    runtime.set_internal(variable, vec![2], Value::Int(7));
    let document = runtime.save_document("lazy".into()).unwrap();
    let entry = document
        .variables
        .iter()
        .find(|entry| entry.key == "VALUES")
        .expect("saved VALUES");
    assert!(matches!(
        &entry.value,
        SavePayload::IntArray { values, .. } if values == &[0, 0, 7, 0]
    ));
}

#[test]
fn lazy_dense_save_restore_keeps_integer_and_string_arrays_unmaterialized() {
    let source = "#DIM SAVEDATA NUMBERS, 4\n#DIMS SAVEDATA TEXT, 3\n@SYSTEM_TITLE\nRETURN\n";
    let runtime = vm(source);
    let numbers = runtime.variable_ids["NUMBERS"] as usize;
    let text = runtime.variable_ids["TEXT"] as usize;
    assert!(runtime.data.dense_variables[numbers].is_none());
    assert!(runtime.data.dense_variables[text].is_none());
    let document = runtime.save_document("lazy".into()).unwrap();
    let mut restored = vm(source);
    restored.load_document(0, &document).unwrap();
    assert!(restored.data.dense_variables[numbers].is_none());
    assert!(restored.data.dense_variables[text].is_none());
    assert_eq!(restored.get(numbers as u32, &[2]), &Value::Int(0));
    assert_eq!(restored.get(text as u32, &[1]), &Value::String(""));
}

#[test]
fn zero_sized_lazy_dense_arrays_save_and_snapshot_round_trip() {
    let mut program =
        vm("#DIM SAVEDATA NUMBERS, 1\n#DIMS SAVEDATA TEXT, 1\n@SYSTEM_TITLE\nRETURN\n").program;
    let program_mut = std::sync::Arc::make_mut(&mut program);
    for name in ["NUMBERS", "TEXT"] {
        let variable = program_mut
            .variables
            .iter()
            .position(|candidate| candidate == name)
            .expect("zero-sized array");
        program_mut.variable_layouts[variable].dimensions = vec![0];
    }
    let source = program.clone();
    let runtime = Vm::new(source.clone());
    let numbers = runtime.variable_ids["NUMBERS"] as usize;
    let text = runtime.variable_ids["TEXT"] as usize;
    assert!(runtime.data.dense_variables[numbers].is_none());
    assert!(runtime.data.dense_variables[text].is_none());
    let document = runtime.save_document("empty".into()).unwrap();
    assert!(matches!(
        document
            .variables
            .iter()
            .find(|entry| entry.key == "NUMBERS")
            .map(|entry| &entry.value),
        Some(SavePayload::IntArray { dimensions, values })
            if dimensions == &[0] && values.is_empty()
    ));
    assert!(matches!(
        document
            .variables
            .iter()
            .find(|entry| entry.key == "TEXT")
            .map(|entry| &entry.value),
        Some(SavePayload::StringArray { dimensions, values })
            if dimensions == &[0] && values.is_empty()
    ));
    let mut loaded = Vm::new(source.clone());
    loaded.load_document(0, &document).unwrap();
    assert!(loaded.data.dense_variables[numbers].is_none());
    assert!(loaded.data.dense_variables[text].is_none());
    assert_eq!(loaded.get(numbers as u32, &[]), &Value::Int(0));
    assert_eq!(loaded.get(text as u32, &[]), &Value::String(""));
    let restored = Vm::restore(source, runtime.snapshot()).unwrap();
    assert!(restored.data.dense_variables[numbers].is_none());
    assert!(restored.data.dense_variables[text].is_none());
    assert_eq!(restored.get(numbers as u32, &[]), &Value::Int(0));
    assert_eq!(restored.get(text as u32, &[]), &Value::String(""));
}

#[test]
fn lazy_dense_materialization_uses_the_scalar_default() {
    let mut runtime = vm("#DIM SAVEDATA VALUES, 4\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime.data.variables[variable as usize] = Value::Int(7);
    let initial = runtime.save_document("default".into()).unwrap();
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    assert!(matches!(
        initial
            .variables
            .iter()
            .find(|entry| entry.key == "VALUES")
            .map(|entry| &entry.value),
        Some(SavePayload::IntArray { values, .. }) if values == &[7, 7, 7, 7]
    ));
    runtime.set_internal(variable, vec![2], Value::Int(9));
    assert_eq!(runtime.get(variable, &[0]), &Value::Int(7));
    assert_eq!(runtime.get(variable, &[2]), &Value::Int(9));
    runtime
        .varset(
            variable,
            Vec::new(),
            Value::Int(0),
            Some(0),
            Some(4),
            Span::default(),
        )
        .unwrap();
    for index in 0..4 {
        assert_eq!(runtime.get(variable, &[index]), &Value::Int(0));
    }
}

#[test]
fn snapshot_accepts_current_dense_with_saved_sparse_frame() {
    let mut runtime = vm("#DIM LOCAL, 4\n@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK\nINPUT\nRETURN\n");
    let VmEvent::NeedInput { .. } = runtime.run(100) else {
        panic!("expected frame input");
    };
    let variable = runtime
        .program
        .variables
        .iter()
        .position(|name| name == "LOCAL")
        .expect("frame array");
    let mut malformed = runtime.snapshot();
    let state = malformed
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
        .find(|state| state.variable as usize == variable)
        .unwrap();
    state.dense = Some(vec![Value::Int(0); 4]);
    state.dense_dirty = Some(vec![false; 4]);
    state.dense_dirty_indices = Some(Vec::new());
    assert!(matches!(
        Vm::restore(runtime.program.clone(), malformed),
        Err(SnapshotError::Malformed("call frame dense variable"))
    ));

    runtime.set_internal(variable as u32, vec![0], Value::Int(7));
    let restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert_eq!(restored.get(variable as u32, &[0]), &Value::Int(7));
}

#[test]
fn nonlayout_dense_defaults_are_cleared_on_frame_reset_and_spare_reuse() {
    for restore in [false, true] {
        let mut runtime = vm("#DIM LOCAL, 4\n@SYSTEM_TITLE\nRETURN\n");
        let variable = runtime.variable_ids["LOCAL"];
        let state = runtime.save_frame_state(None).unwrap();
        runtime.data.variables[variable as usize] = Value::Int(7);
        runtime.set_internal(variable, vec![2], Value::Int(9));
        assert_eq!(runtime.get(variable, &[0]), &Value::Int(7));
        if restore {
            runtime.restore_frame_state(state);
            runtime.set_internal(variable, vec![2], Value::Int(5));
        } else {
            runtime.reset_frame_variables(None).unwrap();
        }
        for index in [0, 1, 3] {
            assert_eq!(runtime.get(variable, &[index]), &Value::Int(0));
        }
        assert_eq!(
            runtime.get(variable, &[2]),
            &Value::Int(if restore { 5 } else { 0 })
        );
    }
}

#[test]
fn recursive_dynamic_arrays_restore_sparse_defaults_after_copy() {
    for string in [false, true] {
        for parent_mode in 0..3 {
            for restore in [false, true] {
                let kind = if string { "DIMS" } else { "DIM" };
                let print = if string {
                    "%B:10%>/<%B:200%"
                } else {
                    "{B:10}>/<{B:200}"
                };
                let parent = if parent_mode != 0 {
                    "ARRAYCOPY \"PARENT_VALUES\", \"B\"\n"
                } else {
                    ""
                };
                let source = format!(
                    "#{kind} SAVEDATA CHILD_VALUES, 65536\n#{kind} SAVEDATA PARENT_VALUES, 65536\n@SYSTEM_TITLE\nINPUT\nCALL F, 2\nRETURN\n@F(ARG)\n#{kind} DYNAMIC B, 65536\nIF ARG == 2\n{parent}CALL F, 1\nELSE\nARRAYCOPY \"CHILD_VALUES\", \"B\"\nINPUT\nENDIF\nPRINTFORML <{print}>\nRETURN\n"
                );
                let mut runtime = vm(&source);
                let generation = run_to_input(&mut runtime);
                let value = |value: i64, partial: bool| {
                    if string {
                        SavePayload::SparseStringArray {
                            dimensions: vec![65536],
                            default: if partial {
                                "".into()
                            } else {
                                value.to_string().into()
                            },
                            default_ranges: if partial {
                                vec![crate::SparseStringDefaultRange {
                                    dimensions: vec![100],
                                    value: value.to_string().into(),
                                }]
                            } else {
                                Vec::new()
                            },
                            values: Vec::new(),
                        }
                    } else {
                        SavePayload::SparseIntArray {
                            dimensions: vec![65536],
                            default: if partial { 0 } else { value },
                            default_ranges: if partial {
                                vec![crate::SparseIntDefaultRange {
                                    dimensions: vec![100],
                                    value,
                                }]
                            } else {
                                Vec::new()
                            },
                            values: Vec::new(),
                        }
                    }
                };
                load_frame_fixture(
                    &mut runtime,
                    vec![
                        SaveEntry {
                            key: "CHILD_VALUES".into(),
                            value: value(7, false),
                        },
                        SaveEntry {
                            key: "PARENT_VALUES".into(),
                            value: value(3, parent_mode == 2),
                        },
                    ],
                );
                runtime.resume_input(generation, Value::Int(0)).unwrap();
                let generation = run_to_input(&mut runtime);
                if restore {
                    runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
                }
                runtime.resume_input(generation, Value::Int(0)).unwrap();
                let output = frame_output(&mut runtime);
                let empty = if string { "" } else { "0" };
                let first = if parent_mode == 0 { empty } else { "3" };
                let second = if parent_mode == 1 { "3" } else { empty };
                assert_eq!(
                    output,
                    format!("<7>/<7>\n<{first}>/<{second}>"),
                    "string={string} parent_mode={parent_mode} restore={restore}"
                );
            }
        }
    }
}

#[test]
fn recursive_tail_reference_preserves_sparse_defaults_and_writes() {
    for restore in [false, true] {
        let mut runtime = vm(
            "#DIM ROOT, 65536\n#DIM SAVEDATA SEED, 65536\n@SYSTEM_TITLE\nINPUT\nCALL WALK, 2, ROOT\nPRINTVL ROOT:10\nRETURN\n@WALK(ARG, DATA)\n#DIM REF DATA\n#DIM DYNAMIC BUFFER, 65536\nIF ARG == 2\nARRAYCOPY \"SEED\", \"BUFFER\"\nCALL WALK, 1, BUFFER\nPRINTFORML {BUFFER:10}/{BUFFER:200}/{BUFFER:20}/{BUFFER:300}\nELSE\nJUMP EDIT, DATA, DATA\nENDIF\nRETURN\n@EDIT(LEFT, RIGHT)\n#DIM REF LEFT\n#DIM REF RIGHT\nINPUT\nLEFT:10 = 90\nRIGHT:200 = 91\nRETURN\n",
        );
        let generation = run_to_input(&mut runtime);
        load_frame_fixture(
            &mut runtime,
            vec![SaveEntry {
                key: "SEED".into(),
                value: SavePayload::SparseIntArray {
                    dimensions: vec![65536],
                    default: 3,
                    default_ranges: vec![crate::SparseIntDefaultRange {
                        dimensions: vec![100],
                        value: 7,
                    }],
                    values: Vec::new(),
                },
            }],
        );
        runtime.resume_input(generation, Value::Int(0)).unwrap();
        let generation = run_to_input(&mut runtime);
        if restore {
            runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
        }
        runtime.resume_input(generation, Value::Int(0)).unwrap();
        assert_eq!(
            frame_output(&mut runtime),
            "90/91/7/3\n0",
            "restore={restore}"
        );
    }
}

#[test]
fn repeated_frame_dense_roundtrips_reuse_spare_allocations() {
    let mut runtime =
        vm("#DIM LOCAL, 4\n@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK\nVARI CACHE, 4\nRETURN\n");
    let variable = runtime
        .program
        .variables
        .iter()
        .position(|name| name.ends_with("_CACHE"))
        .expect("frame array") as u32;
    let function = runtime.function_ids["WORK"];
    let local = runtime.variable_ids["LOCAL"];
    runtime.reset_frame_variables(Some(function)).unwrap();
    runtime.set_internal(variable, vec![0], Value::Int(7));
    runtime.set_internal(local, vec![1], Value::Int(9));
    let state = runtime.save_frame_state(Some(function)).unwrap();
    runtime.restore_frame_state(state);
    let spares =
        [variable, local].map(|id| runtime.frame_dense_spares.get(&id).unwrap().0.as_ptr());
    let state = runtime.save_frame_state(Some(function)).unwrap();
    runtime.restore_frame_state(state);
    assert_eq!(
        [variable, local].map(|id| runtime.frame_dense_spares.get(&id).unwrap().0.as_ptr()),
        spares
    );
    assert_eq!(runtime.get(variable, &[0]), &Value::Int(7));
    assert_eq!(runtime.get(local, &[1]), &Value::Int(9));
}

#[test]
fn lazy_dense_invalid_unchecked_writes_are_ignored() {
    let mut runtime = vm("#DIM VALUES, 4\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime.set_internal(variable, vec![99], Value::Int(7));
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    assert!(runtime.data.indexed_variables.variable(variable).is_none());
    assert_eq!(runtime.get(variable, &[0]), &Value::Int(0));
}

#[test]
fn large_eligible_arrays_stay_sparse_until_the_nondefault_threshold() {
    let mut runtime = vm("#DIM VALUES, 65536\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    for index in 0..255 {
        runtime.set_internal(variable, vec![index], Value::Int(index + 1));
    }
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    assert_eq!(
        runtime
            .data
            .indexed_variables
            .variable(variable)
            .map(|entries| entries.len()),
        Some(255)
    );

    runtime.set_internal(variable, vec![255], Value::Int(256));
    let dense = runtime.data.dense_variables[variable as usize]
        .as_ref()
        .expect("threshold write materializes dense storage");
    assert_eq!(dense.len(), 65_536);
    assert_eq!(dense[0], Value::Int(1));
    assert_eq!(dense[255], Value::Int(256));
    assert_eq!(
        runtime.data.dense_dirty_indices[variable as usize]
            .as_ref()
            .map(Vec::len),
        Some(256)
    );
}

#[test]
fn large_sparse_default_writes_remove_cells_without_materializing() {
    let mut runtime = vm("#DIM VALUES, 65536\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime.set_internal(variable, vec![1], Value::Int(7));
    runtime.set_internal(variable, vec![1], Value::Int(0));
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    assert!(runtime.data.indexed_variables.variable(variable).is_none());
}

#[test]
fn repeated_large_nondefault_writes_promote_an_existing_sparse_cell() {
    let mut runtime = vm("#DIM VALUES, 65536\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime.set_internal(variable, vec![1], Value::Int(7));
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    runtime.set_internal(variable, vec![1], Value::Int(8));
    assert!(runtime.data.dense_variables[variable as usize].is_some());
    assert_eq!(runtime.get(variable, &[1]), &Value::Int(8));
}

#[test]
fn omitted_large_array_indices_share_the_explicit_zero_cell() {
    let mut runtime = vm("#DIM VALUES, 256, 256\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime.set_internal(variable, Vec::new(), Value::Int(7));
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    runtime.set_internal(variable, vec![0, 0], Value::Int(8));
    assert!(runtime.data.dense_variables[variable as usize].is_some());
    assert_eq!(runtime.get(variable, &[0, 0]), &Value::Int(8));
}

#[test]
fn snapshot_restore_preserves_large_sparse_promotion_behavior() {
    let mut runtime = vm("#DIM VALUES, 65536\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime.set_internal(variable, vec![7], Value::Int(1));
    let mut restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert!(restored.data.dense_variables[variable as usize].is_none());
    restored.set_internal(variable, vec![7], Value::Int(2));
    assert!(restored.data.dense_variables[variable as usize].is_some());
    assert_eq!(restored.get(variable, &[7]), &Value::Int(2));
}

#[test]
fn lazy_array_snapshot_and_promotion_order_survive_restore() {
    let mut runtime =
        vm("#DIM LOCAL, 65536\n@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK\nINPUT\nRETURN\n");
    run_to_input(&mut runtime);
    let variable = runtime.variable_ids["LOCAL"];
    for index in (0..128).rev() {
        runtime.set_internal(variable, vec![index], Value::Int(index + 1));
    }
    let snapshot = runtime.snapshot();
    let indices = snapshot
        .indexed_variables
        .iter()
        .filter(|entry| entry.variable == variable)
        .map(|entry| entry.indices[0])
        .collect::<Vec<_>>();
    assert_eq!(indices, (0..128).collect::<Vec<_>>());
    let mut restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    for vm in [&mut runtime, &mut restored] {
        vm.set_internal(variable, vec![3], Value::Int(999));
        assert_eq!(
            vm.data.dense_dirty_indices[variable as usize]
                .as_ref()
                .unwrap(),
            &(0..128).collect::<Vec<_>>()
        );
    }
    let function = runtime.function_ids["WORK"];
    let original_state = runtime.save_frame_state(Some(function)).unwrap();
    let restored_state = restored.save_frame_state(Some(function)).unwrap();
    assert_eq!(
        serde_json::to_value(original_state).unwrap(),
        serde_json::to_value(restored_state).unwrap()
    );
}

#[test]
fn lazy_saved_frame_cells_have_stable_snapshot_order() {
    let mut runtime = vm(
        "#DIM ARG, 65536\n@SYSTEM_TITLE\nARG:5 = 6\nARG:1 = 2\nARG:9 = 10\nCALL WORK\nRETURN\n@WORK\nINPUT\nRETURN\n",
    );
    run_to_input(&mut runtime);
    let variable = runtime.variable_ids["ARG"];
    let snapshot = runtime.snapshot();
    let state = snapshot
        .call_stack
        .iter()
        .flat_map(|frame| &frame.frame_state)
        .rfind(|state| state.variable == variable)
        .unwrap();
    assert!(state.dense.is_none());
    assert_eq!(
        state
            .sparse
            .iter()
            .map(|(indices, _)| indices[0])
            .collect::<Vec<_>>(),
        [1, 5, 9]
    );
}

#[test]
fn large_scalar_default_mismatch_materializes_explicit_layout_default_writes() {
    let mut runtime = vm("#DIM VALUES, 65536\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime.data.variables[variable as usize] = Value::Int(7);
    runtime.set_internal(variable, vec![0], Value::Int(0));
    let dense = runtime.data.dense_variables[variable as usize]
        .as_ref()
        .expect("default mismatch must use dense storage");
    assert_eq!(dense[0], Value::Int(0));
    assert_eq!(dense[1], Value::Int(7));
}

#[test]
fn large_lazy_save_keeps_dense_payload_shape_before_materialization() {
    let mut runtime = vm("#DIM SAVEDATA VALUES, 65536\n@SYSTEM_TITLE\nRETURN\n");
    let variable = runtime.variable_ids["VALUES"];
    runtime.set_internal(variable, vec![123], Value::Int(7));
    let document = runtime.save_document("large-lazy".into()).unwrap();
    assert!(runtime.data.dense_variables[variable as usize].is_none());
    assert!(matches!(
        document
            .variables
            .iter()
            .find(|entry| entry.key == "VALUES")
            .map(|entry| &entry.value),
        Some(SavePayload::IntArray { dimensions, values })
            if dimensions == &[65_536] && values.len() == 65_536
                && values[123] == 7 && values[0] == 0
    ));
}

#[test]
fn recursive_select_preserves_integer_and_string_selectors_across_snapshots() {
    for (selector, case, method_type, result) in [
        ("ARG", "2", "#FUNCTION", "0"),
        ("TOSTR(ARG)", "\"2\"", "#FUNCTIONS", "\"no\""),
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nPRINTVL F(2)\nRETURN\n@F(ARG)\n#FUNCTION\nIF ARG == 1\nRESULTS = GETLINESTR(\"x\")\nENDIF\nSELECTCASE {selector}\nCASE G(ARG)\nRETURNF 10\nCASE {case}\nRETURNF 20\nCASEELSE\nRETURNF 30\nENDSELECT\n@G(ARG)\n{method_type}\nIF ARG == 2\nLOCAL = F(1)\nENDIF\nRETURNF {result}\n"
        );
        let mut original = vm(&source);
        let VmEvent::HostRequest { id, .. } = original.run(1_000) else {
            panic!("expected suspended nested selector");
        };
        let snapshot = original.snapshot();
        assert_eq!(snapshot.version, SNAPSHOT_VERSION);
        assert_eq!(
            serde_json::to_value(original.snapshot_view()).unwrap()["version"],
            snapshot.version
        );
        assert!(
            snapshot
                .call_stack
                .iter()
                .any(|frame| !frame.temporary_state.is_empty())
        );
        let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
        for runtime in [&mut original, &mut restored] {
            runtime
                .resume_host(id, HostResponse::Text { value: "x".into() })
                .unwrap();
            let mut output = String::new();
            for _ in 0..100 {
                match runtime.run(1_000) {
                    VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
                    VmEvent::Yield => {}
                    VmEvent::Halt { .. } => break,
                    event => panic!("unexpected event: {event:?}"),
                }
            }
            assert_eq!(output, "20", "selector {selector}");
        }
    }
}

#[test]
fn tail_jump_preserves_reentered_ancestor_selector_across_snapshot() {
    let source = "#DIM OUT\n@SYSTEM_TITLE\nCALL F, 2\nPRINTVL OUT\nRETURN\n@F(ARG)\nIF ARG == 1\nJUMP K\nENDIF\nSELECTCASE ARG\nCASE G(ARG)\nOUT = 10\nCASE 2\nOUT = 20\nCASEELSE\nOUT = 30\nENDSELECT\nRETURN\n@G(ARG)\n#FUNCTION\nCALL F, 1\nRETURNF 0\n@K\nRESULTS = GETLINESTR(\"x\")\nRETURN\n";
    let mut original = vm(source);
    let VmEvent::HostRequest { id, .. } = original.run(1_000) else {
        panic!("expected suspended tail jump");
    };
    let snapshot = original.snapshot();
    let g = original.program.function_id("G").unwrap();
    assert!(
        snapshot
            .call_stack
            .iter()
            .any(|frame| frame.function == Some(g) && !frame.temporary_state.is_empty())
    );
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored
        .resume_host(id, HostResponse::Text { value: "x".into() })
        .unwrap();
    assert!(
        matches!(restored.run(1_000), VmEvent::OutputBatch { ops } if output_text(&ops) == "20")
    );
}

#[test]
fn ordinary_nonrecursive_snapshots_omit_temporary_state() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nSELECTCASE 1\nCASE 1\nCALL HELPER\nENDSELECT\nRETURN\n@HELPER\nINPUT\nRETURN\n",
    );
    run_to_input(&mut runtime);
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.version, SNAPSHOT_VERSION);
    assert!(
        snapshot
            .call_stack
            .iter()
            .all(|frame| frame.temporary_state.is_empty())
    );
    let wire = serde_json::to_value(snapshot).unwrap();
    assert!(
        wire["callStack"]
            .as_array()
            .unwrap()
            .iter()
            .all(|frame| frame.get("temporaryState").is_none())
    );
}

#[test]
fn pending_tail_initializer_uses_already_saved_temporary_state() {
    let source = "#DIM OUT\n@SYSTEM_TITLE\nCALL F, 2\nPRINTVL OUT\nRETURN\n@F(ARG)\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"x\"))\nIF ARG == 1\nJUMP F, 0\nENDIF\nSELECTCASE ARG\nCASE G(ARG)\nOUT = 10\nCASE 2\nOUT = 20\nCASEELSE\nOUT = 30\nENDSELECT\nRETURN\n@G(ARG)\n#FUNCTION\nIF ARG == 2\nCALL F, 1\nENDIF\nRETURNF 0\n";
    let mut runtime = vm(source);
    for _ in 0..2 {
        let event = runtime.run(1_000);
        let VmEvent::HostRequest { id, .. } = event else {
            panic!("expected initializer request: {event:?}");
        };
        runtime
            .resume_host(id, HostResponse::Text { value: "x".into() })
            .unwrap();
    }
    let VmEvent::HostRequest { id, .. } = runtime.run(1_000) else {
        panic!("expected tail initializer request");
    };
    let snapshot = runtime.snapshot();
    assert!(
        snapshot
            .call_stack
            .iter()
            .any(|frame| !frame.temporary_state.is_empty())
    );
    let mut restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    restored
        .resume_host(id, HostResponse::Text { value: "x".into() })
        .unwrap();
    assert!(
        matches!(restored.run(1_000), VmEvent::OutputBatch { ops } if output_text(&ops) == "20")
    );
}

#[test]
fn reentered_initializer_restores_selector_on_terminal_host_error() {
    let source = "@SYSTEM_TITLE\nPRINTVL F(2)\nRETURN\n@F(ARG)\n#FUNCTION\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"x\"))\nSELECTCASE ARG\nCASE G(ARG)\nRETURNF 10\nCASE 2\nRETURNF 20\nCASEELSE\nRETURNF 30\nENDSELECT\n@G(ARG)\n#FUNCTION\nIF ARG == 2\nLOCAL = F(1)\nENDIF\nRETURNF 0\n";
    let mut runtime = vm(source);
    let VmEvent::HostRequest { id, .. } = runtime.run(1_000) else {
        panic!("expected first initializer");
    };
    runtime
        .resume_host(id, HostResponse::Text { value: "x".into() })
        .unwrap();
    let VmEvent::HostRequest { id, .. } = runtime.run(1_000) else {
        panic!("expected reentered initializer");
    };
    let temp = runtime
        .program
        .function(runtime.program.function_id("F").unwrap())
        .unwrap()
        .temporary_variables[0];
    assert_eq!(runtime.data.variables[temp as usize], Value::Int(0));
    assert_eq!(runtime.snapshot().version, SNAPSHOT_VERSION);
    assert_eq!(
        serde_json::to_value(runtime.snapshot_view()).unwrap()["version"],
        SNAPSHOT_VERSION
    );
    let before = serde_json::to_value(runtime.snapshot()).unwrap();
    assert!(
        runtime
            .resume_host(id, HostResponse::Integer { value: 1 })
            .is_err()
    );
    assert_eq!(serde_json::to_value(runtime.snapshot()).unwrap(), before);
    assert!(
        runtime
            .resume_host(
                id,
                HostResponse::Error {
                    message: "failed".into()
                }
            )
            .is_err()
    );
    assert_eq!(runtime.data.variables[temp as usize], Value::Int(2));
}
