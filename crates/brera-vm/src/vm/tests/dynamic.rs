use super::*;
use crate::vm::VariableIds;
use std::sync::Arc;

#[test]
fn dynamic_form_preserves_utf16_without_aliasing_identifiers() {
    let mut runtime = vm(r#"@SYSTEM_TITLE
PRINTVL STRFORM(UNICODE(55296)) == UNICODE(55296)
PRINTVL STRFORM(UNICODE(55297)) == UNICODE(55297)
PRINTVL STRFORM(UNICODE(65533)) == UNICODE(65533)
PRINTVL STRFORM("%\"" + UNICODE(55296) + "\"%") == UNICODE(55296)
RETURN
"#);
    assert_eq!(
        runtime.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "1", "1", "1"])
        }
    );
    for (command, expected) in [
        (
            r#"PRINTSL STRFORM("{" + UNICODE(55296) + "}")"#,
            "E_STRFORM_SYNTAX",
        ),
        ("RETURNFORM %UNICODE(55296)%", "E_RETURNFORM_SYNTAX"),
    ] {
        let mut runtime = vm(&format!(
            "#DIM �\n@SYSTEM_TITLE\n� = 7\n{command}\nRETURN\n"
        ));
        let VmEvent::Fault { fault } = runtime.run(1000) else {
            panic!("invalid identifier accepted in {command}");
        };
        assert_eq!(fault.code, expected);
    }
}

#[test]
fn dynamic_expression_form_respects_ignored_triple_symbols() {
    let mut runtime = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nPRINTSL @\"***\"\nRETURN\n",
        &[("SystemIgnoreTripleSymbol", 1)],
    );
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["***"]),
        }
    );
    let expression = runtime
        .compile_dynamic_expression("@\"***\"", Span::default())
        .expect("dynamic expression form");
    assert!(expression.iter().any(|operation| matches!(
        operation,
        ExprOp::String(id) if runtime.program.strings[*id as usize] == "***"
    )));
}

#[test]
fn local_variable_shadows_global_variable_without_a_local_map() {
    let mut runtime =
        vm("#DIM VALUE\n@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK\n#DIM value\nRETURN\n");
    let function = runtime
        .program
        .functions
        .iter()
        .find(|function| function.name == "WORK")
        .expect("WORK");
    let local = function
        .local_names
        .iter()
        .position(|name| name == "value")
        .map(|index| function.local_variables[index])
        .expect("local VALUE");
    let global = runtime.variable_ids["VALUE"];
    runtime.set_current_function(Some(function.id));
    assert_ne!(Some(global), Some(local));
    assert_eq!(runtime.resolve_variable("VALUE"), Some(local));
    assert_eq!(runtime.resolve_variable(" value "), Some(local));
    assert_eq!(runtime.dynamic_aliases().get("VALUE"), Some(&local));
}

#[test]
fn target_slot_follows_local_resolution_and_hidden_variables() {
    let mut program = vm("#DIM VALUE\n@SYSTEM_TITLE\nRETURN\n@WORK\n#DIM value\nRETURN\n")
        .program
        .as_ref()
        .clone();
    let work = program
        .functions
        .iter_mut()
        .find(|f| f.name == "WORK")
        .unwrap();
    let index = work
        .local_names
        .iter()
        .position(|name| name == "value")
        .unwrap();
    let local = work.local_variables[index];
    let id = work.id;
    work.local_names[index] = "target".into();

    let mut runtime = Vm::new(program.clone());
    let global = runtime.variable_ids["TARGET"];
    runtime.set_internal(global, vec![], Value::Int(1));
    runtime.set_internal(local, vec![], Value::Int(7));
    runtime.set_current_function(Some(id));
    assert_eq!(
        runtime.target_slot(),
        runtime
            .get(runtime.resolve_variable("TARGET").unwrap(), &[])
            .as_int()
    );
    assert_eq!(runtime.target_slot(), 7);
    runtime.set_current_function(None);
    assert_eq!(runtime.target_slot(), 1);

    program
        .project_config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(0));
    let mut runtime = Vm::new(program.clone());
    runtime.set_internal(global, vec![], Value::Int(2));
    runtime.set_current_function(Some(id));
    assert_eq!(runtime.target_slot(), 2);

    program
        .project_config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(1));
    program
        .functions
        .iter_mut()
        .find(|f| f.id == id)
        .unwrap()
        .temporary_variables
        .push(local);
    let mut runtime = Vm::new(program);
    runtime.set_current_function(Some(id));
    assert_eq!(runtime.resolve_variable("TARGET"), None);
    assert_eq!(runtime.target_slot(), 0);
}

#[test]
fn case_sensitive_local_resolution_preserves_distinct_names() {
    let mut config = ProjectConfig::default();
    config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(0));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/CASE.ERB".into(),
            text: "#DIM VALUE\n@SYSTEM_TITLE\nRETURN\n@WORK\n#DIM value\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut runtime = Vm::new(program);
    let function = runtime
        .program
        .functions
        .iter()
        .find(|function| function.name == "WORK")
        .unwrap();
    let index = function
        .local_names
        .iter()
        .position(|name| name == "value")
        .unwrap();
    let local = function.local_variables[index];
    runtime.set_current_function(Some(function.id));
    assert_eq!(runtime.resolve_variable("value"), Some(local));
    assert_eq!(
        runtime.resolve_variable("VALUE"),
        Some(runtime.variable_ids["VALUE"])
    );
    assert_eq!(runtime.resolve_variable("Value"), None);
    assert_eq!(runtime.dynamic_aliases().get("value"), Some(&local));
    assert!(!runtime.dynamic_aliases().contains_key("VALUE"));
}

#[test]
fn duplicate_local_names_keep_the_last_mapping() {
    let mut program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK\n#DIM FIRST\n#DIM SECOND\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile duplicate-local fixture");
    let function = program
        .functions
        .iter_mut()
        .find(|function| function.name == "WORK")
        .expect("WORK");
    assert!(function.local_variables.len() >= 2);
    function.local_names = vec!["DUP".into(), "DUP".into()];
    let last = function.local_variables[1];
    let function_id = function.id;
    let mut runtime = Vm::new(std::sync::Arc::new(program));
    runtime.set_current_function(Some(function_id));
    assert_eq!(runtime.resolve_variable("DUP"), Some(last));
}

#[test]
fn shared_variable_ids_use_the_program_storage() {
    let program = std::sync::Arc::new(brera_core::Program {
        variables: vec!["FIRST".into(), "SECOND".into()],
        ..brera_core::Program::default()
    });
    let variables = brera_core::Interner::from_program_variables(program.clone());
    let owners = std::sync::Arc::strong_count(&program);
    let ids = VariableIds::from_program(&program, &variables);
    assert_eq!(std::sync::Arc::strong_count(&program), owners);
    assert!(matches!(ids, VariableIds::Shared(_)));
    assert_eq!(ids["SECOND"], 1);
    assert_eq!(
        variables.get(1).unwrap().as_ptr(),
        program.variables[1].as_ptr()
    );
}

#[test]
fn duplicate_program_variables_keep_the_last_global_lookup() {
    let program = std::sync::Arc::new(brera_core::Program {
        variables: vec!["FIRST".into(), "FIRST".into(), "SECOND".into()],
        ..brera_core::Program::default()
    });
    let mut variables = brera_core::Interner::from_program_variables(program.clone());
    let ids = VariableIds::from_program(&program, &variables);
    assert!(matches!(ids, VariableIds::Owned(_)));
    assert_eq!(variables.id("FIRST"), Some(0));
    assert_eq!(ids["FIRST"], 1);
    assert_eq!(ids["SECOND"], 2);
    variables.intern("THIRD");
    assert_eq!(variables.len(), program.variables.len());
    let ids = VariableIds::from_program(&program, &variables);
    assert!(matches!(ids, VariableIds::Owned(_)));
    assert_eq!(ids["FIRST"], 1);
    assert_eq!(ids["SECOND"], 2);
    assert!(ids.get("THIRD").is_none());
}

#[test]
fn snapshot_and_hot_reload_rebuild_local_resolution_without_stale_state() {
    let mut runtime = vm("@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK\n#DIM VALUE\nINPUT\nRETURN\n");
    let _ = run_to_input(&mut runtime);
    let function = runtime
        .program
        .functions
        .iter()
        .find(|function| function.name == "WORK")
        .expect("WORK");
    let local = function
        .local_names
        .iter()
        .position(|name| name == "VALUE")
        .map(|index| function.local_variables[index])
        .expect("local VALUE");
    assert_eq!(runtime.resolve_variable("VALUE"), Some(local));

    let program = runtime.program.clone();
    let snapshot = runtime.snapshot();
    let mut restored = Vm::restore(program.clone(), snapshot).expect("restore");
    assert_eq!(restored.resolve_variable(" value "), Some(local));
    restored
        .hot_reload(program)
        .expect("hot reload after restore");
    assert_eq!(restored.resolve_variable("VALUE"), Some(local));
}

#[test]
fn dynamic_form_does_not_expand_generated_macro_markers_twice() {
    let mut runtime =
        vm("@SYSTEM_TITLE\nSAVESTR '= \"======\"\nPRINTFORMS \"%SAVESTR%\"\nRETURN\n");
    let mut output = Vec::new();
    let event = loop {
        let event = runtime.run(10_000);
        if let VmEvent::OutputBatch { ops } = &event {
            output.extend_from_slice(ops);
        }
        if matches!(event, VmEvent::Halt { .. } | VmEvent::Fault { .. }) {
            break event;
        }
    };
    assert!(matches!(event, VmEvent::Halt { .. }), "{event:?}");
    assert_eq!(output_text(&output), "======");
}

#[test]
fn dynamic_variable_target_cache_recycles_without_invalidating_live_targets() {
    let mut runtime = vm("#DIM A, 5000\n@SYSTEM_TITLE\nRETURN\n");
    let retained = runtime
        .dynamic_variable_target("A:0", Span::default())
        .unwrap();
    for index in 1..=4096 {
        runtime
            .dynamic_variable_target(&format!("A:{index}"), Span::default())
            .unwrap();
    }
    assert!(
        runtime
            .dynamic_targets
            .values()
            .map(std::collections::HashMap::len)
            .sum::<usize>()
            <= 4096
    );
    assert_eq!(runtime.dynamic_target_count, 4096);
    let (variable, indices) = runtime.eval_target(&retained, Span::default()).unwrap();
    assert_eq!(variable, runtime.variable_ids["A"]);
    assert_eq!(indices, [0]);
    runtime.set_internal(variable, indices, Value::Int(17));
    assert_eq!(
        runtime.evaluate_expression("GETVAR(\"A:0\")").unwrap(),
        Value::Int(17)
    );
    let before = runtime.dynamic_targets.clone();
    let candidates = runtime.dynamic_target_candidates.clone();
    assert!(
        runtime
            .dynamic_variable_target("A:(", Span::default())
            .is_err()
    );
    assert_eq!(runtime.dynamic_targets, before);
    assert_eq!(runtime.dynamic_target_candidates, candidates);
}

#[test]
fn dynamic_variable_cache_retains_hot_targets_and_admits_repeated_new_targets() {
    let mut runtime = vm("#DIM A, 10000\n@SYSTEM_TITLE\nRETURN\n");
    let hot = (0..4095)
        .map(|index| {
            runtime
                .dynamic_variable_target(&format!("A:{index}"), Span::default())
                .unwrap()
        })
        .collect::<Vec<_>>();
    for round in 0..8 {
        for (index, target) in hot.iter().enumerate() {
            let cached = runtime
                .dynamic_variable_target(&format!("A:{index}"), Span::default())
                .unwrap();
            assert!(Arc::ptr_eq(&cached, target));
        }
        runtime
            .dynamic_variable_target(&format!("A:{}", 4095 + round), Span::default())
            .unwrap();
    }
    assert_eq!(runtime.dynamic_target_count, 4096);
    for _ in 0..4 {
        runtime
            .dynamic_variable_target("A:9000", Span::default())
            .unwrap();
    }
    let admitted = runtime
        .dynamic_variable_target("A:9000", Span::default())
        .unwrap();
    for _ in 0..3 {
        let target = runtime
            .dynamic_variable_target("A:9000", Span::default())
            .unwrap();
        assert!(Arc::ptr_eq(&admitted, &target));
    }
    assert_eq!(runtime.dynamic_target_count, 4096);
}

#[test]
fn dynamic_compilation_does_not_expose_internal_temporaries() {
    let mut runtime = vm("#DIM A, 2\n@SYSTEM_TITLE\nSELECTCASE 1\nCASE 1\nENDSELECT\nRETURN\n");
    let name = "__BRERA_SELECT_0_0";
    assert_eq!(runtime.resolve_variable(name), None);
    assert!(
        runtime
            .dynamic_variable_target(name, Span::default())
            .is_err()
    );
    assert!(
        runtime
            .dynamic_variable_target(&format!("A:{name}"), Span::default())
            .is_err()
    );
    assert!(
        runtime
            .compile_dynamic_expression(name, Span::default())
            .is_err()
    );
    assert!(
        runtime
            .compile_dynamic_form(&format!("{{{name}}}"), Span::default())
            .is_err()
    );
    assert!(runtime.evaluate_expression(name).is_err());
    assert!(!runtime.inspect().iter().any(|(entry, _)| entry == name));
}

#[test]
fn dynamic_standard_variables_do_not_require_static_mentions() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nPRINTVL EXISTVAR(\"MONEY\")\nPRINTVL GETVAR(\"MONEY\")\nPRINTSL STRFORM(\"{MONEY}\")\nRETURN\n",
    );
    assert_eq!(
        runtime.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "0", "0"])
        }
    );

    let mut config = ProjectConfig::default();
    config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(0));
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(config),
        initial_variables: vec![BundleVariable {
            name: "MONEY".into(),
            indices: Vec::new(),
            value: None,
            dimensions: None,
            forbidden: true,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTVL EXISTVAR(\"MONEY\")\nPRINTVL GETVAR(\"MONEY\")\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..Default::default()
    })
    .unwrap();
    let mut forbidden = Vm::new(program);
    match forbidden.run(1_000) {
        VmEvent::OutputBatch { ops } => assert_eq!(ops, text_lines(&["0"])),
        other => panic!("{other:?}"),
    }
    assert!(
        matches!(forbidden.run(1_000), VmEvent::Fault { fault } if fault.code == "E_FORBIDDEN_VARIABLE")
    );
}

#[test]
fn setvar_values_precede_dynamic_indices_and_survive_snapshots() {
    let source = "#DIM DATAARRAY, 2\n#DIM MYINDEX\n#DIM DUMMY\n@SYSTEM_TITLE\nMYINDEX=2\nDUMMY=SETVAR(\"DATAARRAY:INDEX()\", CHANGE())\nPRINTFORML {DATAARRAY:0},{DATAARRAY:1},{MYINDEX}\nRETURN\n@CHANGE()\n#FUNCTION\nMYINDEX=1\nRETURNF 7\n@INDEX()\n#FUNCTION\nRETURNF MYINDEX\n";
    let mut runtime = vm(source);
    let mut output = Vec::new();
    let mut suspended = false;
    for _ in 0..500 {
        match runtime.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => break,
            other => panic!("{other:?}"),
        }
        let snapshot = runtime.snapshot();
        suspended |= snapshot.pending_expressions.iter().any(|pending| {
            pending.machine().frames.iter().any(|frame| {
                matches!(
                    frame.sink,
                    super::super::ExpressionSink::DynamicVariableSetValue { .. }
                        | super::super::ExpressionSink::DynamicVariableSetIndex { .. }
                )
            })
        });
        runtime = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    }
    assert!(suspended);
    assert_eq!(output, text_lines(&["0,7,1"]));

    let mut characters = vm(
        "#DIM DUMMY\n@SYSTEM_TITLE\nDELALLCHARA\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET=0\nDUMMY=SETVAR(\"CFLAG:0\", CHANGE())\nPRINTFORML {CFLAG:0:0},{CFLAG:1:0},{TARGET}\nRETURN\n@CHANGE()\n#FUNCTION\nTARGET=1\nRETURNF 7\n",
    );
    assert_eq!(
        characters.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["0,7,1"])
        }
    );
    let mut wrong_type = vm(
        "#DIM DATAARRAY,2\n#DIM SIDE\n#DIM DUMMY\n@SYSTEM_TITLE\nDUMMY=SETVAR(\"DATAARRAY:0\",TOUCH())\nRETURN\n@TOUCH()\n#FUNCTIONS\nSIDE=1\nRETURNF \"wrong\"\n",
    );
    assert!(
        matches!(wrong_type.run(1_000), VmEvent::Fault { fault } if fault.code == "E_SETVAR_TYPE")
    );
    assert_eq!(
        wrong_type.get(wrong_type.variable_ids["SIDE"], &[]),
        &Value::Int(0)
    );
}

#[test]
fn regexmatch_checks_pattern_before_output_flag_effects() {
    for (pattern, expected_fault, expected_side) in [("(", true, 0), ("a", false, 1)] {
        let source = format!(
            "#DIM SIDE\n#DIM DUMMY\n@SYSTEM_TITLE\nDUMMY=REGEXPMATCH(\"a\",\"{pattern}\",TOUCH())\nRETURN\n@TOUCH()\n#FUNCTION\nSIDE=1\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        let mut fault = false;
        for _ in 0..100 {
            match runtime.run(100) {
                VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
                VmEvent::Fault { fault: error } => {
                    assert_eq!(error.code, "E_BUILTIN_REGEX");
                    fault = true;
                    break;
                }
                VmEvent::Halt { .. } => break,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(fault, expected_fault);
        assert_eq!(
            runtime.get(runtime.variable_ids["SIDE"], &[]),
            &Value::Int(expected_side)
        );
    }
}

#[test]
fn stable_snapshot_discards_oversized_unreferenced_dynamic_string_history() {
    let mut runtime = vm("#DIMS TEXTVALUE\n@SYSTEM_TITLE\nTEXTVALUE '= \"live\"\nINPUT\nRETURN\n");
    let generation = run_to_input(&mut runtime);
    let prefix = "x".repeat(65_000);
    for index in 0..1_040 {
        runtime.dynamic_strings.intern(format!("{prefix}{index}"));
    }
    let live_count = runtime.dynamic_strings.len();
    assert_eq!(
        runtime.evaluate_expression("TEXTVALUE"),
        Ok(Value::String("live"))
    );
    let compact = runtime.snapshot_compact();
    assert!(compact.runtime_strings.is_empty());
    let encoded = serde_json::to_value(runtime.snapshot_view()).unwrap();
    assert_eq!(encoded["runtimeStrings"], serde_json::json!([]));
    let mut restored = Vm::restore(runtime.program.clone(), compact).unwrap();
    assert_eq!(
        restored.evaluate_expression("TEXTVALUE"),
        Ok(Value::String("live"))
    );
    assert_eq!(runtime.dynamic_strings.len(), live_count);
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(restored.run(1_000), VmEvent::Halt { .. }));
}

#[test]
fn dynamic_expressions_reject_string_conditions_in_skipped_branches() {
    let mut runtime = vm("#DIMS S\n@SYSTEM_TITLE\nRETURN\n");
    for expression in ["!S", "+S", "0 && S", "1 || S", "S ? 1 # 2", "ABS(0 && S)"] {
        assert!(
            runtime
                .compile_dynamic_expression(expression, Span::default())
                .is_err(),
            "{expression}"
        );
        assert!(
            runtime.evaluate_expression(expression).is_err(),
            "{expression}"
        );
    }
    assert!(
        runtime
            .compile_dynamic_form("%0 && S%", Span::default())
            .is_err()
    );
    assert!(
        runtime
            .compile_dynamic_expression("0 && (S == \"\")", Span::default())
            .is_ok()
    );
}

#[test]
fn dynamic_expressions_check_function_arity_in_short_circuited_branches() {
    let mut runtime =
        vm("#DIM X\n@SYSTEM_TITLE\nRETURN\n@VALUE(ARG:0)\n#FUNCTION\nRETURNF ARG:0\n");
    assert!(
        runtime
            .compile_dynamic_expression("X && VALUE(1,2)", Span::default())
            .is_err()
    );
    assert!(
        runtime
            .compile_dynamic_form("{X && VALUE(1,2)}", Span::default())
            .is_err()
    );
    assert!(
        runtime
            .compile_dynamic_expression("X && VALUE(1)", Span::default())
            .is_ok()
    );
    assert!(
        runtime
            .compile_dynamic_form("{X && VALUE(1)}", Span::default())
            .is_ok()
    );

    let mut runtime = vm(
        "#DIM X\n@SYSTEM_TITLE\nX = 0\nPRINTSL STRFORM(\"{X && VALUE(1,2)}\")\nRETURN\n@VALUE(ARG:0)\n#FUNCTION\nRETURNF ARG:0\n",
    );
    for _ in 0..10 {
        match runtime.run(1000) {
            VmEvent::Fault { fault } => {
                assert_eq!(fault.code, "E_STRFORM_SYNTAX");
                assert!(fault.message.contains("invalid argument count"));
                return;
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("expected a dynamic expression error");
}

#[test]
fn dynamic_expressions_check_static_array_rank() {
    let mut runtime = vm("#DIM X\n#DIM DATA, 2\n#DIM GRID, 2, 2\n@SYSTEM_TITLE\nRETURN\n");
    for expression in ["X && DATA:0:0", "X && GRID:0", "X && GRID", "GRID"] {
        assert!(
            runtime
                .compile_dynamic_expression(expression, Span::default())
                .is_err(),
            "{expression}"
        );
        assert!(
            runtime
                .compile_dynamic_form(&format!("{{{expression}}}"), Span::default())
                .is_err(),
            "{expression}"
        );
        assert!(
            runtime.evaluate_expression(expression).is_err(),
            "{expression}"
        );
    }
    for expression in [
        "X && DATA:0",
        "X && GRID:0:0",
        "STRLENS(\"new runtime string\")",
    ] {
        assert!(
            runtime
                .compile_dynamic_expression(expression, Span::default())
                .is_ok(),
            "{expression}"
        );
        assert!(
            runtime
                .compile_dynamic_form(&format!("{{{expression}}}"), Span::default())
                .is_ok(),
            "{expression}"
        );
    }
    let mut runtime = vm(
        "#DIM X\n#DIM DATA, 2\n@SYSTEM_TITLE\nX = 0\nPRINTSL STRFORM(\"{X && DATA:0:0}\")\nRETURN\n",
    );
    for _ in 0..10 {
        match runtime.run(1000) {
            VmEvent::Fault { fault } => {
                assert_eq!(fault.code, "E_STRFORM_SYNTAX");
                assert!(fault.message.contains("invalid variable indices"));
                return;
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("expected a dynamic expression error");
}

#[test]
fn dynamic_expressions_check_builtin_targets_and_allow_runtime_ids() {
    let mut runtime = vm(
        "#DIM X\n#DIM KEYS, 3\n#DIM NAMES, 2\n#DIM CONST CONSTARR, 2 = 1, 2\n#DIMS TEXTNAMES, 2\n#DIMS MATRIX, 2, 2\n#DIMS DIR\n#DIMS PAT\n#DIMS TABLE\n@SYSTEM_TITLE\nRETURN\n",
    );
    for expression in [
        "X && ARRAYMSORTEX(+KEYS,NAMES)",
        "X && ARRAYMSORT(CONSTARR)",
        "X && ENUMFILES(DIR,PAT,0,NAMES)",
        "X && DT_SELECT(TABLE,,,TEXTNAMES)",
        "X && XML_GET(DIR,PAT,MATRIX)",
        "X && (ARRAYMSORTEX(+KEYS,NAMES) + RUNTIME_ONLY)",
        "X && STRLENS(TR_NAME(123,1))",
    ] {
        assert!(
            runtime
                .compile_dynamic_expression(expression, Span::default())
                .is_err(),
            "{expression}"
        );
        assert!(
            runtime
                .compile_dynamic_form(&format!("{{{expression}}}"), Span::default())
                .is_err(),
            "{expression}"
        );
        assert!(
            runtime.evaluate_expression(expression).is_err(),
            "{expression}"
        );
    }
    for expression in [
        "X && ARRAYMSORTEX(+KEYS,TEXTNAMES)",
        "X && ARRAYMSORT(KEYS)",
        "X && ENUMFILES(DIR,PAT,0,TEXTNAMES)",
        "X && DT_SELECT(TABLE,,,KEYS)",
        "X && XML_GET(DIR,PAT,TEXTNAMES)",
        "X && ENUMFILES(DIR,PAT,0,RUNTIME_ONLY)",
        "X && DT_SELECT(TABLE,,,RUNTIME_ONLY)",
        "X && ARRAYMSORTEX(+KEYS,RUNTIME_ONLY)",
        "X && MISSING()",
        "X && STRLENS(\"runtime string\")",
        "X && STRLENS(TR_NAME(\"ABL\",RUNTIME_ONLY))",
    ] {
        assert!(
            runtime
                .compile_dynamic_expression(expression, Span::default())
                .is_ok(),
            "{expression}"
        );
        assert!(
            runtime
                .compile_dynamic_form(&format!("{{{expression}}}"), Span::default())
                .is_ok(),
            "{expression}"
        );
    }

    let runtime_utf16 = smallvec::smallvec![ExprOp::Utf16String(
        u32::try_from(runtime.program.strings.len()).unwrap()
    )];
    assert!(!brera_core::has_invalid_expression_type(
        &runtime.program,
        &runtime_utf16,
        Span::default(),
        false,
    ));

    let mut short_circuit = vm(
        "#DIM X\n@SYSTEM_TITLE\nPRINTSL STRFORM(\"{X && STRLENS(TR_NAME(\\\"ABL\\\",RUNTIME_ONLY))}\")\nRETURN\n",
    );
    assert_eq!(
        short_circuit.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["0"]),
        }
    );

    let mut runtime = vm(
        "#DIM X\n#DIM KEYS, 3\n#DIM NAMES, 2\n@SYSTEM_TITLE\nX = 0\nPRINTSL STRFORM(\"{X && ARRAYMSORTEX(+KEYS,NAMES)}\")\nRETURN\n",
    );
    for _ in 0..10 {
        match runtime.run(1000) {
            VmEvent::Fault { fault } => {
                assert_eq!(fault.code, "E_STRFORM_SYNTAX");
                return;
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("expected a dynamic expression error");
}

#[test]
fn dynamic_validation_accepts_explicit_character_and_array_indices() {
    let mut runtime = vm(
        "#DIM CHARADATA VALUE, 2\n#DIM CELL, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nVALUE:1:0 = 42\nCELL:1 = 9\nINPUT\nRETURN\n",
    );
    assert!(matches!(runtime.run(1000), VmEvent::NeedInput { .. }));
    for (expression, expected) in [("VALUE:1:0", 42), ("CELL:1", 9)] {
        assert!(
            runtime
                .compile_dynamic_form(&format!("{{{expression}}}"), Span::default())
                .is_ok(),
            "{expression}"
        );
        assert_eq!(
            runtime.evaluate_expression(expression).unwrap(),
            Value::Int(expected)
        );
    }
}

#[test]
fn dynamic_types_and_unary_plus_match_static_binding() {
    let mut runtime = vm("#DIM N\n#DIMS S\n@SYSTEM_TITLE\nRETURN\n");
    for source in ["S ^^ 0", "S - 1", "1 ? 7 # S", "ABS(S)"] {
        assert!(
            runtime
                .compile_dynamic_expression(source, Span::default())
                .is_err(),
            "{source}"
        );
        assert!(runtime.evaluate_expression(source).is_err(), "{source}");
        assert!(
            runtime
                .compile_dynamic_form(&format!("{{{source}}}"), Span::default())
                .is_err(),
            "{source}"
        );
    }
    assert!(
        runtime
            .compile_dynamic_expression("N ^^ 0", Span::default())
            .is_ok()
    );
    assert!(
        runtime
            .compile_dynamic_expression("0 && (N / 0)", Span::default())
            .is_ok()
    );
    let mut local = vm(
        "@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK\n#DIM LOCALVAL\n#DIMS LOCALSTR\nINPUT\nRETURN\n",
    );
    assert!(matches!(local.run(100), VmEvent::NeedInput { .. }));
    for source in ["LOCALVAL + 1", "STRLENS(LOCALSTR)"] {
        assert!(
            local
                .compile_dynamic_expression(source, Span::default())
                .is_ok(),
            "{source}"
        );
        assert!(local.evaluate_expression(source).is_ok(), "{source}");
    }
    assert!(
        local
            .compile_dynamic_expression("LOCALSTR - 1", Span::default())
            .is_err()
    );
    let source = "#DIM KEYS, 3\n#DIM VALUES, 3\n#DIMS NAMES, 2\n#DIM HITS\n@SYSTEM_TITLE\nKEYS = 3, 1, 2\nVALUES = 30, 10, 20\nNAMES '= \"KEYS\", \"VALUES\"\nPRINTSL STRFORM(\"{ARRAYMSORTEX(+KEYS:BUMP(),NAMES,1,3)}\")\nPRINTVL KEYS:0\nPRINTVL VALUES:0\nPRINTVL HITS\nRETURN\n@BUMP()\n#FUNCTION\nHITS += 1\nRETURNF 0\n";
    let mut runtime = vm(source);
    let mut output = String::new();
    for _ in 0..100 {
        match runtime.run(1000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("{event:?}"),
        }
    }
    assert!(output.ends_with("1\n1\n10\n0"), "{output:?}");
}
