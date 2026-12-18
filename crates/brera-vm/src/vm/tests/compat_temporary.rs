use super::*;

fn run_to_halt(runtime: &mut Vm) -> String {
    let mut output = String::new();
    for _ in 0..1_000 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => return output,
            event => panic!("expected halt, got {event:?}"),
        }
    }
    panic!("fixture did not halt");
}

fn recursive_selector(string: bool, suspended: bool) -> String {
    let selector = if string { "TOSTR(ARG)" } else { "ARG" };
    let case = if string { "\"2\"" } else { "2" };
    let return_type = if string { "#FUNCTIONS" } else { "#FUNCTION" };
    let fallback = if string { "\"zero\"" } else { "0" };
    let pause = if suspended { "ELSE\nINPUT\n" } else { "" };
    format!(
        "@SYSTEM_TITLE\nPRINTVL F(2)\nRETURN\n@F(ARG)\n#FUNCTION\nSELECTCASE {selector}\nCASE G(ARG)\nRETURNF 10\nCASE {case}\nRETURNF 20\nCASEELSE\nRETURNF 30\nENDSELECT\n@G(ARG)\n{return_type}\nIF ARG == 2\nLOCAL = F(1)\n{pause}ENDIF\nRETURNF {fallback}\n"
    )
}

#[test]
fn recursive_selectors_are_call_local() {
    for string in [false, true] {
        let mut runtime = vm(&recursive_selector(string, false));
        assert_eq!(run_to_halt(&mut runtime).trim(), "20");
    }
}

#[test]
fn recursive_snapshot_without_temporary_state_is_rejected() {
    let source = "@SYSTEM_TITLE\nPRINTVL F(2)\nRETURN\n@F(ARG)\n#FUNCTION\nIF ARG == 1\nRESULTS = GETLINESTR(\"x\")\nENDIF\nSELECTCASE ARG\nCASE G(ARG)\nRETURNF 10\nCASE 2\nRETURNF 20\nCASEELSE\nRETURNF 30\nENDSELECT\n@G(ARG)\n#FUNCTION\nIF ARG == 2\nLOCAL = F(1)\nENDIF\nRETURNF 0\n";
    let mut runtime = vm(source);
    let VmEvent::HostRequest { id, .. } = runtime.run(1_000) else {
        panic!("expected suspended nested selector");
    };
    let encoded = rmp_serde::to_vec_named(&runtime.snapshot_view()).unwrap();
    let streamed = rmp_serde::from_slice::<crate::VmSnapshot>(&encoded).unwrap();
    let mut restored = Vm::restore(runtime.program.clone(), streamed).unwrap();
    restored
        .resume_host(id, HostResponse::Text { value: "x".into() })
        .unwrap();
    assert_eq!(run_to_halt(&mut restored).trim(), "20");

    let mut snapshot = runtime.snapshot();
    assert!(
        snapshot
            .call_stack
            .iter()
            .any(|frame| !frame.temporary_state.is_empty())
    );
    for frame in &mut snapshot.call_stack {
        frame.temporary_state.clear();
    }
    let encoded = rmp_serde::to_vec_named(&snapshot).unwrap();
    let invalid = rmp_serde::from_slice(&encoded).unwrap();
    assert!(matches!(
        Vm::restore(runtime.program.clone(), invalid),
        Err(SnapshotError::Malformed(
            "missing recursive temporary frame state"
        ))
    ));
}

#[test]
fn recursive_for_retains_outer_bounds() {
    let source = "#DIM TALLY\n@SYSTEM_TITLE\nCALL F,2\nPRINTVL TALLY\nRETURN\n@F(ARG)\n#DIM DYNAMIC I\nFOR I,0,ARG\nTALLY++\nIF ARG == 2 && I == 0\nCALL F,1\nENDIF\nNEXT\nRETURN\n";
    assert_eq!(run_to_halt(&mut vm(source)).trim(), "3");
}

#[test]
fn recursive_repeat_retains_outer_bound_and_shared_count() {
    let source = "#DIM TALLY\n@SYSTEM_TITLE\nCALL F,3\nPRINTVL TALLY\nRETURN\n@F(ARG)\nREPEAT ARG\nTALLY++\nIF ARG == 3 && COUNT == 0\nCALL F,1\nENDIF\nREND\nRETURN\n";
    assert_eq!(run_to_halt(&mut vm(source)).trim(), "3");
}

#[test]
fn generated_temporaries_do_not_shadow_game_variables() {
    let source = "#DIM __BRERA_SELECT_0_0\n@SYSTEM_TITLE\n__BRERA_SELECT_0_0=42\nSELECTCASE 7\nCASE 7\nENDSELECT\nFOR LOCAL,0,2\nNEXT\n__BRERA_FOR_END_0_0=55\nPRINTFORML {__BRERA_SELECT_0_0},{__BRERA_FOR_END_0_0}\nPRINTVL EXISTVAR(\"__BRERA_SELECT_0_0\")\nPRINTVL EXISTVAR(\"__BRERA_FOR_END_0_0\")\nRETURN\n";
    assert_eq!(run_to_halt(&mut vm(source)).trim(), "42,55\n1\n1");
    let source = "@SYSTEM_TITLE\nSELECTCASE 7\nCASE 7\nENDSELECT\nFOR LOCAL,0,2\nNEXT\nPRINTVL EXISTVAR(\"__BRERA_SELECT_0_0\")\nPRINTVL EXISTVAR(\"__BRERA_FOR_END_0_0\")\nRETURN\n";
    assert_eq!(run_to_halt(&mut vm(source)).trim(), "0\n0");
}

#[test]
fn malformed_clauses_skip_during_selection_and_fault_when_reached() {
    let flags = [("CompatiErrorLine", 1), ("SystemAllowFullSpace", 0)];
    let source = "@SYSTEM_TITLE\nIF 0\nPRINTL no\nELSEIF　1\nPRINTL bad\nELSE\nPRINTL yes\nENDIF\nSELECTCASE 0\nCASE　1\nPRINTL bad\nCASEELSE\nPRINTL fallback\nENDSELECT\nRETURN\n";
    assert_eq!(
        run_to_halt(&mut vm_with_runtime_flags(source, &flags)).trim(),
        "yes\nfallback"
    );
    for source in [
        "#DIM MARK\n@SYSTEM_TITLE\nIF 1\nMARK=1\nELSEIF　1\nMARK=2\nENDIF\nRETURN\n",
        "#DIM MARK\n@SYSTEM_TITLE\nSELECTCASE 1\nCASE 1\nMARK=1\nCASE　2\nMARK=2\nENDSELECT\nRETURN\n",
    ] {
        let mut runtime = vm_with_runtime_flags(source, &flags);
        let fault = loop {
            match runtime.run(1_000) {
                VmEvent::Fault { fault } => break fault,
                VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                event => panic!("expected fault, got {event:?}"),
            }
        };
        assert_eq!(fault.code, "E_FULLWIDTH_SPACE");
        assert_eq!(runtime.integer_variable("MARK"), 1);
    }
}

#[test]
fn hot_reload_rejects_moved_active_counted_loop() {
    let first = "FOR I,0,2\nPRINTL A\nNEXT\n";
    let active = "FOR J,0,3\nPRINTL P1\nPRINTL P2\nPRINTL P3\nPRINTL P4\nPRINTL P5\nINPUT\nPRINTL Q1\nPRINTL Q2\nPRINTL Q3\nPRINTL Q4\nPRINTL Q5\nPRINTFORML J={J}\nNEXT\n";
    let source = |left: &str, right: &str, tail: &str| {
        format!("#DIM I\n#DIM J\n@SYSTEM_TITLE\n{left}{right}PRINTL {tail}\nRETURN\n")
    };
    let old = source(first, active, "end");
    let moved = source(active, first, "end");
    let unchanged_order = source(first, active, "changed");
    let candidate = |text: String| {
        compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text,
                layer: 0,
            }],
            ..Default::default()
        })
        .unwrap()
    };
    let mut runtime = vm(&old);
    let generation = loop {
        match runtime.run(1_000) {
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected input, got {event:?}"),
        }
    };
    assert!(matches!(
        runtime.hot_reload(candidate(moved)),
        Err(HotReloadError::ProgramCounter { kind: "loop", .. })
    ));
    runtime.hot_reload(candidate(unchanged_order)).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    let mut output = String::new();
    for _ in 0..20 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::NeedInput { generation, .. } => {
                runtime.resume_input(generation, Value::Int(0)).unwrap()
            }
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("expected halt, got {event:?}"),
        }
    }
    assert!(output.contains("J=0") && output.contains("J=1") && output.contains("J=2"));
}

#[test]
fn hot_reload_rejects_rebound_initialized_loop_entered_by_label() {
    let first = "FOR I,0,2\nPRINTL A\nNEXT\n";
    let labelled = "FOR J,0,3\n$INSIDE\nIF FLAG\nPRINTFORML J={J}\nENDIF\nNEXT\n";
    let source = |left: &str, right: &str| {
        format!(
            "#DIM I\n#DIM J\n#DIM FLAG\n@SYSTEM_TITLE\n{left}{right}INPUT\nFLAG=1\nJ=0\nGOTO INSIDE\n"
        )
    };
    let old = source(first, labelled);
    let moved = source(labelled, first);
    let candidate = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: moved,
            layer: 0,
        }],
        ..Default::default()
    })
    .unwrap();
    let mut runtime = vm(&old);
    let generation = loop {
        match runtime.run(1_000) {
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected input, got {event:?}"),
        }
    };
    assert!(matches!(
        runtime.hot_reload(candidate),
        Err(HotReloadError::ProgramCounter { kind: "loop", .. })
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    let output = loop {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => break output_text(&ops),
            VmEvent::Yield => {}
            event => panic!("expected output, got {event:?}"),
        }
    };
    assert!(output.contains("J=0") && output.contains("J=1") && output.contains("J=2"));
}
