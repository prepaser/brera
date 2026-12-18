use super::*;
use std::collections::HashMap;

#[test]
fn debugger_breakpoints_conditions_and_source_steps() {
    let mut runtime = vm("@SYSTEM_TITLE\nX = 1\nX = 2\nRETURN\n");
    assert_eq!(
        runtime.configure_debugger(vec![DebugBreakpoint {
            id: 7,
            source: 0,
            line: 2,
            condition: Some("X == 0".into()),
            enabled: true,
        }]),
        [crate::DebugBreakpointResolution {
            id: 7,
            resolved: true
        }]
    );
    assert!(matches!(
        runtime.run(100),
        VmEvent::DebugPause {
            reason: DebugPauseReason::Breakpoint,
            breakpoint_id: Some(7),
            span,
            ..
        } if span.line == 2
    ));
    runtime.debug_command(DebugCommand::StepInto).unwrap();
    assert!(matches!(
        runtime.run(100),
        VmEvent::DebugPause {
            reason: DebugPauseReason::Step,
            span,
            ..
        } if span.line == 3
    ));
    runtime.debug_command(DebugCommand::Continue).unwrap();
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
}
#[test]
fn debugger_reports_condition_errors_and_cooperative_pause() {
    let mut runtime = vm("@SYSTEM_TITLE\nX = 1\nRETURN\n");
    runtime.configure_debugger(vec![DebugBreakpoint {
        id: 2,
        source: 0,
        line: 2,
        condition: Some("UNKNOWN".into()),
        enabled: true,
    }]);
    assert!(matches!(
        runtime.run(100),
        VmEvent::DebugPause {
            reason: DebugPauseReason::ConditionError,
            fault: Some(_),
            ..
        }
    ));

    let mut paused = vm("@SYSTEM_TITLE\nX = 1\nRETURN\n");
    paused.debug_command(DebugCommand::Pause).unwrap();
    assert!(matches!(
        paused.run(100),
        VmEvent::DebugPause {
            reason: DebugPauseReason::Pause,
            ..
        }
    ));
}

#[test]
fn inspection_reports_current_and_caller_source_spans() {
    let mut vm = vm("@SYSTEM_TITLE\nCALL CHILD\nRETURN\n@CHILD\nINPUT\nRETURN\n");
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
    let frames = vm.inspect_frames();
    assert_eq!(frames[0].0, "CHILD");
    assert_eq!(frames[0].1.line, 5);
    assert_eq!(frames[1].0, "SYSTEM_TITLE");
    assert_eq!(frames[1].1.line, 2);
}

#[test]
fn inspection_reports_character_shorthand_and_zero_coordinates() {
    let mut runtime = vm(
        "#DIM CHARADATA VALUE, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET = 1\nVALUE:0:0 = 77\nVALUE:0:1 = 88\nVALUE:1:0 = 99\nINPUT\nRETURN\n",
    );
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
    let variables = runtime.inspect().into_iter().collect::<HashMap<_, _>>();
    assert_eq!(variables.get("VALUE"), Some(&Value::Int(99)));
    assert_eq!(variables.get("VALUE:0,0"), Some(&Value::Int(77)));
    assert_eq!(variables.get("VALUE:0,1"), Some(&Value::Int(88)));
    assert_eq!(variables.get("VALUE:1,0"), Some(&Value::Int(99)));
    runtime
        .mutate_variables(&[("VALUE".into(), Value::Int(1))])
        .unwrap();
    assert_eq!(runtime.evaluate_expression("VALUE:1:0"), Ok(Value::Int(1)));
    runtime
        .mutate_variables(&[("TARGET".into(), Value::Int(-1))])
        .unwrap();
    assert!(!runtime.inspect().iter().any(|(name, _)| name == "VALUE"));
}

#[test]
fn inspection_includes_nondefault_dense_entries_after_the_first_32_slots() {
    let mut runtime =
        vm("#DIM VALUES, 100\n@SYSTEM_TITLE\nVALUES:30 = 7\nVALUES:90 = 9\nINPUT\nRETURN\n");
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
    let variable = runtime.variable_ids["VALUES"];
    assert!(runtime.materialize_dense(variable));
    let variables = runtime.inspect().into_iter().collect::<HashMap<_, _>>();
    assert_eq!(variables.get("VALUES:30"), Some(&Value::Int(7)));
    assert_eq!(variables.get("VALUES:90"), Some(&Value::Int(9)));
}

#[test]
fn repl_reads_indexed_values_without_changing_state() {
    let mut runtime = vm(
        "#DIM CHARADATA VALUE, 2\n#DIMS LABELS, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET = 1\nVALUE:0:0 = 77\nVALUE:1:0 = 99\nLABELS:1 = \"text\"\nINPUT\nRETURN\n",
    );
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
    let before = runtime.snapshot();
    assert_eq!(runtime.evaluate_expression("VALUE:0:0"), Ok(Value::Int(77)));
    assert_eq!(runtime.evaluate_expression("VALUE:0"), Ok(Value::Int(99)));
    assert_eq!(
        runtime.evaluate_expression("VALUE:0:0 + 2"),
        Ok(Value::Int(79))
    );
    assert_eq!(
        runtime.evaluate_expression("LABELS:1"),
        Ok(Value::String("text"))
    );
    assert!(runtime.evaluate_expression("VALUE:9:0").is_err());
    assert_eq!(runtime.snapshot(), before);
}

#[test]
fn repl_reads_indexed_values_while_a_mutating_host_request_is_pending() {
    let mut runtime = vm(
        "#DIM CHARADATA VALUE, 2\n#DIMS LABELS, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nVALUE:0:0 = 77\nLABELS:1 = \"text\"\nSAVETEXT \"hello\", \"test.txt\"\nRETURN\n",
    );
    assert!(matches!(
        runtime.run(100),
        VmEvent::HostRequest {
            request: HostRequest::WriteFile { .. },
            ..
        }
    ));
    let before = runtime.snapshot();
    assert!(Vm::restore(runtime.program.clone(), before.clone()).is_err());
    assert_eq!(runtime.evaluate_expression("VALUE:0:0"), Ok(Value::Int(77)));
    assert_eq!(
        runtime.evaluate_expression("LABELS:1"),
        Ok(Value::String("text"))
    );
    assert_eq!(runtime.snapshot(), before);
}

#[test]
fn repl_indexed_reads_follow_reference_bindings() {
    let mut runtime = vm(
        "#DIM VALUES, 3\n@SYSTEM_TITLE\nVALUES:1 = 42\nCALL WORK, VALUES\nRETURN\n@WORK(DATA)\n#DIM REF DATA\nINPUT\nRETURN\n",
    );
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
    let before = runtime.snapshot();
    assert_eq!(runtime.evaluate_expression("DATA:1"), Ok(Value::Int(42)));
    assert!(runtime.evaluate_expression("DATA:3").is_err());
    assert_eq!(runtime.snapshot(), before);
}

#[test]
fn repl_indexed_reads_keep_named_index_semantics() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![IndexName {
            variable: "CFLAG".into(),
            dimension: 0,
            name: "Score".into(),
            index: 1,
            source: "CFLAG.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "#DIMS KEY_NAME\n#DIMS KEY_LIST, 2\n#DIM GLOBAL MARKER\n@SYSTEM_TITLE\nADDVOIDCHARA\nCFLAG:0:1 = 42\nKEY_NAME = \"Score\"\nKEY_LIST:0 = \"Score\"\nINPUT\nRETURN\n@KEYFUNC()\n#FUNCTIONS\nMARKER = 5\nRETURNF \"Score\"\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut runtime = Vm::new(program);
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
    let before = runtime.snapshot();
    for expression in [
        "CFLAG:0:KEY_NAME",
        "CFLAG:0:\"Score\"",
        "CFLAG:0:(KEY_LIST:0)",
    ] {
        assert_eq!(
            runtime.evaluate_pure_expression(expression, Span::default()),
            Some(Value::Int(42))
        );
    }
    assert_eq!(
        runtime.evaluate_expression("CFLAG:0:KEY_NAME"),
        Ok(Value::Int(42))
    );
    assert_eq!(
        runtime.evaluate_pure_expression("CFLAG:0:KEYFUNC()", Span::default()),
        None
    );
    assert_eq!(
        runtime.evaluate_expression("CFLAG:0:KEYFUNC()"),
        Ok(Value::Int(42))
    );
    assert_eq!(runtime.evaluate_expression("MARKER"), Ok(Value::Int(0)));
    assert!(runtime.evaluate_expression("CFLAG:0:\"Unknown\"").is_err());
    assert_eq!(runtime.snapshot(), before);
    runtime
        .mutate_variables(&[(
            "KEY_NAME".into(),
            Value::Text(brera_core::EraString::from_utf16([0xd800])),
        )])
        .unwrap();
    assert_eq!(
        runtime.evaluate_pure_expression("CFLAG:0:KEY_NAME", Span::default()),
        None
    );
    assert!(runtime.evaluate_expression("CFLAG:0:KEY_NAME").is_err());
}

#[test]
fn repl_pure_character_shorthand_uses_current_target() {
    let mut runtime = vm(
        "#DIM CHARADATA SCORE, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nSCORE:0:0 = 7\nSCORE:1:0 = 9\nTARGET = 1\nINPUT\nRETURN\n",
    );
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
    let before = runtime.snapshot();
    assert_eq!(
        runtime.evaluate_pure_expression("SCORE", Span::default()),
        Some(Value::Int(9))
    );
    assert_eq!(
        runtime.evaluate_pure_expression("SCORE + 1", Span::default()),
        Some(Value::Int(10))
    );
    assert_eq!(runtime.snapshot(), before);
    runtime
        .mutate_variables(&[("TARGET".into(), Value::Int(-1))])
        .unwrap();
    assert_eq!(
        runtime.evaluate_pure_expression("SCORE", Span::default()),
        None
    );
    assert!(runtime.evaluate_expression("SCORE").is_err());
}

#[test]
fn inspection_reports_executed_functions_and_builtins() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL CHILD\nRETURN\n@CHILD\nSETFONT \"Test\"\nPRINTVL STRLENS(\"ok\")\nINPUT\nRETURN\n",
    );
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
    let summary = vm.inspect_execution();
    assert_eq!(summary.functions, ["SYSTEM_TITLE", "CHILD"]);
    for builtin in ["CALL", "SETFONT", "PRINTVL", "STRLENS", "INPUT"] {
        assert!(
            summary.builtins.iter().any(|name| name == builtin),
            "{builtin}"
        );
    }
    assert_eq!(summary.special_capabilities, ["font"]);
}

#[test]
fn inspection_aggregates_compatibility_approximations() {
    let mut vm = vm(
        "#DIMS VALUES, 3\n@SYSTEM_TITLE\nVALUES:0 = \"b\"\nVALUES:1 = \"a\"\nFOR LOCAL, 0, 2\nARRAYSORT VALUES\nNEXT\nRETURN\n",
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
    let events = vm.inspect_approximations();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].builtin, "ARRAYSORT");
    assert_eq!(events[0].count, 2);
    assert_eq!(events[0].span.line, 6);
    let snapshot = vm.snapshot();
    vm.apply_snapshot(snapshot).unwrap();
    assert_eq!(vm.inspect_approximations(), events);
}

#[test]
fn inspection_reports_drawline_argument_compatibility() {
    let mut vm = vm("@SYSTEM_TITLE\nDRAWLINE -\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected rule output");
    };
    assert!(ops.contains(&OutputOp::Rule {
        pattern: Some("-".into())
    }));
    assert_eq!(
        vm.inspect_approximations()[0].reason,
        "drawline-literal-argument"
    );
}

#[test]
fn repl_evaluates_live_state_without_mutating_the_runtime() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nX = 7\nINPUT\nRETURN\n@DOUBLE(ARG:0)\n#FUNCTION\nRETURNF ARG:0 * 2\n@MUTATE()\n#FUNCTION\nX = 99\nRETURNF 1\n",
    );
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
    let before = vm.snapshot();

    assert_eq!(vm.evaluate_expression("X + DOUBLE(4)"), Ok(Value::Int(15)));
    assert_eq!(vm.evaluate_expression("X > 3"), Ok(Value::Int(1)));
    assert_eq!(vm.evaluate_expression("(X + 2) * 3"), Ok(Value::Int(27)));
    assert_eq!(vm.evaluate_expression("MUTATE() + X"), Ok(Value::Int(100)));
    assert_eq!(
        vm.evaluate_expression("X / 0").unwrap_err().code,
        "E_DIV_ZERO"
    );
    assert_eq!(
        vm.evaluate_expression("\"state\" + X"),
        Ok(Value::String("state7"))
    );
    assert_eq!(vm.snapshot(), before);
}

#[test]
fn repl_uses_configured_local_binding_and_reads_live_integer_variables() {
    let mut vm = vm_with_runtime_flags(
        "#DIM VALUE\n@SYSTEM_TITLE\nVALUE = 11\nCALL WORK\nRETURN\n@WORK\n#DIM value\nvalue = 42\nINPUT\nRETURN\n",
        &[("IgnoreCase", 0), ("CompatiRAND", 1)],
    );
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
    let before = vm.snapshot();

    assert_eq!(vm.evaluate_expression("value"), Ok(Value::Int(42)));
    assert_eq!(vm.evaluate_expression("VALUE"), Ok(Value::Int(11)));
    assert_eq!(vm.evaluate_expression("value + VALUE"), Ok(Value::Int(53)));
    assert_eq!(vm.evaluate_expression("value > VALUE"), Ok(Value::Int(1)));
    assert_eq!(vm.evaluate_expression("value / VALUE"), Ok(Value::Int(3)));
    assert_eq!(vm.evaluate_expression("RAND"), Ok(Value::Int(0)));
    assert_eq!(vm.snapshot(), before);
}

#[test]
fn debugger_mutating_condition_does_not_change_live_state() {
    let mut runtime = vm("@SYSTEM_TITLE\nX = 1\nRETURN\n@MUTATE()\n#FUNCTION\nX = 99\nRETURNF 1\n");
    runtime.configure_debugger(vec![DebugBreakpoint {
        id: 3,
        source: 0,
        line: 2,
        condition: Some("MUTATE() == 1".into()),
        enabled: true,
    }]);
    assert!(matches!(
        runtime.run(100),
        VmEvent::DebugPause {
            reason: DebugPauseReason::Breakpoint,
            breakpoint_id: Some(3),
            ..
        }
    ));
    assert_eq!(runtime.evaluate_expression("X"), Ok(Value::Int(0)));
    runtime.debug_command(DebugCommand::Continue).unwrap();
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
    assert_eq!(runtime.evaluate_expression("X"), Ok(Value::Int(1)));
}

#[test]
fn repl_ignores_mutating_host_waits_without_touching_the_runtime() {
    let mut vm = vm("@SYSTEM_TITLE\nSAVETEXT \"hello\", \"test.txt\"\nRETURN\n");
    assert!(matches!(
        vm.run(100),
        VmEvent::HostRequest {
            request: HostRequest::WriteFile { .. },
            ..
        }
    ));
    let before = vm.snapshot();

    assert!(matches!(
        Vm::restore(vm.program.clone(), before.clone()),
        Err(SnapshotError::Malformed("host request"))
    ));

    assert_eq!(vm.evaluate_expression("1 + 2"), Ok(Value::Int(3)));
    assert_eq!(vm.snapshot(), before);
    assert!(matches!(
        vm.restore_event(),
        Some(VmEvent::HostRequest {
            request: HostRequest::WriteFile { .. },
            ..
        })
    ));
}

#[test]
fn repl_rejects_unknown_variables_and_suspension() {
    let vm = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    assert_eq!(
        vm.evaluate_expression("MISSING + 1").unwrap_err().code,
        "E_REPL_VARIABLE"
    );
    assert_eq!(
        vm.evaluate_expression("CLIENTWIDTH()").unwrap_err().code,
        "E_REPL_SUSPEND"
    );
}
