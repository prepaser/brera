use super::*;
use crate::{HostWait, SaveDocument};

#[test]
fn begin_and_callevent_do_not_execute_excluded_event_groups() {
    for command in ["BEGIN FIRST", "CALLEVENT EVENTFIRST"] {
        for handlers in [
            "@EVENTFIRST\nPRINTSL ESCAPE(1)\nRETURN\n",
            "@EVENTFIRST\nPRINTL representative\nRETURN\n@EVENTFIRST\n#ONLY\nPRINTSL ESCAPE(1)\nRETURN\n@EVENTFIRST\nPRINTL fallback\nRETURN\n",
        ] {
            let mut runtime = vm(&format!("@SYSTEM_TITLE\n{command}\nRETURN\n{handlers}"));
            let mut faulted = false;
            for _ in 0..20 {
                match runtime.run(1_000) {
                    VmEvent::OutputBatch { ops } => assert!(output_text(&ops).is_empty()),
                    VmEvent::Yield => {}
                    VmEvent::Fault { fault } => {
                        assert_eq!(fault.code, "E_CALL_SKIPPED");
                        faulted = true;
                        break;
                    }
                    event => panic!("expected excluded event fault, got {event:?}"),
                }
            }
            assert!(faulted, "{command}");
        }
    }
}

#[test]
fn compatibility_error_line_faults_respect_sif_control_flow() {
    for (line, error) in [
        ("PRINTFORML bad %VALUE", "E_FORM_UNCLOSED"),
        ("PRINTFORMW bad %VALUE", "E_FORM_UNCLOSED"),
        ("VALUE =", "E_EXPR_VALUE"),
        ("VALUE = 1 2", "E_EXPR_TRAILING"),
        ("VALUE = TOSTR(1", "E_EXPR_CALL_PAREN"),
        ("TOTALLY_UNKNOWN", "E_UNKNOWN_COMMAND"),
        ("CONTINUE", "E_CONTINUE"),
        ("BREAK", "E_BREAK"),
        ("PRINTVL 1 + \"\"", "E_VERIFY_BINARY_TYPE"),
        ("PRINTVL ALLSAMES(1, \"x\")", "E_BUILTIN_TYPE"),
        ("PRINTSL 1", "E_PRINT_TYPE"),
        ("PRINTSL TOINT(1)", "E_BUILTIN_TYPE"),
        ("RESULT = \"x\"", "E_VERIFY_ASSIGN_TYPE"),
        ("PRINTVL VARSIZE()", "E_BUILTIN_ARITY"),
        ("PRINTVL !\"x\"", "E_VERIFY_INTEGER_OPERAND_TYPE"),
    ] {
        for condition in 0..=1 {
            let source = format!(
                "#DIM VALUE\n@SYSTEM_TITLE\nSIF {condition}\n{line}\nPRINTL done\nRETURN\n"
            );
            let mut runtime = vm_with_runtime_flags(&source, &[("CompatiErrorLine", 1)]);
            let mut saw_done = false;
            let mut faulted = false;
            for _ in 0..10 {
                match runtime.run(100) {
                    VmEvent::OutputBatch { ops } => saw_done |= output_text(&ops).contains("done"),
                    VmEvent::Fault { fault } => {
                        assert_eq!(fault.code, error);
                        faulted = true;
                        break;
                    }
                    VmEvent::Yield | VmEvent::NeedInput { .. } => {}
                    VmEvent::Halt { .. } => break,
                    event => panic!("unexpected event: {event:?}"),
                }
            }
            assert_eq!((saw_done, faulted), (condition == 0, condition == 1));
        }
    }
}

#[test]
fn compatibility_error_line_keeps_skippable_source_errors_callable() {
    for (line, error) in [
        ("CALLFORM", "E_CALLFORM_ARGS"),
        ("BEGIN UNKNOWN", "E_BEGIN_PHASE"),
        ("CASE 1", "E_CASE"),
    ] {
        let source = format!("@SYSTEM_TITLE\nSIF 0\n{line}\nPRINTL done\nRETURN\n");
        let mut runtime = vm_with_runtime_flags(&source, &[("CompatiErrorLine", 1)]);
        let mut saw_done = false;
        for _ in 0..10 {
            match runtime.run(100) {
                VmEvent::OutputBatch { ops } => saw_done |= output_text(&ops).contains("done"),
                VmEvent::Yield => {}
                VmEvent::Fault { fault } => panic!("skipped source error faulted: {fault:?}"),
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
        }
        assert!(saw_done, "{line} was not skipped");

        let source = format!("@SYSTEM_TITLE\n{line}\nPRINTL done\nRETURN\n");
        let mut runtime = vm_with_runtime_flags(&source, &[("CompatiErrorLine", 1)]);
        let mut faulted = false;
        for _ in 0..10 {
            match runtime.run(100) {
                VmEvent::Fault { fault } => {
                    assert_eq!(fault.code, error);
                    faulted = true;
                    break;
                }
                VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                event => panic!("unexpected event: {event:?}"),
            }
        }
        assert!(faulted, "{line} did not fault when reached");
    }

    let source = "#DIM VALUE\n@SYSTEM_TITLE\nSIF 0\nVALUE = 1　2\nPRINTL done\nRETURN\n";
    let mut runtime = vm_with_runtime_flags(
        source,
        &[("CompatiErrorLine", 1), ("SystemAllowFullSpace", 0)],
    );
    let mut saw_done = false;
    for _ in 0..10 {
        match runtime.run(100) {
            VmEvent::OutputBatch { ops } => saw_done |= output_text(&ops).contains("done"),
            VmEvent::Yield => {}
            VmEvent::Fault { fault } => {
                panic!("full-width source error faulted while skipped: {fault:?}")
            }
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(saw_done);

    let source = "#DIM VALUE\n@SYSTEM_TITLE\nVALUE = 1　2\nPRINTL done\nRETURN\n";
    let mut runtime = vm_with_runtime_flags(
        source,
        &[("CompatiErrorLine", 1), ("SystemAllowFullSpace", 0)],
    );
    let mut faulted = false;
    for _ in 0..10 {
        match runtime.run(100) {
            VmEvent::Fault { fault } => {
                assert!(matches!(
                    fault.code.as_str(),
                    "E_FULLWIDTH_SPACE" | "E_EXPR_TRAILING"
                ));
                faulted = true;
                break;
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(faulted);

    let source = "@SYSTEM_TITLE\nSIF 0\nPRINTVL 1　2\nPRINTL done\nRETURN\n";
    let mut runtime = vm_with_runtime_flags(
        source,
        &[("CompatiErrorLine", 1), ("SystemAllowFullSpace", 0)],
    );
    let mut saw_done = false;
    for _ in 0..10 {
        match runtime.run(100) {
            VmEvent::OutputBatch { ops } => saw_done |= output_text(&ops).contains("done"),
            VmEvent::Yield => {}
            VmEvent::Fault { fault } => panic!("skipped full-width print faulted: {fault:?}"),
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(saw_done);

    let source = "@SYSTEM_TITLE\nPRINTVL 1　2\nPRINTL done\nRETURN\n";
    let mut runtime = vm_with_runtime_flags(
        source,
        &[("CompatiErrorLine", 1), ("SystemAllowFullSpace", 0)],
    );
    let mut faulted = false;
    for _ in 0..10 {
        match runtime.run(100) {
            VmEvent::Fault { fault } => {
                assert!(matches!(
                    fault.code.as_str(),
                    "E_FULLWIDTH_SPACE" | "E_EXPR_TRAILING"
                ));
                faulted = true;
                break;
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(faulted);
}

#[test]
fn compatibility_error_line_invalid_branch_clauses_use_valid_fallbacks() {
    let source = "@SYSTEM_TITLE\nIF 0\nPRINTL no\nELSEIF 1 + \"\"\nPRINTL bad\nELSE\nPRINTL yes\nENDIF\nSELECTCASE 0\nCASE 1 + \"\"\nPRINTL badcase\nCASEELSE\nPRINTL yescase\nENDSELECT\nRETURN\n";
    let mut runtime = vm_with_runtime_flags(source, &[("CompatiErrorLine", 1)]);
    let mut output = String::new();
    for _ in 0..20 {
        match runtime.run(100) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            VmEvent::Fault { fault } => panic!("invalid branch was not skipped: {fault:?}"),
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(output.contains("yes"));
    assert!(output.contains("yescase"));
    assert!(!output.contains("bad"));

    let source = "@SYSTEM_TITLE\nSELECTCASE 0\nCASE 1\nPRINTL one\nCASE 2 + \"\"\nPRINTL badcase\nCASEELSE\nPRINTL yescase\nENDSELECT\nRETURN\n";
    let mut runtime = vm_with_runtime_flags(source, &[("CompatiErrorLine", 1)]);
    let mut output = String::new();
    for _ in 0..20 {
        match runtime.run(100) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            VmEvent::Fault { fault } => panic!("invalid later CASE was not skipped: {fault:?}"),
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(output.contains("yescase"));
    assert!(!output.contains("badcase"));

    let source = "@SYSTEM_TITLE\nSELECTCASE 1\nCASE 1\nPRINTL one\nCASE 2 + \"\"\nPRINTL badcase\nCASEELSE\nPRINTL no\nENDSELECT\nRETURN\n";
    let mut runtime = vm_with_runtime_flags(source, &[("CompatiErrorLine", 1)]);
    let mut output = String::new();
    let mut faulted = false;
    for _ in 0..20 {
        match runtime.run(100) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Fault { fault } => {
                assert_eq!(fault.code, "E_VERIFY_BINARY_TYPE");
                faulted = true;
                break;
            }
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(output.contains("one"));
    assert!(faulted);

    let source = "@SYSTEM_TITLE\nIF 1\nPRINTL yes\nELSEIF 1 + \"\"\nPRINTL bad\nELSE\nPRINTL no\nENDIF\nRETURN\n";
    let mut runtime = vm_with_runtime_flags(source, &[("CompatiErrorLine", 1)]);
    let mut output = String::new();
    let mut faulted = false;
    for _ in 0..20 {
        match runtime.run(100) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Fault { fault } => {
                assert_eq!(fault.code, "E_VERIFY_BINARY_TYPE");
                faulted = true;
                break;
            }
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(output.contains("yes"));
    assert!(faulted);
}

#[test]
fn custom_system_title_starts_with_the_configured_foreground_color() {
    let program = compile_bundle(ProgramBundle {
        project_config: Some(ProjectConfig {
            foreground_color: 0x12_34_56,
            ..ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTL first\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(vm.system_phase, RuntimePhase::Normal);

    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Color {
                    rgb: Some(0x12_34_56)
                },
                OutputOp::Text {
                    text: "first".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn startup_load_label_is_real_console_output() {
    let program = compile_bundle(ProgramBundle {
        project_config: Some(ProjectConfig {
            foreground_color: 0x12_34_56,
            load_label: "Fixture Loading...".into(),
            ..ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTVL LINECOUNT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new_with_load_label(program, true);

    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Color {
                    rgb: Some(0x12_34_56),
                },
                OutputOp::SingleLine {
                    text: "Fixture Loading...".into(),
                },
            ],
        }
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "1".into() }, OutputOp::Newline],
        }
    );
}

#[test]
fn startup_load_label_is_counted_for_game_line_count() {
    let program = compile_bundle(ProgramBundle {
        project_config: Some(ProjectConfig {
            load_label: "Fixture Loading...".into(),
            ..ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nSIF LINECOUNT == 1\nCLEARLINE 1\nPRINTL title\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new_with_load_label(program, true);
    assert!(matches!(
        vm.run(100),
        VmEvent::OutputBatch { ops }
            if ops == vec![OutputOp::SingleLine { text: "Fixture Loading...".into() }]
    ));
    let event = vm.run(100);
    assert!(
        matches!(&event, VmEvent::OutputBatch { ops }
            if output_text(ops).contains("title")
                && ops.iter().any(|op| matches!(op, OutputOp::Clear { lines: 1 }))),
        "{event:?}"
    );
}

#[test]
fn plain_text_newlines_do_not_increment_line_count() {
    let program = compile_bundle(ProgramBundle {
        initial_variables: vec![BundleVariable {
            name: "TEXT".into(),
            indices: Vec::new(),
            value: Some(InitialValue::String("A\nB".into())),
            dimensions: None,
            forbidden: false,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIMS TEXT\n@SYSTEM_TITLE\nPRINTPLAINFORM %TEXT%\nPRINTVL LINECOUNT\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected plain text output");
    };
    assert_eq!(output_text(&ops), "A\nB\n0");
}

#[test]
fn output_preserves_isolated_utf16_units() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTSL CHARATU(\"😀\", 0)\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output");
    };
    assert!(
        ops.iter()
            .any(|op| { matches!(op, OutputOp::Text { text } if text.to_utf16() == [0xd83d]) })
    );
}

#[test]
fn unicode_expression_preserves_surrogate_code_units() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL STRLENSU(UNICODE(0xD800))\nPRINTVL STRLENSU(UNICODE(0xDC00))\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "1\n1");
}

#[test]
fn is_numeric_rejects_signed_exponents() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL ISNUMERIC(\"1e-3\")\nPRINTVL ISNUMERIC(\"1e+3\")\nPRINTVL ISNUMERIC(\"1e3\")\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "0\n0\n1");
}

#[test]
fn renders_and_restores_the_default_title_process() {
    let mut original = default_title_vm("@EVENTFIRST\nINPUT\nRETURN\n", 1);
    let VmEvent::OutputBatch { ops } = original.run(100) else {
        panic!("expected title output");
    };
    let text = output_text(&ops);
    assert!(text.contains("Default title"));
    assert!(text.contains("1.234"));
    assert!(text.contains("Author"));
    assert!(text.contains("(2026)"));
    assert!(text.contains("Details"));
    assert!(text.contains("[0] New game"));
    assert!(text.contains("[1] Load game"));
    assert!(ops.contains(&OutputOp::Rule {
        pattern: Some("=".into())
    }));

    let VmEvent::NeedInput { generation, .. } = original.run(100) else {
        panic!("expected title input");
    };
    let snapshot = original.snapshot();
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    assert!(matches!(
        restored.run(100),
        VmEvent::NeedInput {
            generation: restored_generation,
            ..
        } if restored_generation == generation
    ));
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(restored.run(100), VmEvent::OutputBatch { .. }));
    assert_eq!(restored.data.character_count, 2);
    assert!(matches!(restored.run(100), VmEvent::NeedInput { .. }));
}

#[test]
fn default_title_reprompts_after_an_invalid_number() {
    let mut vm = default_title_vm("@EVENTFIRST\nINPUT\nRETURN\n", 1);
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected title input");
    };
    vm.resume_input(generation, Value::Int(9)).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected invalid-input output");
    };
    assert_eq!(
        ops.iter()
            .filter(|op| {
                matches!(op, OutputOp::Reuse { text } if text.to_string_lossy() == "入力された値が正しくありません")
            })
            .count(),
        1
    );
    assert!(!output_text(&ops).contains("[0] New game"));
    assert!(!output_text(&ops).contains("[1] Load game"));
    let VmEvent::NeedInput {
        generation: retry_generation,
        input_site,
        accept_buttons,
        ..
    } = vm.run(100)
    else {
        panic!("expected title retry input");
    };
    assert_eq!(input_site.as_deref(), Some("system:title-select"));
    assert!(accept_buttons);
    vm.resume_input(retry_generation, Value::Int(0)).unwrap();
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
}

#[test]
fn input_echo_preserves_the_submitted_text_and_only_echoes_accepted_values() {
    let mut input_vm = vm("@SYSTEM_TITLE\nINPUT\nINPUT\nRETURN\n");
    let generation = run_to_input(&mut input_vm);
    assert!(
        input_vm
            .resume_input_with_mouse_echo(generation, Value::String("  +004  "), None, true)
            .is_ok()
    );
    let VmEvent::OutputBatch { ops } = input_vm.run(100) else {
        panic!("expected echoed input output");
    };
    assert_eq!(output_text(&ops), "  +004  ");
    assert_eq!(input_vm.integer_variable("RESULT"), 4);
    let generation = run_to_input(&mut input_vm);
    input_vm
        .resume_input_with_mouse_echo(generation, Value::String("-0"), None, true)
        .unwrap();
    let VmEvent::OutputBatch { ops } = input_vm.run(100) else {
        panic!("expected negative zero echo output");
    };
    assert_eq!(output_text(&ops), "-0");
    assert_eq!(input_vm.integer_variable("RESULT"), 0);

    let mut default_int_vm = vm("@SYSTEM_TITLE\nINPUT 7\nRETURN\n");
    let generation = run_to_input(&mut default_int_vm);
    default_int_vm
        .resume_input_with_mouse_echo(generation, Value::String(""), None, true)
        .unwrap();
    assert_eq!(default_int_vm.integer_variable("RESULT"), 7);
    let VmEvent::OutputBatch { ops } = default_int_vm.run(100) else {
        panic!("expected default echo output");
    };
    assert_eq!(output_text(&ops), "7");

    let mut default_string_vm = vm("@SYSTEM_TITLE\nINPUTS \"fallback\"\nRETURN\n");
    let generation = run_to_input(&mut default_string_vm);
    default_string_vm
        .resume_input_with_mouse_echo(generation, Value::String(""), None, true)
        .unwrap();
    let VmEvent::OutputBatch { ops } = default_string_vm.run(100) else {
        panic!("expected default string echo output");
    };
    assert_eq!(output_text(&ops), "fallback");

    let mut rejection_vm = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let generation = run_to_input(&mut rejection_vm);
    assert!(
        rejection_vm
            .resume_input_with_mouse_echo(generation, Value::String("not-a-number"), None, true)
            .is_err()
    );
    assert!(matches!(rejection_vm.run(100), VmEvent::NeedInput { .. }));
    rejection_vm
        .resume_input_with_mouse_echo(generation, Value::String("0"), None, true)
        .unwrap();
    let VmEvent::OutputBatch { ops } = rejection_vm.run(100) else {
        panic!("expected accepted input output");
    };
    assert_eq!(output_text(&ops), "0");
}

#[test]
fn string_input_default_preserves_isolated_utf16_units() {
    let mut vm =
        vm("#DIMS DEFAULT\n@SYSTEM_TITLE\nDEFAULT = UNICODE(0xD800)\nINPUTS %DEFAULT%\nRETURN\n");
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
    let default_value = vm.snapshot().waiting.unwrap().default_value;
    assert_eq!(
        default_value,
        Some(Value::String(brera_core::EraString::from_utf16([0xd800])))
    );
}

#[test]
fn begin_shop_leaves_the_default_title_load_callback() {
    let mut runtime = default_title_vm(
        "@TITLE_LOADGAME\nBEGIN SHOP\n\
         @SHOW_SHOP\nPRINTL shop\nRETURN\n@USERSHOP\nRETURN\n\
         @SYSTEM_AUTOSAVE\nRETURN\n",
        1,
    );
    let generation = run_to_input(&mut runtime);
    runtime.resume_input(generation, Value::Int(1)).unwrap();
    let mut text = String::new();
    loop {
        match runtime.run(1000) {
            VmEvent::OutputBatch { ops } => text.push_str(&output_text(&ops)),
            VmEvent::NeedInput { .. } => break,
            event => panic!("unexpected shop event: {event:?}"),
        }
    }
    assert!(text.contains("shop"));
    assert!(!text.contains("Default title"));
    assert_eq!(runtime.system_phase, RuntimePhase::Shop);
}

#[test]
fn begin_title_returns_to_the_engine_default_title() {
    let mut vm = default_title_vm("@EVENTFIRST\nBEGIN TITLE\nRETURN\n", 1);
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected title input");
    };
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let mut text = String::new();
    loop {
        match vm.run(100) {
            VmEvent::OutputBatch { ops } => text.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => break,
            event => panic!("unexpected event after BEGIN TITLE: {event:?}"),
        }
    }
    assert!(text.contains("Default title"));
}

#[test]
fn default_title_uses_and_returns_from_custom_load() {
    let mut vm = default_title_vm(
        "@TITLE_LOADGAME\nPRINTL custom load\nRETURN\n@EVENTFIRST\nINPUT\nRETURN\n",
        1,
    );
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected title input");
    };
    vm.resume_input(generation, Value::Int(1)).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected custom load output");
    };
    let text = output_text(&ops);
    assert!(text.contains("custom load"));
    assert!(text.contains("Default title"));
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
}

#[test]
fn alignment_updates_output_and_currentalign() {
    let mut vm = vm("@SYSTEM_TITLE\nALIGNMENT CENTER\nPRINTFORML %CURRENTALIGN()%\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Alignment {
                    value: "CENTER".into()
                },
                OutputOp::Text {
                    text: "CENTER".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn renders_print_image_space_and_rectangle_ops() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINT_IMG \"face\", \"faceb\", 50px, 25, -2px\nPRINT_SPACE 12px\nPRINT_RECT 0, -2px, 30, 40px\nRETURN\n",
    );
    let color = vm.foreground_color;
    let button_color = vm.program.project_config.focus_color;
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Alignment {
                    value: "LEFT".into(),
                },
                OutputOp::Image {
                    source: "face".into(),
                    button_source: Some("faceb".into()),
                    mapping_source: None,
                    width: 50,
                    width_px: true,
                    height: 25,
                    height_px: false,
                    y: -2,
                    y_px: true,
                    alt: "<img src=\"face\">".into(),
                    value: None,
                },
                OutputOp::Space {
                    width: 12,
                    width_px: true,
                },
                OutputOp::Rectangle {
                    x: 0,
                    x_px: false,
                    y: -2,
                    y_px: true,
                    width: 30,
                    width_px: false,
                    height: 40,
                    height_px: true,
                    color,
                    button_color,
                    alt: "<shape type=\"rect\" param=\"0,-2,30,40\">".into(),
                    value: None,
                },
            ],
        }
    );
}

#[test]
fn rejects_invalid_print_shapes_and_image_values() {
    let mut shape = vm("@SYSTEM_TITLE\nPRINT_RECT -1\nRETURN\n");
    assert!(matches!(
        shape.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_PRINT_SHAPE_RANGE"
    ));

    let mut image =
        vm("@SYSTEM_TITLE\nPRINT_IMG \"face\", \"faceb\", \"facem\", \"bad\"\nRETURN\n");
    assert!(matches!(
        image.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_PRINT_IMG_VALUE_TYPE"
    ));
}

#[test]
fn rejects_stale_input() {
    let mut vm = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected input");
    };
    assert!(vm.resume_input(generation + 1, Value::Int(1)).is_err());
    vm.resume_input(generation, Value::Int(1)).unwrap();
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn timed_input_applies_default_and_timeout_message() {
    let mut vm = vm("@SYSTEM_TITLE\nTINPUT 25, 7, 0, \"too late\", 1\nPRINTVL RESULT\nRETURN\n");
    let VmEvent::NeedInput {
        generation,
        timeout_ms,
        display_time_remain,
        timeout_message,
        can_click,
        accept_input,
        ..
    } = vm.run(100)
    else {
        panic!("expected timed input");
    };
    assert_eq!(timeout_ms, Some(25));
    assert!(!display_time_remain);
    assert_eq!(timeout_message.as_deref(), Some("too late"));
    assert!(can_click);
    assert!(accept_input);
    vm.resume_timeout(generation).unwrap();
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "too late".into()
                },
                OutputOp::Newline,
                OutputOp::Text { text: "7".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "7".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn timed_string_input_timeout_echoes_its_default() {
    let mut vm = vm("@SYSTEM_TITLE\nTINPUTS 25, \"fallback\", 0, \"too late\"\nRETURN\n");
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected timed string input");
    };
    vm.resume_timeout(generation).unwrap();
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "too late".into(),
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "fallback".into(),
                },
                OutputOp::Newline,
            ],
        }
    );
}

#[test]
fn button_input_flushes_pending_output_before_waiting() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINT label\nPRINTBUTTON \"choice\", 1\nBINPUT 9\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected flushed button input output");
    };
    assert!(
        ops.iter()
            .any(|op| matches!(op, OutputOp::Text { text } if text.to_string_lossy() == "label"))
    );
    assert!(ops.iter().any(|op| matches!(op, OutputOp::Newline)));
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
}

#[test]
fn zero_duration_timed_waits_do_not_create_timers() {
    let mut wait = vm("@SYSTEM_TITLE\nTWAIT 0, 1\nRETURN\n");
    let VmEvent::NeedInput { timeout_ms, .. } = wait.run(100) else {
        panic!("expected forced TWAIT input");
    };
    assert_eq!(timeout_ms, None);

    let mut input = vm("@SYSTEM_TITLE\nTINPUT 0, 7\nRETURN\n");
    let VmEvent::NeedInput { timeout_ms, .. } = input.run(100) else {
        panic!("expected TINPUT input");
    };
    assert_eq!(timeout_ms, None);
}

#[test]
fn skipped_button_input_still_flushes_pending_output() {
    let mut vm =
        vm("@SYSTEM_TITLE\nSKIPLOG -1\nPRINT before\nBINPUT 9, 0, 1\nPRINTVL RESULT\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected skipped button input output");
    };
    assert_eq!(output_text(&ops), "before\n9");
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn macro_message_skip_is_visible_without_skipping_wait() {
    let mut runtime =
        vm("#DIM SEEN\n@SYSTEM_TITLE\nSEEN = MESSKIP()\nWAIT\nPRINTL after\nRETURN\n");
    runtime.set_macro_message_skip(true);
    let VmEvent::NeedInput {
        stop_messkip,
        generation,
        ..
    } = runtime.run(100)
    else {
        panic!("macro message skip must leave WAIT to the UI");
    };
    assert_eq!(stop_messkip, None);
    assert_eq!(runtime.integer_variable("SEEN"), 1);
    assert!(!runtime.message_skip);
    assert!(runtime.macro_message_skip);

    runtime
        .resume_input(generation, Value::Int(0))
        .expect("resume WAIT");
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["after"])
        }
    );
    assert!(!runtime.macro_message_skip);
}

#[test]
fn game_skip_off_clears_macro_state_and_notifies_the_next_wait() {
    let mut runtime = vm("@SYSTEM_TITLE\nSKIPLOG 0\nWAIT\nRETURN\n");
    runtime.set_macro_message_skip(true);
    let VmEvent::NeedInput { stop_messkip, .. } = runtime.run(100) else {
        panic!("expected WAIT after SKIPLOG 0");
    };
    assert_eq!(stop_messkip, Some(true));
    assert!(!runtime.message_skip);
    assert!(!runtime.macro_message_skip);
}

#[test]
fn raw_game_skip_still_skips_wait() {
    let mut runtime =
        vm("#DIM SEEN\n@SYSTEM_TITLE\nSKIPLOG 1\nWAIT\nSEEN = MESSKIP()\nPRINTVL SEEN\nRETURN\n");
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"])
        }
    );
}

#[test]
fn timed_input_display_remain_is_real_output() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINT prompt\nTINPUT 10000, 7\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "prompt".into(),
                },
                OutputOp::Newline,
                OutputOp::SingleLine {
                    text: "Remaining 10.0".into(),
                },
            ],
        }
    );
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
    assert_eq!(vm.line_count, 2);
}

#[test]
fn timed_input_manual_submission_keeps_countdown_line() {
    let mut vm = vm("@SYSTEM_TITLE\nTINPUT 10000, 7\nPRINTVL RESULT\nRETURN\n");
    let generation = run_to_input(&mut vm);
    vm.resume_input(generation, Value::Int(3)).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output after manual timed input");
    };
    assert!(!ops.iter().any(|op| matches!(op, OutputOp::Clear { .. })));
    assert_eq!(vm.line_count, 2);
}

#[test]
fn timed_input_timeout_replaces_countdown_without_duplicate_message() {
    let mut vm = vm("@SYSTEM_TITLE\nTINPUT 10000, 7, 1, \"too late\"\nPRINTVL RESULT\nRETURN\n");
    let generation = run_to_input(&mut vm);
    vm.resume_timeout(generation).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output after timed input timeout");
    };
    assert_eq!(
        ops.iter()
            .filter(|op| matches!(op, OutputOp::Clear { lines: 1 }))
            .count(),
        1
    );
    assert_eq!(
        ops.iter()
            .filter(|op| matches!(op, OutputOp::SingleLine { text } if text.to_string_lossy() == "too late"))
            .count(),
        1
    );
    assert!(!ops.iter().any(|op| {
        matches!(op, OutputOp::SingleLine { text } if text.to_string_lossy() == "Remaining 10.0")
    }));
    assert_eq!(
        ops.iter()
            .filter(|op| matches!(op, OutputOp::Text { text } if text.to_string_lossy() == "7"))
            .count(),
        2
    );
}

#[test]
fn timed_input_timeout_without_message_removes_countdown_line() {
    let mut vm = vm("@SYSTEM_TITLE\nTINPUT 10000, 7, 1, \"\"\nPRINTVL RESULT\nRETURN\n");
    let generation = run_to_input(&mut vm);
    vm.resume_timeout(generation).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output after timed input timeout");
    };
    assert!(
        ops.iter()
            .any(|op| matches!(op, OutputOp::Clear { lines: 1 }))
    );
    assert!(
        !ops.iter()
            .any(|op| matches!(op, OutputOp::SingleLine { .. }))
    );
    assert_eq!(
        ops,
        vec![
            OutputOp::Clear { lines: 1 },
            OutputOp::Text { text: "7".into() },
            OutputOp::Newline,
            OutputOp::Text { text: "7".into() },
            OutputOp::Newline,
        ]
    );
}

#[test]
fn timed_input_countdown_inherits_current_console_style() {
    let mut vm = vm("@SYSTEM_TITLE\nSETCOLOR 1, 2, 3\nPRINT prompt\nTINPUT 10000, 7\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected styled countdown output");
    };
    assert_eq!(
        ops,
        vec![
            OutputOp::Color {
                rgb: Some(0x01_02_03)
            },
            OutputOp::Text {
                text: "prompt".into(),
            },
            OutputOp::Newline,
            OutputOp::SingleLine {
                text: "Remaining 10.0".into(),
            },
        ]
    );
}

#[test]
fn skipdisp_suppresses_prints_except_noskip_regions() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTL first\nSKIPDISP 1\nPRINTL hidden\nNOSKIP\nPRINTL forced\nENDNOSKIP\nSKIPDISP 0\nPRINTL last\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "first".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "forced".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "last".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn system_boundary_resets_style_but_keeps_background() {
    for command in ["BEGIN", "FORCE_BEGIN"] {
        let mut vm = vm(&format!(
            "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\nSETCOLOR 1, 2, 3\nSETBGCOLOR 4, 5, 6\nALIGNMENT RIGHT\nFONTBOLD\n{command} AFTERTRAIN\n@EVENTEND\nPRINTL after\nPRINTFORML %CURRENTALIGN()%/{{GETSTYLE()}}\nRETURN\n"
        ));
        let VmEvent::OutputBatch { ops } = vm.run(100) else {
            panic!("expected style-transition output");
        };
        assert_eq!(output_text(&ops), "after\nLEFT/0");
        assert_eq!(vm.background_color, 0x04_05_06);
        assert_eq!(
            vm.foreground_color,
            vm.program.project_config.foreground_color
        );
        assert_eq!(vm.font_style, 0);
    }
}

#[test]
fn save_menu_rejects_header_response_for_a_selected_slot() {
    let mut runtime = vm("@SYSTEM_TITLE\nSAVEGAME\nRETURN\n");
    let document = runtime.save_document("slot".into()).unwrap();
    let VmEvent::HostRequest {
        id,
        request: HostRequest::ReadSaveHeader { .. },
    } = runtime.run(1_000)
    else {
        panic!("expected save header request");
    };
    runtime.save_game.as_mut().unwrap().selected = Some(0);
    let fault = runtime
        .resume_host(
            id,
            HostResponse::SaveData {
                document: Some(document),
            },
        )
        .unwrap_err();
    assert_eq!(fault.code, "E_SAVEGAME_STATE");
}

#[test]
fn save_menu_does_not_overwrite_an_unreadable_slot() {
    let mut runtime = vm("@SYSTEM_TITLE\nSAVEGAME\nRETURN\n");
    loop {
        match runtime.run(1_000) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::ReadSaveHeader { path, .. },
            } => {
                let response = if path.ends_with("save00.sav") {
                    HostResponse::Error {
                        message: "read failed".into(),
                    }
                } else {
                    HostResponse::SaveData { document: None }
                };
                runtime.resume_host(id, response).unwrap();
            }
            VmEvent::NeedInput { generation, .. } => {
                runtime.resume_input(generation, Value::Int(0)).unwrap();
                break;
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected save menu event: {event:?}"),
        }
    }
    loop {
        match runtime.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unreadable slot must return to the menu: {event:?}"),
        }
    }
}

fn read_menu(
    runtime: &mut Vm,
    document: Option<&SaveDocument>,
) -> (u64, Vec<(String, Option<u32>)>, String) {
    let mut headers = Vec::new();
    let mut output = String::new();
    for _ in 0..200 {
        match runtime.run(1_000) {
            VmEvent::HostRequest {
                id,
                request:
                    HostRequest::ReadSaveHeader {
                        path,
                        scan_remaining,
                    },
            } => {
                let saved = matches!(path.as_str(), "save25.sav" | "save26.sav");
                headers.push((path, scan_remaining));
                runtime
                    .resume_host(
                        id,
                        HostResponse::SaveData {
                            document: document.filter(|_| saved).cloned(),
                        },
                    )
                    .unwrap();
            }
            VmEvent::NeedInput { generation, .. } => return (generation, headers, output),
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            event => panic!("unexpected save menu event: {event:?}"),
        }
    }
    panic!("save menu did not suspend");
}

#[test]
fn load_menu_reads_one_page_and_recovers_after_an_incompatible_slot() {
    let mut runtime = default_title_vm(
        "#DIMS SAVEDATA MYCOUNT, 2\n@EVENTLOAD\nPRINTL eventload\nRETURN\n@SHOW_SHOP\nPRINTL shop\nINPUT\nRETURN\n@USERSHOP\nRETURN\n",
        40,
    );
    let value = runtime.variable_ids["MYCOUNT"];
    runtime.set_internal(value, vec![1], Value::String("OK"));
    let good = runtime.save_document("good".into()).unwrap();
    let mut bad = good.clone();
    bad.variables
        .iter_mut()
        .find(|entry| entry.key == "MYCOUNT")
        .unwrap()
        .value = SavePayload::IntArray {
        dimensions: vec![2],
        values: vec![0, 42],
    };
    runtime.set_internal(value, vec![1], Value::String("unsaved"));

    let title = run_to_input(&mut runtime);
    runtime.resume_input(title, Value::Int(1)).unwrap();
    let (first, headers, _) = read_menu(&mut runtime, Some(&good));
    assert_eq!(headers.len(), 21);
    for (slot, (path, remaining)) in headers.iter().take(20).enumerate() {
        assert_eq!(path, &format!("save{slot:02}.sav"));
        assert_eq!(*remaining, Some(20 - slot as u32));
    }
    assert_eq!(headers[20], ("save99.sav".into(), Some(0)));

    runtime.resume_input(first, Value::Int(20)).unwrap();
    let (page, headers, _) = read_menu(&mut runtime, Some(&good));
    assert_eq!(headers.len(), 20);
    for (offset, (path, remaining)) in headers.iter().enumerate() {
        assert_eq!(path, &format!("save{:02}.sav", offset + 20));
        assert_eq!(*remaining, Some(19 - offset as u32));
    }
    runtime.resume_input(page, Value::Int(25)).unwrap();
    let VmEvent::HostRequest {
        id,
        request: HostRequest::ReadSaveData { path },
    } = runtime.run(1_000)
    else {
        panic!("expected selected slot read");
    };
    assert_eq!(path, "save25.sav");
    runtime
        .resume_host(
            id,
            HostResponse::SaveData {
                document: Some(bad),
            },
        )
        .unwrap();
    let (retry, headers, message) = read_menu(&mut runtime, Some(&good));
    assert!(headers.is_empty());
    assert!(message.contains("MYCOUNT"));
    assert_eq!(runtime.get(value, &[1]), &Value::String("unsaved"));

    runtime.resume_input(retry, Value::Int(26)).unwrap();
    let VmEvent::HostRequest {
        id,
        request: HostRequest::ReadSaveData { path },
    } = runtime.run(1_000)
    else {
        panic!("expected second selected slot read");
    };
    assert_eq!(path, "save26.sav");
    runtime
        .resume_host(
            id,
            HostResponse::SaveData {
                document: Some(good),
            },
        )
        .unwrap();
    let (_, _, output) = read_menu(&mut runtime, None);
    assert!(output.contains("eventload"));
    assert!(output.contains("shop"));
    assert_eq!(runtime.get(value, &[1]), &Value::String("OK"));
}

#[test]
fn save_menu_checks_occupied_slots_after_page_navigation() {
    let mut runtime = default_title_vm("@SYSTEM_TITLE\nSAVEGAME\nRETURN\n", 40);
    let document = runtime.save_document("occupied".into()).unwrap();
    let (first, headers, _) = read_menu(&mut runtime, Some(&document));
    assert_eq!(headers.len(), 20);
    assert_eq!(headers[19].1, Some(0));
    assert_eq!(
        runtime
            .resume_input(first, Value::Int(25))
            .unwrap_err()
            .code,
        "E_BINPUT_VALUE"
    );
    runtime.resume_input(first, Value::Int(20)).unwrap();
    let VmEvent::HostRequest {
        id,
        request:
            HostRequest::ReadSaveHeader {
                path,
                scan_remaining,
            },
    } = runtime.run(1_000)
    else {
        panic!("expected page header");
    };
    assert_eq!((path.as_str(), scan_remaining), ("save20.sav", Some(19)));
    let snapshot = runtime.snapshot();
    for legacy in [false, true] {
        let mut saved = snapshot.clone();
        if legacy {
            let Some(HostWait {
                request: HostRequest::ReadSaveHeader { scan_remaining, .. },
                ..
            }) = saved.host_wait.as_mut()
            else {
                panic!("expected saved header request");
            };
            *scan_remaining = None;
        }
        let mut restored = Vm::restore(runtime.program.clone(), saved).unwrap();
        restored
            .resume_host(id, HostResponse::SaveData { document: None })
            .unwrap();
        let (page, headers, _) = read_menu(&mut restored, Some(&document));
        assert_eq!(headers.len(), 19);
        assert_eq!(headers[0].0, "save21.sav");
        restored.resume_input(page, Value::Int(25)).unwrap();
        let (confirm, headers, output) = read_menu(&mut restored, Some(&document));
        assert!(headers.is_empty());
        assert!(output.contains("上書き"));
        restored.resume_input(confirm, Value::Int(1)).unwrap();
        let (page, _, _) = read_menu(&mut restored, Some(&document));
        restored.resume_input(page, Value::Int(0)).unwrap();
        let (_, headers, _) = read_menu(&mut restored, Some(&document));
        assert_eq!(headers.len(), 20);
    }
}

#[test]
fn custom_system_title_reentry_is_save_capable() {
    let mut vm = vm(
        "#DIM R18_STAGE\n@SYSTEM_TITLE\nIF R18_STAGE == 0\nR18_STAGE=1\nBEGIN FIRST\nENDIF\nSAVEGAME\nRETURN\n@EVENTFIRST\nBEGIN TITLE\n",
    );
    assert!(matches!(
        vm.run(1_000),
        VmEvent::HostRequest {
            request: HostRequest::ReadSaveHeader { .. },
            ..
        }
    ));
    assert_eq!(vm.system_phase, RuntimePhase::Normal);
}

#[test]
fn resetdata_resets_style_state_without_resetting_background() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nSETBGCOLOR 4, 5, 6\nFONTBOLD\nRESETDATA\nPRINTVL GETSTYLE()\nPRINTVL GETBGCOLOR()\nFONTITALIC\nPRINTVL GETSTYLE()\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected reset-style output");
    };
    assert_eq!(output_text(&ops), "0\n263430\n2");
}

#[test]
fn system_boundary_discards_suppression_state() {
    let mut vm = vm(
        "#DIM SIDE\n@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\nNOSKIP\nBEGIN AFTERTRAIN\nENDNOSKIP\nRETURN\n@EVENTEND\nSKIPDISP 1\nPRINTFORML hidden={TOUCH()}\nSKIPDISP 0\nPRINTVL SIDE\nPRINTL after\nRETURN\n@TOUCH\n#FUNCTION\nSIDE += 1\nRETURNF SIDE\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["0", "after"]),
        }
    );
}

#[test]
fn train_boundary_preserves_effective_suppression() {
    for noskip in [false, true] {
        let open = if noskip { "NOSKIP\n" } else { "" };
        let close = if noskip { "ENDNOSKIP\n" } else { "" };
        let mut vm = vm(&format!(
            "@SYSTEM_TITLE\nSKIPDISP 1\n{open}BEGIN TRAIN\n{close}RETURN\n@EVENTTRAIN\nRETURN\n@SHOW_STATUS\nPRINTL visible\nRETURN\n@SHOW_USERCOM\nRETURN\n@USERCOM\nRETURN\n"
        ));
        let mut output = Vec::new();
        let mut waiting = false;
        for _ in 0..100 {
            match vm.run(1_000) {
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Yield => {}
                VmEvent::NeedInput { .. } => {
                    waiting = true;
                    break;
                }
                event => panic!("unexpected train event: {event:?}"),
            }
        }
        assert!(waiting);
        assert_eq!(output_text(&output).contains("visible"), noskip);
    }
}

#[test]
fn train_accepts_an_explicit_empty_csv_name() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        initial_variables: vec![BundleVariable {
            name: "TRAINNAME".into(),
            indices: vec![0],
            value: Some(InitialValue::String(String::new())),
            dimensions: None,
            forbidden: false,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM CALLS\n\
                   @SYSTEM_TITLE\n\
                   BEGIN TRAIN\n\
                   @EVENTTRAIN\n\
                   RETURN\n\
                   @SHOW_STATUS\n\
                   RETURN\n\
                   @COM_ABLE0\n\
                   CALLS += 1\n\
                   RETURN 1\n\
                   @SHOW_USERCOM\n\
                   RETURN\n\
                   @USERCOM\n\
                   RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let mut waiting = false;
    for _ in 0..100 {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => {
                waiting = true;
                break;
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected train event: {event:?}"),
        }
    }
    assert!(waiting);
    assert_eq!(vm.integer_variable("CALLS"), 1);
}

#[test]
fn print_shopitem_renders_an_explicit_empty_csv_name() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(ProjectConfig {
            auto_save: false,
            ..ProjectConfig::default()
        }),
        initial_variables: vec![
            BundleVariable {
                name: "ITEMNAME".into(),
                indices: vec![0],
                value: Some(InitialValue::String(String::new())),
                dimensions: None,
                forbidden: false,
            },
            BundleVariable {
                name: "ITEMSALES".into(),
                indices: vec![0],
                value: Some(InitialValue::Int(1)),
                dimensions: None,
                forbidden: false,
            },
            BundleVariable {
                name: "ITEMPRICE".into(),
                indices: vec![0],
                value: Some(InitialValue::Int(30)),
                dimensions: None,
                forbidden: false,
            },
        ],
        index_names: vec![IndexName {
            variable: "ITEM".into(),
            dimension: 0,
            name: "ALIAS".into(),
            index: 0,
            source: "Item.als".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\n\
                   BEGIN SHOP\n\
                   @SHOW_SHOP\n\
                   PRINT_SHOPITEM\n\
                   RETURN\n\
                   @USERSHOP\n\
                   RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let mut output = Vec::new();
    for _ in 0..100 {
        match vm.run(1_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => break,
            event => panic!("unexpected shop event: {event:?}"),
        }
    }
    let text = output_text(&output);
    assert!(text.contains("[0] ($30)"), "{text}");
    assert!(!text.contains("ALIAS"), "{text}");
}

#[test]
fn begin_shop_purchases_items_and_runs_eventbuy() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(ProjectConfig {
            auto_save: false,
            ..ProjectConfig::default()
        }),
        initial_variables: vec![
            BundleVariable {
                name: "MONEY".into(),
                indices: Vec::new(),
                value: Some(InitialValue::Int(100)),
                dimensions: None,
                forbidden: false,
            },
            BundleVariable {
                name: "ITEMSALES".into(),
                indices: vec![0],
                value: Some(InitialValue::Int(1)),
                dimensions: None,
                forbidden: false,
            },
            BundleVariable {
                name: "ITEMPRICE".into(),
                indices: vec![0],
                value: Some(InitialValue::Int(30)),
                dimensions: None,
                forbidden: false,
            },
        ],
        index_names: vec![IndexName {
            variable: "ITEM".into(),
            dimension: 0,
            name: "APPLE".into(),
            index: 0,
            source: "Item.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\n\
                       BEGIN SHOP\n\
                       @SHOW_SHOP\n\
                       PRINTL shop\n\
                       RETURN\n\
                       @EVENTBUY\n\
                       PRINTFORM bought:{BOUGHT}\n\
                       RETURN\n\
                       @USERSHOP\n\
                       RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let generation = loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected shop event: {event:?}"),
        }
    };
    vm.resume_input(generation, Value::Int(0)).unwrap();
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected shop event: {event:?}"),
        }
    }
    assert_eq!(vm.integer_variable("MONEY"), 70);
    assert_eq!(vm.integer_variable("BOUGHT"), 0);
    let item = vm.variable_ids["ITEM"];
    assert_eq!(vm.get(item, &[0]), &Value::Int(1));
}

#[test]
fn begin_shop_allows_sold_items_without_item_names() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(ProjectConfig {
            auto_save: false,
            ..ProjectConfig::default()
        }),
        initial_variables: vec![BundleVariable {
            name: "ITEMSALES".into(),
            indices: vec![81],
            value: Some(InitialValue::Int(1)),
            dimensions: None,
            forbidden: false,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM HANDLED\n\
                   @SYSTEM_TITLE\n\
                   BEGIN SHOP\n\
                   @SHOW_SHOP\n\
                   RETURN\n\
                   @EVENTBUY\n\
                   HANDLED = BOUGHT\n\
                   RETURN\n\
                   @USERSHOP\n\
                   RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let generation = loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected shop event: {event:?}"),
        }
    };
    vm.resume_input(generation, Value::Int(81)).unwrap();
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected EVENTBUY event: {event:?}"),
        }
    }
    assert_eq!(vm.integer_variable("HANDLED"), 81);
}

#[test]
fn begin_shop_keeps_defined_unsold_items_out_of_usershop() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(ProjectConfig {
            auto_save: false,
            ..ProjectConfig::default()
        }),
        index_names: vec![IndexName {
            variable: "ITEM".into(),
            dimension: 0,
            name: "APPLE".into(),
            index: 81,
            source: "Item.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM HANDLED\n\
                   @SYSTEM_TITLE\n\
                   BEGIN SHOP\n\
                   @SHOW_SHOP\n\
                   RETURN\n\
                   @USERSHOP\n\
                   HANDLED = RESULT\n\
                   RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let generation = loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected shop event: {event:?}"),
        }
    };
    vm.resume_input(generation, Value::Int(81)).unwrap();
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected unsold-item event: {event:?}"),
        }
    }
    assert_eq!(vm.integer_variable("HANDLED"), 0);
}

#[test]
fn begin_shop_autosaves_slot_99_before_rendering() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\n\
                       BEGIN FIRST\n\
                       @EVENTFIRST\n\
                       BEGIN SHOP\n\
                       @SAVEINFO\n\
                       SAVEDATA_TEXT += \"summary\"\n\
                       RETURN\n\
                       @SHOW_SHOP\n\
                       PRINTL shop\n\
                       RETURN\n\
                       @USERSHOP\n\
                       RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let (id, request) = loop {
        match vm.run(1_000) {
            VmEvent::HostRequest { id, request } => break (id, request),
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected shop autosave event: {event:?}"),
        }
    };
    assert_eq!(request, HostRequest::Clock);
    vm.resume_host(
        id,
        HostResponse::Clock {
            packed: 0,
            text: "2030/01/02 03:04:05".into(),
            milliseconds: 0,
        },
    )
    .unwrap();
    let (id, request) = loop {
        match vm.run(1_000) {
            VmEvent::HostRequest { id, request } => break (id, request),
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected shop autosave event: {event:?}"),
        }
    };
    let HostRequest::WriteSaveData {
        path,
        document,
        binary,
        compressed,
        utf8,
    } = request
    else {
        panic!("expected autosave write");
    };
    assert_eq!(path, "save99.sav");
    assert!(!binary);
    assert!(!compressed);
    assert!(utf8);
    assert_eq!(document.description, "2030/01/02 03:04:05 summary");
    vm.resume_host(id, HostResponse::Unit).unwrap();
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected shop event after autosave: {event:?}"),
        }
    }
}

#[test]
fn loaddata_abandons_the_outer_saveinfo_task() {
    let config = ProjectConfig {
        auto_save: false,
        save_data_count: 2,
        ..ProjectConfig::default()
    };
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\n\
                   MONEY = 123\n\
                   SAVEDATA 0, \"seed\"\n\
                   MONEY = 999\n\
                   BEGIN SHOP\n\
                   @EVENTSHOP\n\
                   SAVEGAME\n\
                   PRINTL saved-return\n\
                   RETURN\n\
                   @SAVEINFO\n\
                   LOADDATA 0\n\
                   @SYSTEM_LOADEND\n\
                   PRINTL loadend\n\
                   MONEY = 456\n\
                   RETURN\n\
                   @SHOW_SHOP\n\
                   INPUT\n\
                   RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut runtime = Vm::new(program);
    let mut seed = None;
    let mut selected = false;
    let mut output = String::new();
    for _ in 0..64 {
        match runtime.run(1_000) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::WriteSaveData { path, document, .. },
            } => {
                assert_eq!(path, "save00.sav", "unexpected save write");
                seed = Some((*document).clone());
                runtime.resume_host(id, HostResponse::Unit).unwrap();
            }
            VmEvent::HostRequest {
                id,
                request:
                    HostRequest::ReadSaveData { path } | HostRequest::ReadSaveHeader { path, .. },
            } => {
                let document = if path == "save00.sav" {
                    seed.clone()
                } else {
                    assert_eq!(path, "save01.sav");
                    None
                };
                runtime
                    .resume_host(id, HostResponse::SaveData { document })
                    .unwrap();
            }
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => runtime
                .resume_host(
                    id,
                    HostResponse::Clock {
                        packed: 0,
                        text: "2030/01/02 03:04:05".into(),
                        milliseconds: 0,
                    },
                )
                .unwrap(),
            VmEvent::NeedInput {
                generation,
                input_site,
                ..
            } => match input_site.as_deref() {
                Some("system:save-select") => {
                    assert!(!selected);
                    selected = true;
                    runtime.resume_input(generation, Value::Int(1)).unwrap();
                }
                Some(site) if site.starts_with("script:") => {
                    runtime.resume_input(generation, Value::Int(0)).unwrap();
                    break;
                }
                site => panic!("unexpected input site: {site:?}"),
            },
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            event => panic!("unexpected save/load event: {event:?}"),
        }
    }
    assert!(selected);
    assert!(runtime.save_game.is_none());
    assert!(output.contains("loadend"));
    assert!(!output.contains("saved-return"));
}

#[test]
fn usershop_begin_shop_does_not_autosave_again() {
    let mut runtime = vm("@SYSTEM_TITLE\nBEGIN FIRST\n\
                       @EVENTFIRST\nBEGIN SHOP\n\
                       @EVENTSHOP\nRETURN\n\
                       @SYSTEM_AUTOSAVE\nPRINTL auto\nRETURN\n\
                       @SHOW_SHOP\nPRINTL menu\nRETURN\n\
                       @USERSHOP\nPRINTL user\nBEGIN SHOP\n");
    let mut output = Vec::new();
    let generation = loop {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::Yield => {}
            event => panic!("unexpected initial shop event: {event:?}"),
        }
    };
    runtime.resume_input(generation, Value::Int(100)).unwrap();
    loop {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::NeedInput { .. } => break,
            VmEvent::Yield => {}
            event => panic!("unexpected USERSHOP event: {event:?}"),
        }
    }
    assert_eq!(output, text_lines(&["auto", "menu", "user", "menu"]));
}

#[test]
fn begin_ablup_retries_missing_commands_and_runs_selected_command() {
    let mut vm = vm("#DIM DONE\n\
             @SYSTEM_TITLE\n\
             CALL ABLUP1, 37\n\
             BEGIN ABLUP\n\
             @SHOW_JUEL\n\
             PRINTL juel\n\
             RETURN\n\
             @SHOW_ABLUP_SELECT\n\
             PRINTL select\n\
             RETURN\n\
             @ABLUP1, ARG = 1\n\
             DONE = ARG\n\
             PRINTL raised\n\
             RETURN\n\
             @USERABLUP\n\
             RETURN\n");
    let generation = loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected ABLUP event: {event:?}"),
        }
    };
    vm.resume_input(generation, Value::Int(2)).unwrap();
    let generation = loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { generation, .. } => break generation,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected ABLUP retry event: {event:?}"),
        }
    };
    let snapshot = vm.snapshot();
    assert!(snapshot.ablup_task.is_some());
    let mut vm = Vm::restore(vm.program.clone(), snapshot).unwrap();
    vm.resume_input(generation, Value::Int(1)).unwrap();
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected ABLUP command event: {event:?}"),
        }
    }
    assert_eq!(vm.integer_variable("DONE"), 37);
}

#[test]
fn calltrain_batch_is_consumed_by_begin_train() {
    let mut vm = vm("#DIMS TRAINNAME, 10\n\
             #DIM SELECTCOM, 4\n\
             @SYSTEM_TITLE\n\
             TRAINNAME:7 = \"SEVEN\"\n\
             TRAINNAME:9 = \"NINE\"\n\
             SELECTCOM:1 = 7\n\
             SELECTCOM:2 = 9\n\
             CALLTRAIN 2\n\
             BEGIN TRAIN\n\
             @EVENTTRAIN\n\
             RETURN\n\
             @SHOW_STATUS\n\
             PRINTL hidden-status\n\
             RETURN\n\
             @COM_ABLE7\n\
             RETURN 1\n\
             @COM_ABLE9\n\
             RETURN 1\n\
             @SHOW_USERCOM\n\
             PRINTL hidden-user\n\
             RETURN\n\
             @USERCOM\n\
             RETURN\n\
             @COM7\n\
             PRINTL command-seven\n\
             RETURN 0\n\
             @COM9\n\
             PRINTL command-nine\n\
             RETURN 0\n\
             @CALLTRAINEND\n\
             PRINTL batch-end\n\
             RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(2_000) else {
        panic!("expected continuous training output");
    };
    let text = output_text(&ops);
    assert_eq!(text.matches("hidden-status").count(), 1);
    assert_eq!(text.matches("hidden-user").count(), 1);
    assert!(text.contains("command-seven"));
    assert!(text.contains("command-nine"));
    assert!(text.contains("batch-end"));
    let first = text
        .find("＜コマンド連続実行：1/2＞")
        .expect("first progress message");
    let second = text
        .find("＜コマンド連続実行：2/2＞")
        .expect("second progress message");
    assert!(first < second, "progress messages are out of order: {text}");
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
    assert_eq!(vm.train_control, super::TrainControl::default());
}

#[test]
fn calltrain_disabled_command_falls_back_to_usercom() {
    let mut vm = vm("#DIMS TRAINNAME, 2\n\
             #DIM SELECTCOM, 2\n\
             @SYSTEM_TITLE\n\
             TRAINNAME:0 = \"TARGET\"\n\
             SELECTCOM:1 = 7\n\
             CALLTRAIN 1\n\
             BEGIN TRAIN\n\
             @EVENTTRAIN\n\
             RETURN\n\
             @SHOW_STATUS\n\
             RETURN\n\
             @COM_ABLE7\n\
             RETURN 0\n\
             @SHOW_USERCOM\n\
             RETURN\n\
             @USERCOM\n\
             PRINTL user\n\
             PRINTVL RESULT\n\
             RETURN\n\
             @CALLTRAINEND\n\
             PRINTL done\n\
             RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(2_000) else {
        panic!("expected USERCOM output");
    };
    let text = output_text(&ops);
    assert!(text.contains("＜コマンド連続実行：1/1＞"), "{text}");
    let failure = text
        .find("コマンドを実行できませんでした")
        .expect("disabled command message");
    let user = text.find("user\n7").expect("USERCOM output");
    assert!(
        failure < user,
        "failure message must precede USERCOM: {text}"
    );
    assert!(text.contains("user\n7"), "{text}");
    assert!(text.contains("done"), "{text}");
    assert!(!text.contains("E_CALLTRAIN_COMMAND"), "{text}");
}

#[test]
fn default_color_prints_restore_the_active_color() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nSETCOLOR 1, 2, 3\nPRINTDL normal\nPRINTSINGLEFORMSD \"single\"\nPRINTL active\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Color {
                    rgb: Some(0x01_02_03)
                },
                OutputOp::Color {
                    rgb: Some(0xc0_c0_c0)
                },
                OutputOp::Text {
                    text: "normal".into()
                },
                OutputOp::Newline,
                OutputOp::Color {
                    rgb: Some(0x01_02_03)
                },
                OutputOp::Color {
                    rgb: Some(0xc0_c0_c0)
                },
                OutputOp::SingleLine {
                    text: "single".into()
                },
                OutputOp::Color {
                    rgb: Some(0x01_02_03)
                },
                OutputOp::Text {
                    text: "active".into()
                },
                OutputOp::Newline,
            ]
        }
    );
    assert_eq!(vm.foreground_color, 0x01_02_03);
}

#[test]
fn throws_formed_runtime_faults() {
    let mut vm = vm("@SYSTEM_TITLE\nX = 3\nTHROW invalid value {X}\nRETURN\n");
    let VmEvent::Fault { fault } = vm.run(100) else {
        panic!("expected runtime fault");
    };
    assert_eq!(fault.code, "E_THROW");
    assert_eq!(fault.message.as_ref(), "invalid value 3");
    assert_eq!(fault.function.as_deref(), Some("SYSTEM_TITLE"));
    assert_eq!(fault.frames[0].0, "SYSTEM_TITLE");
}

#[test]
fn formats_form_fields_by_encoded_byte_count() {
    let mut vm = vm(
        "#DIMS LABEL = \"한글\"\n@SYSTEM_TITLE\nPRINTFORML [%LABEL, 8, LEFT%][{3, 4}][%\"é\", 3, LEFT%][%\"ｶ\", 3%]\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "[한글      ][   3][é ][  ｶ]".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn bounds_malicious_form_widths() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTFORML [%\"x\", 9223372036854775807%]\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops).len(), super::MAX_TEXT_WIDTH + 2);
    assert!(output_text(&ops).starts_with('['));
    assert!(output_text(&ops).ends_with(']'));
}

#[test]
fn bounds_malicious_print_c_lengths() {
    let mut vm = vm("@SYSTEM_TITLE\nRETURN\n");
    std::sync::Arc::make_mut(&mut vm.program)
        .project_config
        .print_c_length = i64::MAX;
    assert_eq!(
        vm.print_c_era_text("x".into(), true).to_utf16().len(),
        super::MAX_TEXT_WIDTH
    );
    assert_eq!(
        vm.print_c_era_text("x".into(), false).to_utf16().len(),
        super::MAX_TEXT_WIDTH
    );
}

#[test]
fn print_c_pads_wide_symbols_without_changing_column_length() {
    let mut vm = vm("@SYSTEM_TITLE\nRETURN\n");
    std::sync::Arc::make_mut(&mut vm.program)
        .project_config
        .print_c_length = 25;
    for (text, right, padding) in [
        ("ｶﾞ", true, 23),
        ("ﾊﾟ", false, 23),
        ("ＡＢ ＣＤＥ ＦＧ[001]", true, 4),
        ("Ａ―Ｂ―![002]", true, 11),
        ("ＡＢＣ ＤＥＦ[003]", true, 7),
        ("[004] - ＡＢ ＣＤ·ＥＦ", false, 2),
        ("[005] - ＡＢＣＤＥ", false, 7),
    ] {
        let padded = vm.print_c_era_text(text.into(), right);
        let expected = if right {
            format!("{}{text}", " ".repeat(padding))
        } else {
            format!("{text}{}", " ".repeat(padding))
        };
        assert_eq!(padded, expected.into());
        assert_eq!(
            crate::text::column_display_width(&padded.to_string_lossy()),
            25
        );
    }
    let long = "[ 6] ＡＢＣＤＥ(1Ｆ8000Ｇ)";
    assert_eq!(
        vm.print_c_era_text(long.into(), false).to_string_lossy(),
        long
    );
    assert_eq!(crate::text::column_display_width(long), 26);
}

#[test]
fn printw_flushes_then_waits_for_enter() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTFORMDW value={1p3}\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "value=8".into()
                },
                OutputOp::Newline,
            ]
        }
    );
    let VmEvent::NeedInput {
        kind: crate::InputKind::EnterKey,
        generation,
        ..
    } = vm.run(100)
    else {
        panic!("expected Enter-key input");
    };
    vm.resume_input(generation, Value::String("x")).unwrap();
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn begin_dispatches_event_handlers_by_modifier_order() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\nPRINTL normal\nRETURN\n@EVENTFIRST\n#LATER\nPRINTL later\nRETURN\n@EVENTFIRST\n#PRI\nPRINTL priority\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "priority".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "normal".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "later".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn native_load_keeps_a_pending_shop_destination() {
    let mut runtime = vm("@SYSTEM_TITLE\nBEGIN TURNEND\n\
        @EVENTTURNEND\n#PRI\nBEGIN SHOP\n\
        @EVENTTURNEND\n#LATER\nLOADDATA 0\nRETURN\n\
        @EVENTLOAD\nPRINTL loaded\nRETURN\n\
        @SHOW_SHOP\nPRINTL shop\nRETURN\n@USERSHOP\nRETURN\n");
    let document = runtime.save_document("slot".into()).unwrap();
    let VmEvent::HostRequest { id, request, .. } = runtime.run(1000) else {
        panic!("expected native load request");
    };
    assert!(matches!(request, HostRequest::ReadSaveData { .. }));
    runtime.train_control = super::TrainControl {
        commands: vec![7],
        active: true,
        ..super::TrainControl::default()
    };
    runtime.train_task = Some(crate::vm::TrainTask {
        stage: crate::vm::train::TrainStage::EventTrain,
        visible: Vec::new(),
        scan_index: 0,
        scan_choice: 0,
        pending_command: None,
        printed: 0,
        need_wait_to_event_com_end: false,
        span: Span::default(),
    });
    runtime.ablup_task = Some(crate::vm::AblupTask {
        stage: crate::vm::ablup::AblupStage::ShowJuel,
        span: Span::default(),
    });
    runtime
        .resume_host(
            id,
            HostResponse::SaveData {
                document: Some(document),
            },
        )
        .unwrap();
    assert_eq!(
        runtime.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["loaded", "shop"]),
        }
    );
    assert_eq!(runtime.train_control, super::TrainControl::default());
    assert!(runtime.train_task.is_none());
    assert!(runtime.ablup_task.is_none());
    assert!(matches!(runtime.run(1000), VmEvent::NeedInput { .. }));
}

#[test]
fn loaddata_from_eventfirst_resumes_at_show_shop() {
    let mut runtime = vm("@SYSTEM_TITLE\nBEGIN FIRST\n\
        @EVENTFIRST\nLOADDATA 0\nRETURN\n\
        @EVENTLOAD\nPRINTL loaded\nRETURN\n\
        @SHOW_SHOP\nPRINTL shop\nRETURN\n\
        @USERSHOP\nRETURN\n");
    let document = runtime.save_document("slot".into()).unwrap();
    let (id, request) = loop {
        match runtime.run(1_000) {
            VmEvent::HostRequest { id, request, .. } => break (id, request),
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected LOADDATA request, got {event:?}"),
        }
    };
    assert!(matches!(request, HostRequest::ReadSaveData { .. }));
    runtime
        .resume_host(
            id,
            HostResponse::SaveData {
                document: Some(document),
            },
        )
        .unwrap();
    assert_eq!(
        runtime.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["loaded", "shop"]),
        }
    );
    assert!(matches!(runtime.run(1_000), VmEvent::NeedInput { .. }));
}

#[test]
fn loaddata_sparse_system_defaults_are_cleared_before_train() {
    let mut runtime = vm("@SYSTEM_TITLE\nBEGIN FIRST\n\
        @EVENTFIRST\nLOADDATA 0\nRETURN\n\
        @SYSTEM_LOADEND\nRETURN\n\
        @EVENTLOAD\n#PRI\nBEGIN TRAIN\nRETURN\n\
        @EVENTTRAIN\nPRINTVL TFLAG:0\nWAIT\nRETURN\n\
        @SHOW_SHOP\nRETURN\n\
        @USERSHOP\nRETURN\n\
        @SHOW_STATUS\nRETURN\n\
        @SHOW_USERCOM\nRETURN\n");
    let mut document = runtime.save_document("slot".into()).unwrap();
    let entry = document
        .variables
        .iter_mut()
        .find(|entry| entry.key.eq_ignore_ascii_case("TFLAG"))
        .expect("TFLAG save entry");
    entry.value = SavePayload::SparseIntArray {
        dimensions: runtime.program.variable_layouts[runtime.variable_ids["TFLAG"] as usize]
            .dimensions
            .clone(),
        default: 7,
        default_ranges: Vec::new(),
        values: Vec::new(),
    };

    let id = loop {
        match runtime.run(1_000) {
            VmEvent::HostRequest { id, request, .. } => {
                assert!(matches!(request, HostRequest::ReadSaveData { .. }));
                break id;
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected LOADDATA request, got {event:?}"),
        }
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
    for _ in 0..32 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::NeedInput { .. } | VmEvent::Halt { .. } => break,
            event => panic!("unexpected event after LOADDATA: {event:?}"),
        }
    }
    assert!(
        output.lines().any(|line| line == "0"),
        "train output retained saved default: {output}"
    );
}

#[test]
fn calltrainend_can_replace_a_pending_begin() {
    let source = "#DIMS TRAINNAME, 1\n#DIM SELECTCOM, 2\n\
        @SYSTEM_TITLE\nTRAINNAME:0 = \"X\"\nSELECTCOM:1 = 0\nCALLTRAIN 1\nBEGIN TRAIN\n\
        @EVENTTRAIN\nBEGIN AFTERTRAIN\n\
        @CALLTRAINEND\nBEGIN FIRST\n\
        @EVENTEND\nPRINTL wrong\nRETURN\n\
        @EVENTFIRST\nPRINTL first\nRETURN\n\
        @SHOW_STATUS\nRETURN\n@SHOW_USERCOM\nRETURN\n@USERCOM\nRETURN\n\
        @COM_ABLE0\nRETURN 1\n@COM0\nRETURN 0\n\
        @SHOW_SHOP\nRETURN\n@SHOW_JUEL\nRETURN\n";
    for phase in ["AFTERTRAIN", "SHOP", "ABLUP", "TITLE"] {
        let mut runtime = vm(&source.replace("BEGIN AFTERTRAIN", &format!("BEGIN {phase}")));
        assert_eq!(
            runtime.run(1000),
            VmEvent::OutputBatch {
                ops: text_lines(&["first"]),
            }
        );
        assert!(matches!(runtime.run(1000), VmEvent::Halt { .. }), "{phase}");
    }
}

#[test]
fn deferred_begin_does_not_reset_calltrainend_style_twice() {
    let mut vm = vm("#DIMS TRAINNAME, 1\n#DIM SELECTCOM, 2\n\
         @SYSTEM_TITLE\nTRAINNAME:0 = \"X\"\nSELECTCOM:1 = 0\nCALLTRAIN 1\nBEGIN TRAIN\n\
         @EVENTTRAIN\nBEGIN AFTERTRAIN\n\
         @CALLTRAINEND\nALIGNMENT RIGHT\nFONTBOLD\nRETURN\n\
         @EVENTEND\nPRINTFORML %CURRENTALIGN()%/{GETSTYLE()}\nRETURN\n\
         @SHOW_STATUS\nRETURN\n@SHOW_USERCOM\nRETURN\n@USERCOM\nRETURN\n\
         @COM_ABLE0\nRETURN 1\n@COM0\nRETURN 0\n");
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected deferred transition output");
    };
    assert_eq!(output_text(&ops), "RIGHT/1");
    assert_eq!(vm.alignment, "RIGHT");
    assert_eq!(vm.font_style, 1);
}

#[test]
fn system_menu_selection_keeps_script_result_for_callbacks() {
    let mut runtime = vm("#DIMS TRAINNAME, 1\n#DIM SELECTCOM, 2\n\
         @SYSTEM_TITLE\nTRAINNAME:0 = \"TARGET\"\nSELECTCOM:1 = 0\nBEGIN TRAIN\n\
         @EVENTTRAIN\nRETURN\n@SHOW_STATUS\nRETURN\n@COM_ABLE0\nRETURN 1\n\
         @SHOW_USERCOM\nRETURN 77\n@EVENTCOM\nPRINTVL RESULT\nRETURN\n@COM0\nRETURN 0\n");
    let mut observed = false;
    for _ in 0..32 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => {
                observed |= output_text(&ops).contains("77");
            }
            VmEvent::NeedInput { generation, .. } => {
                runtime.resume_input(generation, Value::Int(0)).unwrap();
            }
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected system result event: {event:?}"),
        }
        if observed {
            break;
        }
    }
    assert!(observed, "EVENTCOM did not see the prior RESULT value");
}

#[test]
fn interrupted_calltrain_save_permissions_follow_the_destination_state() {
    for phase in ["FIRST", "TURNEND", "AFTERTRAIN"] {
        let mut runtime = vm(&format!(
            "#DIMS TRAINNAME,1\n#DIM SELECTCOM,2\n\
             @SYSTEM_TITLE\nTRAINNAME:0=\"TARGET\"\nSELECTCOM:1=0\nCALLTRAIN 1\nBEGIN TRAIN\n\
             @EVENTTRAIN\nBEGIN {phase}\n@SHOW_STATUS\nRETURN\n\
             @EVENTFIRST\nRETURN\n@EVENTTURNEND\nRETURN\n@EVENTEND\nRETURN\n\
             @CALLTRAINEND\nSAVEGAME\nRETURN\n"
        ));
        let mut observed = false;
        for _ in 0..100 {
            match runtime.run(1_000) {
                VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                VmEvent::HostRequest {
                    id,
                    request: HostRequest::ReadSaveHeader { .. },
                } => runtime
                    .resume_host(id, HostResponse::SaveData { document: None })
                    .unwrap(),
                VmEvent::NeedInput { .. } => {
                    assert_ne!(phase, "AFTERTRAIN");
                    observed = true;
                    break;
                }
                VmEvent::Fault { fault } => {
                    assert_eq!(phase, "AFTERTRAIN");
                    assert_eq!(fault.code, "E_SAVEGAME_PHASE");
                    observed = true;
                    break;
                }
                event => panic!("unexpected {phase} callback event: {event:?}"),
            }
        }
        assert!(observed, "{phase} callback did not reach its save boundary");
    }
}

#[test]
fn interrupted_calltrain_without_end_callback_restores_output() {
    for (phase, event) in [
        ("FIRST", "EVENTFIRST"),
        ("AFTERTRAIN", "EVENTEND"),
        ("TURNEND", "EVENTTURNEND"),
    ] {
        let mut runtime = vm(&format!(
            "#DIMS TRAINNAME,1\n#DIM SELECTCOM,2\n\
             @SYSTEM_TITLE\nTRAINNAME:0=\"TARGET\"\nSELECTCOM:1=0\nCALLTRAIN 1\nBEGIN TRAIN\n\
             @EVENTTRAIN\nBEGIN {phase}\n@SHOW_STATUS\nRETURN\n@{event}\nPRINTL target\nRETURN\n"
        ));
        let mut output = Vec::new();
        for _ in 0..100 {
            match runtime.run(1_000) {
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Yield => {}
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected {phase} transition event: {event:?}"),
            }
        }
        assert!(output_text(&output).contains("target"), "{phase}");
    }
}

#[test]
fn post_load_begin_finishes_all_event_groups() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n\
         @EVENTLOAD\n#PRI\nBEGIN FIRST\n\
         @EVENTLOAD\nPRINTL remaining\nRETURN\n\
         @EVENTFIRST\nPRINTL first\nRETURN\n");
    runtime.schedule_post_load(Span::default()).unwrap();
    let mut output = Vec::new();
    for _ in 0..100 {
        match runtime.run(1_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected post-load transition event: {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "remaining\nfirst");
}

#[test]
fn begin_finishes_event_groups_and_survives_a_snapshot() {
    let mut original = vm("@SYSTEM_TITLE\nBEGIN TURNEND\n\
         @EVENTTURNEND\n#PRI\nCALL SWITCH\nPRINTL after-helper\nRETURN\n\
         @EVENTTURNEND\n#PRI\nPRINTL priority\nRETURN\n\
         @EVENTTURNEND\nPRINTL normal\nRETURN\n\
         @EVENTTURNEND\n#LATER\nPRINTL later\nINPUT\nRETURN\n\
         @SWITCH\nBEGIN FIRST\nPRINTL wrong\nRETURN\n\
         @EVENTFIRST\nPRINTL first\nRETURN\n");
    assert_eq!(
        original.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["after-helper", "priority", "normal", "later"]),
        }
    );
    let generation = run_to_input(&mut original);
    assert_eq!(
        original.evaluate_expression("1 + 2").unwrap(),
        Value::Int(3)
    );
    let bytes = serde_json::to_vec(&original.snapshot_view()).unwrap();
    let snapshot: crate::VmSnapshot = serde_json::from_slice(&bytes).unwrap();
    let mut invalid = snapshot.clone();
    invalid.pending_begin.as_mut().unwrap().function = Some(u32::MAX);
    assert!(matches!(
        Vm::restore(original.program.clone(), invalid),
        Err(SnapshotError::Malformed("pending BEGIN"))
    ));
    let mut restored = Vm::restore(original.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        restored.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["first"])
        }
    );
    assert!(matches!(restored.run(1000), VmEvent::Halt { .. }));
}

#[test]
fn later_begin_replaces_a_pending_transition_without_triggering_single() {
    let mut runtime = vm("@SYSTEM_TITLE\nBEGIN TURNEND\n\
         @EVENTTURNEND\n#PRI\n#SINGLE\nCALL ONE\nBEGIN FIRST\n\
         @EVENTTURNEND\n#PRI\nBEGIN AFTERTRAIN\n\
         @EVENTTURNEND\nPRINTL normal\nRETURN\n\
         @EVENTTURNEND\n#LATER\nPRINTL later\nRETURN\n\
         @EVENTFIRST\nPRINTL wrong\nRETURN\n\
         @EVENTEND\nPRINTL end\nRETURN\n@ONE\nRETURN 1\n");
    assert_eq!(
        runtime.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["normal", "later", "end"]),
        }
    );
    assert!(matches!(runtime.run(1000), VmEvent::Halt { .. }));
}

#[test]
fn eventshop_ignores_begin_without_skipping_handlers_or_autosave() {
    let mut runtime = vm("@SYSTEM_TITLE\nBEGIN FIRST\n\
         @EVENTSHOP\n#PRI\nBEGIN FIRST\n\
         @EVENTSHOP\n#LATER\nPRINTL later\nRETURN\n\
         @SYSTEM_AUTOSAVE\nPRINTL autosave\nRETURN\n\
         @SHOW_SHOP\nPRINTL wrong\nRETURN\n\
         @USERSHOP\nRETURN\n\
         @EVENTFIRST\nBEGIN SHOP\nRETURN\n");
    assert_eq!(
        runtime.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["later", "autosave", "wrong"]),
        }
    );
    assert!(matches!(runtime.run(1000), VmEvent::NeedInput { .. }));
}

#[test]
fn force_begin_can_leave_eventshop() {
    let mut runtime = vm("@SYSTEM_TITLE\nBEGIN SHOP\n\
         @EVENTSHOP\nFORCE_BEGIN FIRST\n\
         @EVENTFIRST\nPRINTL first\nRETURN\n\
         @SHOW_SHOP\nPRINTL wrong\nRETURN\n\
         @USERSHOP\nRETURN\n");
    assert_eq!(
        runtime.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["first"]),
        }
    );
    assert!(matches!(runtime.run(1000), VmEvent::Halt { .. }));
}

#[test]
fn only_and_single_limit_event_dispatch() {
    let mut only = vm(
        "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\nPRINTL normal\nRETURN\n@EVENTFIRST\n#ONLY\nPRINTL only\nRETURN\n@EVENTFIRST\n#LATER\nPRINTL later\nRETURN\n",
    );
    assert_eq!(
        only.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "only".into()
                },
                OutputOp::Newline,
            ]
        }
    );

    let mut single = vm(
        "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\n#PRI\n#SINGLE\nPRINTL stop\nRETURN 1\n@EVENTFIRST\n#PRI\nPRINTL wrong-priority\nRETURN\n@EVENTFIRST\nPRINTL normal\nRETURN\n@EVENTFIRST\n#LATER\nPRINTL later\nRETURN\n",
    );
    assert_eq!(
        single.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["stop", "normal", "later"])
        }
    );
}

#[test]
fn pri_and_later_handler_runs_in_both_event_groups() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nX = 0\nCALLEVENT EVENTFIRST\nPRINTVL X\nRETURN\n@EVENTFIRST\n#PRI\n#LATER\nX += 1\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["2"])
        }
    );
}

#[test]
fn break_advances_counted_loop_variables() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nFOR LOCAL:0, 0, 5\nBREAK\nNEXT\nPRINTVL LOCAL:0\nREPEAT 5\nBREAK\nREND\nPRINTVL COUNT\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "1"])
        }
    );
}

#[test]
fn callevent_runs_a_group_and_returns_to_the_caller() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALLEVENT EVENTCOM\nPRINTL done\nRETURN\n@EVENTCOM\n#LATER\nPRINTL later\nRETURN\n@EVENTCOM\n#PRI\nPRINTL priority\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "priority".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "later".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "done".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn callevent_uses_the_supplied_event_name() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nCALLEVENT COM\nPRINTL first\nCALLEVENT EVENTCOM\nCALLEVENT MISSING\nPRINTL done\nRETURN\n@EVENTCOM\nPRINTL event\nRETURN\n",
    );
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["first", "event", "done"])
        }
    );
}

#[test]
fn callevent_non_event_target_faults_only_when_reached() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nSIF 0\nCALLEVENT COM\nPRINTL continued\nCALLEVENT COM\nPRINTL wrong\nRETURN\n@COM\nRETURN\n@EVENTCOM\nPRINTL event\nRETURN\n",
    );
    assert!(runtime.program.skipped_functions.is_empty());
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["continued"])
        }
    );
    assert!(
        matches!(runtime.run(100), VmEvent::Fault { fault } if fault.code == "E_CALLEVENT_TARGET")
    );
}

#[test]
fn late_event_attributes_do_not_change_dispatch() {
    for (directive, expected) in [
        ("PRINTL first\n#ONLY\nRETURN\n", vec!["first", "second"]),
        ("#ONLY\nPRINTL first\nRETURN\n", vec!["first"]),
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nCALLEVENT EVENTCOM\nRETURN\n@EVENTCOM\n{directive}@EVENTCOM\nPRINTL second\nRETURN\n"
        );
        let mut runtime = vm(&source);
        assert_eq!(
            runtime.run(100),
            VmEvent::OutputBatch {
                ops: text_lines(&expected)
            }
        );
    }
}

#[test]
fn function_directive_trailing_tokens_warn_without_excluding_the_function() {
    let mut runtime = vm("@SYSTEM_TITLE\nPRINTVL F()\nRETURN\n@F\n#FUNCTION 1\nRETURNF 42\n");
    assert_eq!(
        runtime
            .program
            .diagnostics
            .iter()
            .filter(|d| d.code == "W_FUNCTION_DIRECTIVE_TRAILING")
            .count(),
        1
    );
    assert!(runtime.program.skipped_functions.is_empty());
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["42"])
        }
    );
}

#[test]
fn callevent_allows_a_new_dispatch_after_the_previous_group_returns() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALLEVENT EVENTCOM\nCALLEVENT EVENTCOM\nPRINTL done\nRETURN\n@EVENTCOM\nPRINTL event\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["event", "event", "done"])
        }
    );
}

#[test]
fn compati_call_event_calls_event_handler_as_a_regular_function() {
    let mut vm = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nCALL EVENTCOM\nPRINTL returned\nRETURN\n@EVENTCOM\nPRINTL event\nCALLEVENT EVENTTURNEND\nRETURN\n@EVENTTURNEND\nPRINTL turnend\nRETURN\n",
        &[("CompatiCallEvent", 1)],
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["event", "turnend", "returned"])
        }
    );
}

#[test]
fn output_batch_does_not_hide_a_following_fault() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTL before\nPRINTVL 1 / 0\nRETURN\n");
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    assert!(matches!(
        vm.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_DIV_ZERO"
    ));
}

#[test]
fn runtime_fault_halts_execution_and_survives_snapshot_restore() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL 1 / 0\nPRINTL after\nRETURN\n");
    assert!(matches!(
        vm.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_DIV_ZERO"
    ));
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));

    let snapshot = vm.snapshot();
    assert!(snapshot.halted);
    let mut restored = Vm::restore(vm.program.clone(), snapshot).expect("faulted snapshot");
    assert!(matches!(restored.run(100), VmEvent::Halt { .. }));
}

#[test]
fn nested_runtime_fault_discards_pending_expression_state() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL FAIL()\nPRINTL after\nRETURN\n@FAIL()\n#FUNCTION\nRETURNF 1 / 0\n",
    );
    assert!(matches!(
        vm.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_DIV_ZERO"
    ));
    let snapshot = vm.snapshot();
    assert!(snapshot.halted);
    assert!(snapshot.pending_expressions.is_empty());
    assert!(snapshot.host_wait.is_none());
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn buffered_fault_snapshot_restores_before_terminal_halt() {
    let mut faulting = vm("@SYSTEM_TITLE\nPRINTVL 1 / 0\nRETURN\n");
    let fault = match faulting.run(100) {
        VmEvent::Fault { fault } => fault,
        event => panic!("expected fault, got {event:?}"),
    };
    let original = vm("@SYSTEM_TITLE\nRETURN\n");
    let mut snapshot = original.snapshot();
    snapshot.pending_event = Some(VmEvent::Fault { fault });
    snapshot.halted = false;

    let mut restored = Vm::restore(original.program.clone(), snapshot)
        .expect("buffered fault snapshot remains restorable");
    assert!(restored.snapshot().halted);
    assert!(matches!(
        restored.resume_host(1, HostResponse::Unit),
        Err(RuntimeFault { code, .. }) if code == "E_HOST_STATE"
    ));
    assert!(matches!(restored.run(100), VmEvent::Fault { .. }));
    assert!(matches!(restored.run(100), VmEvent::Halt { .. }));
}

#[test]
fn game_save_load_resets_non_saved_variables_before_eventload_initialization() {
    let source = "#DIM SAVEDATA STORED\n\
                  #DIM CACHE, 2 = 3, 4\n\
                  @SYSTEM_TITLE\n\
                  PRINTVL FINDELEMENT(CACHE, 4, 0, 2)\n\
                  RETURN\n";
    let mut vm = vm(source);
    assert!(matches!(vm.run(1_000), VmEvent::OutputBatch { .. }));
    assert!(!vm.array_find_cache.is_empty());
    let stored = vm.variable_ids["STORED"];
    let cache = vm.variable_ids["CACHE"];
    vm.set_internal(stored, Vec::new(), Value::Int(17));
    vm.set_internal(cache, vec![0], Value::Int(99));
    vm.set_internal(cache, vec![1], Value::Int(98));
    let document = vm.save_document("slot".into()).unwrap();

    vm.set_internal(stored, Vec::new(), Value::Int(42));
    vm.load_document(0, &document).unwrap();

    assert!(vm.array_find_cache.is_empty());
    assert_eq!(vm.get(stored, &[]), &Value::Int(17));
    assert_eq!(vm.get(cache, &[0]), &Value::Int(3));
    assert_eq!(vm.get(cache, &[1]), &Value::Int(4));
}
