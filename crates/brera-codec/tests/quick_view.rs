use brera_codec::quick;
use brera_core::{ProgramBundle, ProgramSource, compile_bundle};
use brera_vm::{Vm, VmEvent};

fn vm(source: &str) -> Vm {
    Vm::new(
        compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/VIEW.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap(),
    )
}

#[test]
fn borrowed_snapshot_matches_owned_at_execution_boundaries() {
    let mut vm = vm(
        "@SYSTEM_TITLE\n#DIM ARR, 100\nARR:99 = 4\nPRINTL hello\nCALL WORK\nRETURN\n@WORK\n#DIM DYNAMIC LOCALARR, 8\nLOCALARR:5 = 9\nPRINTL nested\nWAIT\nRETURN\n",
    );
    for _ in 0..100 {
        let bytes = quick::encode_vm(&vm).unwrap();
        assert_eq!(bytes, quick::encode(&vm.snapshot_compact()).unwrap());
        let state = quick::decode(&bytes).unwrap();
        let restored = vm.prepare_snapshot(state).unwrap();
        assert_eq!(quick::encode_vm(&restored).unwrap(), bytes);
        match vm.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => return,
            VmEvent::Halt { .. } => panic!("fixture must suspend inside function"),
            VmEvent::Quit { .. } => panic!("fixture must not request host lifecycle handling"),
            other => panic!("unexpected event: {other:?}"),
        }
    }
    panic!("fixture did not reach input");
}

#[test]
fn compact_snapshot_size_does_not_scale_with_static_strings() {
    let small = vm("@SYSTEM_TITLE\nRETURN\n");
    let mut program = small.program().clone();
    program
        .strings
        .extend((0..100_000).map(|i| format!("{i:06}-{}", "x".repeat(128))));
    let large = Vm::new(program);
    let small_bytes = quick::encode_vm(&small).unwrap();
    let large_bytes = quick::encode_vm(&large).unwrap();
    assert!(large_bytes.len() <= small_bytes.len() + 36);
    assert_eq!(
        large_bytes,
        quick::encode(&large.snapshot_compact()).unwrap()
    );
    assert!(
        quick::decode(&large_bytes)
            .unwrap()
            .runtime_strings
            .is_empty()
    );
}

#[test]
fn borrowed_snapshot_matches_owned_during_host_wait() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nPRINTSL SAVEINFO_EX()\nRETURN\n@SAVEINFO_EX\n#FUNCTIONS\nGETTIME\nRETURNF RESULTS\n",
    );
    loop {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::HostRequest { .. } => break,
            event => panic!("unexpected host-wait event: {event:?}"),
        }
    }
    let bytes = quick::encode_vm(&runtime).unwrap();
    assert_eq!(bytes, quick::encode(&runtime.snapshot_compact()).unwrap());
    let restored = Vm::restore(runtime.program().clone(), quick::decode(&bytes).unwrap()).unwrap();
    assert_eq!(quick::encode_vm(&restored).unwrap(), bytes);
}

#[test]
fn borrowed_snapshot_matches_owned_after_runtime_string_compilation() {
    let source = "@SYSTEM_TITLE\nCALL VALUE\nPRINTVL RESULT\nRETURN\n@VALUE\nRETURNFORM STRLENS(\"runtime literal\") + 4\n";
    let mut runtime = vm(source);
    let mut found_dynamic_string = false;
    for _ in 0..200 {
        let bytes = quick::encode_vm(&runtime).unwrap();
        let snapshot = quick::decode(&bytes).unwrap();
        assert_eq!(bytes, quick::encode(&runtime.snapshot_compact()).unwrap());
        if !snapshot.runtime_strings.is_empty() {
            found_dynamic_string = true;
            let restored = Vm::restore(runtime.program().clone(), snapshot).unwrap();
            assert_eq!(quick::encode_vm(&restored).unwrap(), bytes);
            break;
        }
        match runtime.run(5) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::Halt { .. } => panic!("RETURNFORM completed before dynamic string snapshot"),
            event => panic!("unexpected dynamic-string event: {event:?}"),
        }
    }
    assert!(found_dynamic_string, "runtime string was never compiled");
}

#[test]
fn borrowed_snapshot_matches_owned_with_reference_bindings() {
    let mut runtime =
        vm("#DIM A, 1\n#DIM REF R, 0\n@SYSTEM_TITLE\nREFBYNAME R, \"A\"\nINPUT\nRETURN\n");
    loop {
        match runtime.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => break,
            event => panic!("unexpected reference-binding event: {event:?}"),
        }
    }
    let bytes = quick::encode_vm(&runtime).unwrap();
    assert_eq!(bytes, quick::encode(&runtime.snapshot_compact()).unwrap());
    let restored = Vm::restore(runtime.program().clone(), quick::decode(&bytes).unwrap()).unwrap();
    assert_eq!(quick::encode_vm(&restored).unwrap(), bytes);
}

#[test]
fn compact_snapshots_are_canonical_across_sparse_and_reference_restores() {
    let initial = vm(
        "#DIM ARRAY, 1000, 3\n#DIM REF R, 0, 0\n#DIM REF S, 0, 0\n#DIM REF T, 0, 0\n@SYSTEM_TITLE\nREFBYNAME R, \"ARRAY\"\nREFBYNAME S, \"ARRAY\"\nREFBYNAME T, \"ARRAY\"\nINPUT\nRETURN\n",
    );
    let mut program = initial.program().clone();
    let array = program
        .variables
        .iter()
        .position(|name| name == "ARRAY")
        .unwrap();
    // Model a large data-defined layout without exceeding declaration limits.
    program.variable_layouts[array].dimensions = vec![1000, 3000];
    let mut runtime = Vm::new(program);
    let mut waiting = false;
    for _ in 0..100 {
        match runtime.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => {
                waiting = true;
                break;
            }
            event => panic!("unexpected canonical snapshot event: {event:?}"),
        }
    }
    assert!(waiting);
    runtime
        .mutate_variables(
            &(0..128)
                .map(|i| {
                    (
                        format!("ARRAY:0,{}", i * 17 + 3),
                        brera_vm::Value::Int(i + 1),
                    )
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
    let array = runtime
        .program()
        .variables
        .iter()
        .position(|name| name == "ARRAY")
        .unwrap();
    let state = runtime.snapshot_compact();
    assert!(state.dense_variables[array].is_none());
    assert_eq!(state.reference_bindings.len(), 3);
    let bytes = quick::encode_vm(&runtime).unwrap();
    assert_eq!(bytes, quick::encode(&state).unwrap());
    for _ in 0..4 {
        let q3 = runtime
            .prepare_snapshot(quick::decode(&bytes).unwrap())
            .unwrap();
        let q2 = runtime.prepare_snapshot(runtime.snapshot()).unwrap();
        assert_eq!(quick::encode_vm(&q3).unwrap(), bytes);
        assert_eq!(quick::encode_vm(&q2).unwrap(), bytes);
    }
}
