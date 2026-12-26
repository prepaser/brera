use super::*;
use crate::InputWait;
use std::sync::Arc;

fn program(source: &str) -> Arc<brera_core::Program> {
    Arc::new(
        compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile test program"),
    )
}

#[test]
fn incremental_compatibility_matches_existing_fingerprint() {
    let source = format!(
        "@SYSTEM_TITLE\n{}INPUT\nRETURN\n",
        "PRINTL hello\n".repeat(2500)
    );
    let program = program(&source);
    let expected = super::super::compatibility::continuation_compatibility(&program);
    let complete = Vm::new(program.clone());
    let mut steps = 0;
    while !complete.prepare_compatibility_step() {
        steps += 1;
    }
    assert!(steps > 26);
    assert!(complete.prepare_compatibility_step());
    assert_eq!(complete.snapshot().continuation_compatibility, expected);
    let partial = Vm::new(program);
    for _ in 0..12 {
        assert!(!partial.prepare_compatibility_step());
    }
    assert_eq!(partial.snapshot().continuation_compatibility, expected);
    assert!(partial.prepare_compatibility_step());
}

fn drawline_program(value: &str) -> Arc<brera_core::Program> {
    Arc::new(
        compile_bundle(ProgramBundle {
            initial_variables: vec![BundleVariable {
                name: "DRAWLINESTR".into(),
                indices: Vec::new(),
                value: Some(InitialValue::String(value.into())),
                dimensions: None,
                forbidden: false,
            }],
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile DRAWLINESTR fixture"),
    )
}

#[test]
fn detached_row_capture_has_matching_owned_and_borrowed_current_snapshots() {
    let program = program(
        "@SYSTEM_TITLE\nRESULT=DT_CREATE(\"db\")\nRESULT=DT_COLUMN_ADD(\"db\",\"v\",\"int64\")\nRESULT=DT_ROW_ADD(\"db\",\"v\",10)\nRESULT=DT_ROW_ADD(\"db\",\"v\",20)\nPRINTVL DT_CELL_SET(\"db\",0,\"v\",MUTATE())\nINPUT\nRETURN\n@MUTATE()\n#FUNCTION\nRESULT=DT_ROW_REMOVE(\"db\",1)\nRESULT=GETTIME()\nRETURNF 42\n",
    );
    let mut runtime = Vm::new(program.clone());
    let mut stamp = 0;
    let mut clock_resumed = false;
    for _ in 0..100 {
        match runtime.run(100) {
            VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => {
                stamp += 1;
                runtime
                    .resume_host(id, HostResponse::Integer { value: stamp })
                    .unwrap();
            }
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => {
                let snapshot = runtime.snapshot_compact();
                assert!(!snapshot.data_table_row_captures.is_empty());
                assert!(
                    snapshot
                        .data_table_row_captures
                        .values()
                        .any(|capture| capture.detached.is_some())
                );
                assert_eq!(
                    rmp_serde::to_vec_named(&runtime.snapshot_view()).unwrap(),
                    rmp_serde::to_vec_named(&snapshot).unwrap()
                );
                runtime = Vm::restore(program.clone(), snapshot).unwrap();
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
                clock_resumed = true;
                break;
            }
            event => panic!("expected detached-row Clock request, got {event:?}"),
        }
    }
    assert!(clock_resumed, "detached-row Clock request did not suspend");
    run_to_input(&mut runtime);
    let key = brera_core::EraString::from("db");
    assert_eq!(
        runtime.data.data_tables[&key].cell(2, "v", true),
        Some(&Some(crate::data_table::DataValue::Int(20)))
    );
}

#[test]
fn current_snapshot_accepts_a_program_id_change_with_the_same_continuation_descriptor() {
    let program = program("@SYSTEM_TITLE\nRETURN\n");
    let mut snapshot = Vm::new(program.clone()).snapshot();
    snapshot.program_id = snapshot.program_id.wrapping_add(1);
    let saved_id = snapshot.program_id;

    let restored =
        Vm::restore(program.clone(), snapshot.clone()).expect("descriptor-compatible snapshot");
    assert_eq!(restored.snapshot().program_id, saved_id);
    assert_eq!(
        serde_json::to_value(restored.snapshot_view()).unwrap()["programId"],
        saved_id
    );
    assert_eq!(restored.program().program_id, program.program_id);
    let prepared = Vm::new(program).prepare_snapshot(snapshot).unwrap();
    assert_eq!(prepared.snapshot_compact().program_id, saved_id);
}

#[test]
fn hot_reload_resets_projected_snapshot_program_identity() {
    let program = program("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut original = Vm::new(program.clone());
    run_to_input(&mut original);
    let mut snapshot = original.snapshot();
    snapshot.program_id = snapshot.program_id.wrapping_add(1);
    let mut restored = Vm::restore(program.clone(), snapshot).unwrap();
    restored.hot_reload(program.clone()).unwrap();
    assert_eq!(restored.snapshot().program_id, program.program_id);
}

#[test]
fn hot_reload_does_not_compute_old_compatibility() {
    let original = program("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut runtime = Vm::new(original.clone());
    run_to_input(&mut runtime);
    assert!(runtime.metadata.continuation_compatibility.get().is_none());
    let reloaded = runtime.prepare_hot_reload(original).unwrap();
    assert!(runtime.metadata.continuation_compatibility.get().is_none());
    assert!(reloaded.metadata.continuation_compatibility.get().is_some());
}

#[test]
fn compiler_identity_statistics_and_diagnostics_do_not_change_execution_compatibility() {
    let original = program("@SYSTEM_TITLE\nRETURN\n");
    let snapshot = Vm::new(original.clone()).snapshot();
    let mut candidate = (*original).clone();
    candidate.program_id = candidate.program_id.wrapping_add(1);
    candidate.compile_stats = Default::default();
    candidate.diagnostics.push(brera_core::Diagnostic::warning(
        "W_TEST",
        "diagnostic metadata",
        Span::default(),
    ));
    assert!(Vm::restore(candidate, snapshot).is_ok());
}

#[test]
fn descriptor_order_does_not_change_execution_compatibility() {
    let mut config = brera_core::ProjectConfig::default();
    config.runtime_values.insert(
        "SortWithFilename".into(),
        brera_core::ProjectConfigValue::Int(1),
    );
    let mut bundle = ProgramBundle {
        project_config: Some(config),
        sources: vec![
            ProgramSource {
                path: "ERB/Z.ERB".into(),
                text: "@HELPER\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/A.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    };
    let original = compile_bundle(bundle.clone()).unwrap();
    bundle.sources.reverse();
    let candidate = compile_bundle(bundle).unwrap();
    assert_ne!(original.source_order, candidate.source_order);
    let snapshot = Vm::new(original).snapshot();
    assert!(Vm::restore(candidate, snapshot).is_ok());
}

#[test]
fn string_variable_and_function_layout_changes_reject_the_saved_continuation() {
    let original = program("#DIM A, 2\n@SYSTEM_TITLE\nRETURN\n");
    let snapshot = Vm::new(original.clone()).snapshot();
    let mut strings = (*original).clone();
    strings.strings.push("new static string".into());
    let mut variables = (*original).clone();
    let array = variables
        .variables
        .iter()
        .position(|name| name == "A")
        .unwrap();
    variables.variable_layouts[array].dimensions = vec![3];
    let mut functions = (*original).clone();
    functions.functions[0].event_single = !functions.functions[0].event_single;
    for candidate in [strings, variables, functions] {
        assert!(matches!(
            Vm::restore(candidate, snapshot.clone()),
            Err(SnapshotError::Program)
        ));
    }
}

#[test]
fn temporary_variable_ownership_changes_reject_the_saved_continuation() {
    let mut original =
        (*program("@SYSTEM_TITLE\nFOR I, 0, 3\nPRINTVL I\nNEXT\nINPUT\nRETURN\n")).clone();
    let loop_end = original
        .code
        .iter()
        .position(|instruction| matches!(instruction, brera_core::Instruction::JumpIfLoopEnd(_)))
        .unwrap();
    let span = original.functions[0].span;
    *original.code.get_mut(loop_end).unwrap() =
        brera_core::Instruction::Fault(Box::new(brera_core::FaultInstruction {
            code: "E_TEST".into(),
            message: "test".into(),
            checks: Vec::new(),
            span,
        }));
    let mut changed = original.clone();
    changed.functions[0].temporary_variables.remove(0);
    assert!(brera_core::verify_program(&original).is_empty());
    assert!(brera_core::verify_program(&changed).is_empty());
    let snapshot = Vm::new(original.clone()).snapshot();
    assert!(Vm::restore(original, snapshot.clone()).is_ok());
    assert!(matches!(
        Vm::restore(changed, snapshot),
        Err(SnapshotError::Program)
    ));
}

#[test]
fn current_snapshot_rejects_missing_or_invalid_continuation_metadata() {
    let program = program("@SYSTEM_TITLE\nRETURN\n");
    let mut missing = serde_json::to_value(Vm::new(program.clone()).snapshot()).unwrap();
    missing
        .as_object_mut()
        .unwrap()
        .remove("continuationCompatibility");
    assert!(serde_json::from_value::<crate::VmSnapshot>(missing).is_err());

    let mut invalid = Vm::new(program.clone()).snapshot();
    let abi = invalid.continuation_compatibility.vm_abi;
    invalid.continuation_compatibility.vm_abi = abi.wrapping_add(1);
    assert!(matches!(
        Vm::restore(program.clone(), invalid),
        Err(SnapshotError::ContinuationAbi(actual)) if actual == abi.wrapping_add(1)
    ));

    let mut digest = Vm::new(program.clone()).snapshot();
    digest.continuation_compatibility.digest[0] ^= 1;
    assert!(matches!(
        Vm::restore(program, digest),
        Err(SnapshotError::Program)
    ));
}

#[test]
fn current_snapshot_rejects_changed_code_even_when_program_id_is_reused() {
    let first = program("@SYSTEM_TITLE\nRETURN\n");
    let mut snapshot = Vm::new(first.clone()).snapshot();

    let mut changed = (*program("@SYSTEM_TITLE\nPRINTL changed\nRETURN\n")).clone();
    changed.program_id = first.program_id;
    snapshot.program_id = changed.program_id;

    assert!(matches!(
        Vm::restore(Arc::new(changed), snapshot),
        Err(SnapshotError::Program)
    ));
}

#[test]
fn invalid_current_snapshot_does_not_replace_the_live_vm() {
    let program = program("@SYSTEM_TITLE\nRETURN\n");
    let mut runtime = Vm::new(program);
    let before = runtime.snapshot();
    let mut invalid = before.clone();
    invalid.continuation_compatibility.digest[0] ^= 1;

    assert!(matches!(
        runtime.apply_snapshot(invalid),
        Err(SnapshotError::Program)
    ));
    assert_eq!(runtime.snapshot(), before);
}

#[test]
fn host_initialization_does_not_change_the_continuation_descriptor() {
    let program = compile_bundle(ProgramBundle {
        initial_variables: vec![BundleVariable {
            name: "DRAWLINESTR".into(),
            indices: Vec::new(),
            value: Some(InitialValue::String("source".into())),
            dimensions: None,
            forbidden: false,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile host fixture");
    let mut runtime = Vm::new(program);
    let before = runtime.snapshot().continuation_compatibility;

    runtime
        .initialize_host_variables(&[("DRAWLINESTR".into(), Value::String("="))])
        .expect("initialize host variable");

    assert_eq!(runtime.snapshot().continuation_compatibility, before);
    assert!(
        runtime
            .program()
            .initial_variables
            .iter()
            .any(|initial| initial.value == InitialValue::String("source".into()))
    );
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.host_initial_values.len(), 1);
    assert_eq!(
        snapshot.host_initial_values[0].value,
        InitialValue::String("=".into())
    );

    let draw_line = runtime.variable_ids["DRAWLINESTR"];
    let InitialValue::String(default) = runtime
        .program
        .initial_variables
        .iter()
        .find(|initial| initial.variable == draw_line && initial.indices.is_empty())
        .unwrap()
        .value
        .clone()
    else {
        panic!("expected string default")
    };
    let mut fresh = Vm::new(runtime.program.clone());
    fresh
        .initialize_host_variables(&[("DRAWLINESTR".into(), Value::String(default.clone()))])
        .unwrap();
    fresh.reset_data_variables().unwrap();
    assert_eq!(fresh.get(draw_line, &[]), &Value::String(default));
}

#[test]
fn source_drawline_initial_value_remains_part_of_the_continuation_descriptor() {
    let first = drawline_program("-");
    let mut snapshot = Vm::new(first.clone()).snapshot();
    let mut changed = (*drawline_program("=")).clone();
    changed.program_id = first.program_id;
    snapshot.program_id = changed.program_id;

    assert!(matches!(
        Vm::restore(Arc::new(changed), snapshot),
        Err(SnapshotError::Program)
    ));
}

#[test]
fn compatible_waiting_and_host_states_restore_across_program_id_changes() {
    let mut input = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let generation = run_to_input(&mut input);
    let mut input_snapshot = input.snapshot();
    input_snapshot.program_id = input_snapshot.program_id.wrapping_add(1);
    let restored = Vm::restore(input.program.clone(), input_snapshot).expect("input restore");
    assert!(matches!(
        restored.snapshot().waiting,
        Some(InputWait { generation: actual, .. }) if actual == generation
    ));

    let mut host = vm("@SYSTEM_TITLE\nGETTIME\nRETURN\n");
    let VmEvent::HostRequest { .. } = host.run(100) else {
        panic!("expected host request");
    };
    let mut host_snapshot = host.snapshot();
    host_snapshot.program_id = host_snapshot.program_id.wrapping_add(1);
    assert!(Vm::restore(host.program.clone(), host_snapshot).is_ok());
}

#[test]
fn pending_expression_and_xml_selection_restore_across_program_id_changes() {
    let mut host_expression =
        vm("@SYSTEM_TITLE\nPRINTVL 10 + EXISTFILE(\"data/game.dat\")\nRETURN\n");
    let VmEvent::HostRequest { .. } = host_expression.run(100) else {
        panic!("expected expression host request");
    };
    assert!(!host_expression.snapshot().pending_expressions.is_empty());
    let mut expression_snapshot = host_expression.snapshot();
    expression_snapshot.program_id = expression_snapshot.program_id.wrapping_add(1);
    assert!(Vm::restore(host_expression.program.clone(), expression_snapshot).is_ok());

    let mut xml = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><x/></root>\")\nPRINTVL XML_ADDNODE_BYNAME(\"doc\", PATH_WAIT(), \"<a/>\", 0, 1)\nRETURN\n@PATH_WAIT\n#FUNCTIONS\nRESULT = GETTIME()\nRETURNF \"/root/x\"\n",
    );
    let VmEvent::HostRequest { .. } = xml.run(100) else {
        panic!("expected XML path host request");
    };
    assert!(!xml.snapshot().pending_expressions.is_empty());
    let mut xml_snapshot = xml.snapshot();
    xml_snapshot.program_id = xml_snapshot.program_id.wrapping_add(1);
    assert!(Vm::restore(xml.program.clone(), xml_snapshot).is_ok());
}

#[test]
fn compact_runtime_strings_restore_across_program_id_changes() {
    let runtime = vm("@SYSTEM_TITLE\nPRINTL EXISTFILE(\"data/game.dat\")\nRETURN\n");
    let mut snapshot = runtime.snapshot_compact();
    assert!(snapshot.runtime_string_base.is_some());
    snapshot.runtime_strings.push("dynamic".into());
    snapshot.program_id = snapshot.program_id.wrapping_add(1);
    assert!(Vm::restore(runtime.program.clone(), snapshot).is_ok());
}

#[test]
fn snapshot_rejects_other_versions() {
    let program = program("@SYSTEM_TITLE\nRETURN\n");
    let mut snapshot = Vm::new(program.clone()).snapshot();
    for version in [0, 2, 0x0200_0072] {
        snapshot.version = version;
        assert!(
            matches!(Vm::restore(program.clone(), snapshot.clone()), Err(SnapshotError::Version(v)) if v == version)
        );
    }
}
