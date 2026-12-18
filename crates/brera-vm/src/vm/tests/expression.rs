use super::*;

#[test]
fn text_builtin_arguments_keep_reference_order_across_snapshots() {
    for (expression, expected) in [
        ("LOADTEXT(PATH())", 1),
        ("LOADTEXT(PATH(), OPT())", 21),
        ("LOADTEXT(PATH(), OPT(), UTF())", 231),
        ("SAVETEXT(DATA(), FILE())", 12),
        ("SAVETEXT(DATA(), FILE(), SAVOPT())", 132),
        ("SAVETEXT(DATA(), FILE(), SAVOPT(), SAVUTF())", 1342),
    ] {
        let print = if expression.starts_with("LOADTEXT") {
            "PRINTSL"
        } else {
            "PRINTVL"
        };
        let source = format!(
            "#DIM N\n@SYSTEM_TITLE\n{print} {expression}\nRETURN\n@PATH()\n#FUNCTIONS\nN = N * 10 + 1\nRETURNF \"test.txt\"\n@OPT()\n#FUNCTION\nN = N * 10 + 2\nRETURNF 0\n@UTF()\n#FUNCTION\nN = N * 10 + 3\nRETURNF 0\n@DATA()\n#FUNCTIONS\nN = N * 10 + 1\nRETURNF \"abc\"\n@FILE()\n#FUNCTIONS\nN = N * 10 + 2\nRETURNF \"test.txt\"\n@SAVOPT()\n#FUNCTION\nN = N * 10 + 3\nRETURNF 0\n@SAVUTF()\n#FUNCTION\nN = N * 10 + 4\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        let mut requested = false;
        for _ in 0..200 {
            match runtime.run(1) {
                VmEvent::Yield => {
                    runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap()
                }
                VmEvent::HostRequest { .. } => {
                    requested = true;
                    break;
                }
                event => panic!("{expression}: {event:?}"),
            }
        }
        assert!(requested, "{expression}");
        assert_eq!(
            runtime.get(runtime.variable_ids["N"], &[]),
            &Value::Int(expected),
            "{expression}"
        );
    }
}

#[test]
fn text_builtin_snapshots_reject_wrong_argument_order() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nPRINTSL LOADTEXT(\"test.txt\", OPT(), 0)\nRETURN\n@OPT()\n#FUNCTION\nRETURNF EXISTFILE(\"probe.txt\")\n",
    );
    assert!(matches!(runtime.run(1_000), VmEvent::HostRequest { .. }));
    let mut snapshot = runtime.snapshot();
    Vm::restore(runtime.program.clone(), snapshot.clone()).unwrap();
    let mut changed = false;
    for pending in &mut snapshot.pending_expressions {
        for frame in &mut pending.machine_mut().frames {
            if let crate::vm::ExpressionSink::BuiltinArgument { builtin, order, .. } =
                &mut frame.sink
                && *builtin == builtin_id::LOADTEXT
            {
                *order = crate::vm::BuiltinArgumentOrder::Source;
                changed = true;
            }
        }
    }
    assert!(changed);
    assert!(matches!(
        Vm::restore(runtime.program.clone(), snapshot),
        Err(SnapshotError::Malformed("pending expression"))
    ));
}

#[test]
fn pure_builtin_arguments_follow_active_evaluation_order() {
    let mut vm = vm("#DIM COUNTER\n\
         @SYSTEM_TITLE\n\
         PRINTVL STRCOUNT(SOURCE(), PATTERN())\n\
         PRINTVL CONVERT(NUMBER(), RADIX())\n\
         PRINTVL ALLSAMES(1, 2, NEXTVALUE())\n\
         PRINTVL COUNTER\n\
         RETURN\n\
         @SOURCE()\n\
         #FUNCTIONS\n\
         COUNTER += 1\n\
         RETURNF TOSTR(COUNTER)\n\
         @PATTERN()\n\
         #FUNCTIONS\n\
         COUNTER += 1\n\
         RETURNF \"2\"\n\
         @NUMBER()\n\
         #FUNCTION\n\
         COUNTER += 1\n\
         RETURNF COUNTER\n\
         @RADIX()\n\
         #FUNCTION\n\
         COUNTER += 1\n\
         RETURNF 10\n\
         @NEXTVALUE()\n\
         #FUNCTION\n\
         COUNTER += 1\n\
         RETURNF COUNTER\n");
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "4", "0", "4"]),
        }
    );
}

#[test]
fn reordered_builtins_validate_before_later_arguments() {
    let mut convert = vm("#DIM COUNTER\n\
         @SYSTEM_TITLE\n\
         PRINTVL CONVERT(SOURCE(), RADIX())\n\
         RETURN\n\
         @SOURCE()\n\
         #FUNCTION\n\
         COUNTER += 1\n\
         RETURNF COUNTER\n\
         @RADIX()\n\
         #FUNCTION\n\
         COUNTER += 1\n\
         RETURNF 3\n");
    assert!(matches!(
        convert.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_BUILTIN_RANGE"
    ));
    assert_eq!(
        convert.get(convert.variable_ids["COUNTER"], &[]),
        &Value::Int(1)
    );

    let mut strcount = vm("#DIM COUNTER\n\
         @SYSTEM_TITLE\n\
         PRINTVL STRCOUNT(SOURCE(), PATTERN())\n\
         RETURN\n\
         @SOURCE()\n\
         #FUNCTIONS\n\
         COUNTER += 1\n\
         RETURNF \"x\"\n\
         @PATTERN()\n\
         #FUNCTIONS\n\
         COUNTER += 1\n\
         RETURNF \"[\"\n");
    assert!(matches!(
        strcount.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_BUILTIN_REGEX"
    ));
    assert_eq!(
        strcount.get(strcount.variable_ids["COUNTER"], &[]),
        &Value::Int(1)
    );
}

#[test]
fn getnumb_respects_case_sensitive_variable_names() {
    let mut vm = vm_with_runtime_flags(
        "#DIM foo, 3\n@SYSTEM_TITLE\nPRINTVL GETNUMB(\"foo\", \"missing\")\nRETURN\n",
        &[("IgnoreCase", 0)],
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["-1"]),
        }
    );
}

#[test]
fn getnumb_uses_csv_primary_and_the_second_name_for_erd_lookup() {
    let index = |variable: &str, dimension, name: &str, value, source: &str| IndexName {
        variable: variable.into(),
        dimension,
        name: name.into(),
        index: value,
        source: source.into(),
    };
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![
            index("ABL", 0, "conflict", 9, "ABL.csv"),
            index("CUSTOM", 0, "conflict", 2, "CUSTOM.erd"),
            index("OTHER", 0, "conflict", 7, "OTHER.erd"),
            index("AXIS", 1, "marker", 13, "AXIS@2.erd"),
            index("Foo", 0, "case", 5, "FOO.csv"),
            index("RESULT", 0, "custom", 44, "RESULT.csv"),
        ],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM CUSTOM, 10\n#DIM OTHER, 10\n#DIM AXIS, 10, 20\n#DIM Foo, 10\n#DIM N\n@SYSTEM_TITLE\nN = 0\nPRINTVL GETNUMB(PICK(), \"conflict\")\nPRINTVL N\nN = 0\nPRINTVL GETNUMB(PICKCSV(), \"conflict\")\nN = 0\nPRINTVL GETNUMB(PICKAXIS(), \"marker\")\nPRINTVL GETNUMB(\"Foo\", \"case\")\nPRINTVL GETNUMB(\"FOO\", \"case\")\nPRINTVL GETNUMB(\"RESULT\", \"custom\")\nPRINTVL GETNUMB(\"CDFLAG\", \"\")\nPRINTVL GETNUMB(\"CDFLAG\", \"key\")\nRETURN\n@PICK()\n#FUNCTIONS\nN += 1\nIF N == 1\nRETURNF \"CUSTOM\"\nENDIF\nRETURNF \"OTHER\"\n@PICKCSV()\n#FUNCTIONS\nN += 1\nIF N == 1\nRETURNF \"ABL\"\nENDIF\nRETURNF \"OTHER\"\n@PICKAXIS()\n#FUNCTIONS\nN += 1\nIF N == 1\nRETURNF \"CUSTOM\"\nENDIF\nRETURNF \"AXIS@2\"\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }).unwrap();

    for restore in [false, true] {
        let mut runtime = Vm::new(program.clone());
        let mut output = Vec::new();
        let mut fault = None;
        for _ in 0..10_000 {
            match runtime.run(1) {
                VmEvent::Yield => {}
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Fault { fault: value } => {
                    fault = Some(value.code);
                    break;
                }
                event => panic!("unexpected event: {event:?}"),
            }
            if restore {
                runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
            }
        }
        assert_eq!(
            output,
            text_lines(&["7", "2", "9", "13", "5", "-1", "-1", "-1"])
        );
        assert_eq!(fault.as_deref(), Some("E_GETNUM_DIMENSION"));
    }
}

#[test]
fn getnumb_cdflag_requires_a_dictionary_even_without_index_metadata() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nPRINTVL GETNUMB(\"CDFLAG\", \"\")\nPRINTVL GETNUMB(\"CDFLAG\", \"key\")\nRETURN\n",
    );
    assert!(matches!(runtime.run(100), VmEvent::OutputBatch { ops } if ops == text_lines(&["-1"])));
    assert!(
        matches!(runtime.run(100), VmEvent::Fault { fault } if fault.code == "E_GETNUM_DIMENSION")
    );
}

#[test]
fn existfunction_honors_explicit_case_insensitive_lookup() {
    let mut vm = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nPRINTVL EXISTFUNCTION(\"mixed\", 1)\nPRINTVL EXISTFUNCTION(\"mixed\")\nPRINTVL EXISTFUNCTION(\"eventfirst\", 1)\nRETURN\n@MIXED\nRETURN\n@EVENTFIRST\nRETURN\n",
        &[("IgnoreCase", 0)],
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "0", "0"]),
        }
    );
}

#[test]
fn existfunction_explicit_lookup_keeps_non_expanding_case() {
    let mut vm = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nPRINTVL EXISTFUNCTION(\"Straße\", 1)\nPRINTVL EXISTFUNCTION(\"STRASSE\", 1)\nRETURN\n@Straße\nRETURN\n",
        &[("IgnoreCase", 1)],
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "0"]),
        }
    );
}

#[test]
fn isdefined_uses_configured_macro_name_key() {
    let mut project_config = ProjectConfig::default();
    project_config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(0));
    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            project_config: Some(project_config),
            sources: vec![
                ProgramSource {
                    path: "ERH/MACRO.ERH".into(),
                    text: "#DEFINE token 7\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "ERB/TEST.ERB".into(),
                    text: "@SYSTEM_TITLE\nPRINTVL ISDEFINED(\"token\")\nPRINTVL ISDEFINED(\"TOKEN\")\nRETURN\n".into(),
                    layer: 0,
                },
            ],
            ..ProgramBundle::default()
        })
        .expect("compile macro fixture"),
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "0"]),
        }
    );
}

#[test]
fn metadata_and_dynamic_names_do_not_fold_invalid_utf16() {
    let mut vm = vm(
        "#DIM �\n@SYSTEM_TITLE\nPRINTVL EXISTVAR(\"�\")\nPRINTVL EXISTVAR(UNICODE(55296))\nPRINTVL EXISTFUNCTION(\"�\")\nPRINTVL EXISTFUNCTION(UNICODE(55296))\nTRYCALLFORM %UNICODE(55296)%\nPRINTL returned\nRETURN\n@�\nPRINTL hit\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "0", "1", "0", "returned"]),
        }
    );
}

#[test]
fn dynamic_variable_names_reject_invalid_utf16() {
    let mut get = vm("#DIM �\n@SYSTEM_TITLE\n� = 7\nPRINTVL GETVAR(UNICODE(55296))\nRETURN\n");
    assert!(matches!(
        get.run(100),
        VmEvent::Fault { fault } if fault.code == "E_DYNAMIC_VARIABLE"
    ));

    let mut set = vm("#DIM �\n@SYSTEM_TITLE\n� = 7\nPRINTVL SETVAR(UNICODE(55296), 9)\nRETURN\n");
    assert!(matches!(
        set.run(100),
        VmEvent::Fault { fault } if fault.code == "E_DYNAMIC_VARIABLE"
    ));
}

#[test]
fn identifier_builtins_reject_invalid_utf16_names() {
    let mut varsize = vm("#DIM �, 2\n@SYSTEM_TITLE\nPRINTVL VARSIZE(UNICODE(55296))\nRETURN\n");
    assert!(matches!(
        varsize.run(100),
        VmEvent::Fault { fault } if fault.code == "E_VARSIZE_VARIABLE"
    ));

    let mut getnumb =
        vm("#DIM �, 2\n@SYSTEM_TITLE\nPRINTVL GETNUMB(UNICODE(55296), \"missing\")\nRETURN\n");
    assert!(matches!(
        getnumb.run(100),
        VmEvent::Fault { fault } if fault.code == "E_GETNUMB_VARIABLE"
    ));

    let mut arraycopy =
        vm("#DIM �, 2\n#DIM DEST, 2\n@SYSTEM_TITLE\nARRAYCOPY UNICODE(55296), \"DEST\"\nRETURN\n");
    assert!(matches!(
        arraycopy.run(100),
        VmEvent::Fault { fault } if fault.code == "E_ARRAYCOPY_SOURCE"
    ));

    let mut sort = vm(
        "#DIM �, 2\n#DIM KEY, 2\n#DIMS NAMES, 1\n@SYSTEM_TITLE\nNAMES:0 = \"KEY\"\nPRINTVL ARRAYMSORTEX(UNICODE(55296), NAMES, 1, 2)\nRETURN\n",
    );
    assert!(matches!(
        sort.run(100),
        VmEvent::Fault { fault } if fault.code == "E_ARRAYMSORTEX_KEY"
    ));
}

#[test]
fn dynamic_label_names_reject_invalid_utf16_aliases() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nGOTOFORM %UNICODE(55296)%\nPRINTL wrong\nRETURN\n@�\nPRINTL hit\nRETURN\n",
    );
    assert!(matches!(
        vm.run(100),
        VmEvent::Fault { fault } if fault.code == "E_GOTO_UNKNOWN"
    ));
}

#[test]
fn flowinputs_preserves_invalid_utf16_default() {
    let mut vm = vm("@SYSTEM_TITLE\nRESULT = FLOWINPUTS(1, UNICODE(55296))\nRETURN\n");
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
    assert_eq!(vm.flow_input.default_string.to_utf16(), [0xd800]);
}

#[test]
fn dynamic_form_respects_ignored_triple_symbols() {
    let mut vm = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nPRINTSL STRFORM(\"***+++===///$$$\")\nRETURN\n",
        &[("SystemIgnoreTripleSymbol", 1)],
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["***+++===///$$$"]),
        }
    );
}

#[test]
fn function_names_keep_source_spelling_for_introspection_and_enumeration() {
    let mut vm = vm_with_runtime_flags(
        "#DIMS NAMES, 1\n@SYSTEM_TITLE\nPRINTVL ENUMFUNCBEGINSWITH(\"mix\", NAMES)\nPRINTSL NAMES:0\nCALLFORM %NAMES:0%\nRETURN\n@MiXeD\nPRINTSL GETDOINGFUNCTION()\nPRINTSL __FUNCTION__\nPRINTL reached\nRETURN\n",
        &[("IgnoreCase", 0)],
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "MiXeD", "MiXeD", "MiXeD", "reached"]),
        }
    );
    assert!(matches!(vm.run(1_000), VmEvent::Halt { .. }));
}

#[test]
fn varsize_rejects_rand_in_command_expression_and_constant_paths() {
    let command = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nVARSIZE RAND\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    });
    assert!(match command {
        Ok(program) => program.skipped_functions.iter().any(|function| function
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VARSIZE_ARRAY")),
        Err(diagnostics) => diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VARSIZE_ARRAY"),
    });

    let mut expression = vm("@SYSTEM_TITLE\nPRINTVL VARSIZE(\"RAND\")\nRETURN\n");
    assert!(matches!(
        expression.run(100),
        VmEvent::Fault { fault } if fault.code == "E_VARSIZE_ARRAY"
    ));

    let constant = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERH/TEST.ERH".into(),
            text: "#DIM CONST SIZE = VARSIZE(\"RAND\")\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    });
    assert!(constant.is_err());
}

#[test]
fn mixed_case_local_array_parameters_keep_body_bindings() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL SHOW, 4, 7\nRETURN\n@SHOW(sampleValues:0 = 0, sampleValues:1 = 0)\n#DIM DYNAMIC sampleValues, 2\nPRINTFORML {SAMPLEVALUES:0}:{sampleValues:1}\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "4:7".into() }, OutputOp::Newline],
        }
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn qualified_function_locals_use_owner_storage() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nLOCAL@WORK:0 = 7\nLOCALS@WORK:0 = before\nCALL WORK, 42\nPRINTFORML {LOCAL@WORK:0}:{ARG@WORK:0}\nPRINTSL LOCALS@WORK:0\nPRINTVL GETVAR(\"ARG@WORK:0\")\nRETURN\n@WORK, ARG:0\nLOCAL@WORK:0 += ARG:0\nLOCALS@WORK:0 = after\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["49:42", "after", "42"]),
        }
    );
    assert!(matches!(vm.run(1_000), VmEvent::Halt { .. }));
}

#[test]
fn qualified_locals_resolve_after_macros_and_in_dynamic_forms() {
    let mut config = ProjectConfig::default();
    config.runtime_values.insert(
        "CompatiFunctionNoignoreCase".into(),
        brera_core::ProjectConfigValue::Int(1),
    );
    let mut vm = Vm::new(compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(config),
        sources: vec![
            ProgramSource { path: "ERB/MACROS.ERH".into(), layer: 0, text: "#DEFINE OWNER_CELL LOCAL@Mixed:0\n".into() },
            ProgramSource { path: "ERB/TEST.ERB".into(), layer: 0,
                text: "@SYSTEM_TITLE\nLOCAL@Mixed:0 = 3\nLOCAL@MIXED:0 = 5\nX = OWNER_CELL\nPRINTVL X\nPRINTSL STRFORM(\"{LOCAL@Mixed:0}:{LOCAL@MIXED:0}\")\nPRINTVL GETVAR(\"LOCAL@Mixed:0\")\nRETURN\n@Mixed\nRETURN\n@MIXED\nRETURN\n".into() },
        ],
        ..ProgramBundle::default()
    }).unwrap());
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["3", "3:5", "3"])
        }
    );
    vm.mutate_variables(&[("LOCAL@Mixed".into(), Value::Int(9))])
        .unwrap();
    assert_eq!(vm.get(vm.variable_ids["LOCAL@Mixed"], &[0]), &Value::Int(9));
    assert_eq!(vm.get(vm.variable_ids["LOCAL@MIXED"], &[0]), &Value::Int(5));
}

#[test]
fn event_handlers_share_qualified_local_storage() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALLEVENT EVENTFIRST\nPRINTVL LOCAL@EVENTFIRST:999\nRETURN\n@EVENTFIRST\n#LOCALSIZE 4\nLOCAL:999 += 1\nRETURN\n@EVENTFIRST\n#LOCALSIZE 1501\nLOCAL:999 += 1\nRETURN\n",
    );
    assert_eq!(
        vm.program.variable_layouts[vm.variable_ids["LOCAL@EVENTFIRST"] as usize].dimensions,
        [1000]
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["2"])
        }
    );
}

#[test]
fn undeclared_local_owners_use_the_callers_size_and_survive_snapshots() {
    let mut vm = vm(
        "@SYSTEM_TITLE\n#LOCALSIZE 4\n#DIM COPY = LOCAL@UNDECLARED:3\nLOCAL@UNDECLARED:3 = 7\nLOCALS@UNDECLARED = hello\nINPUT\nPRINTFORML {LOCAL@UNDECLARED:3}:%LOCALS@UNDECLARED%\nRETURN\n",
    );
    let generation = run_to_input(&mut vm);
    let variable = vm.variable_ids["LOCAL@UNDECLARED"];
    assert_eq!(
        vm.program.variable_layouts[variable as usize].dimensions,
        [4]
    );
    let mut restored = Vm::restore(vm.program.clone(), vm.snapshot()).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        restored.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["7:hello"])
        }
    );
}

#[test]
fn input_sites_distinguish_script_input_instructions_and_survive_snapshots() {
    let mut vm = vm("@SYSTEM_TITLE\nINPUT\nINPUTS\nRETURN\n");
    let VmEvent::NeedInput {
        generation,
        input_site: first_site,
        kind: first_kind,
        ..
    } = vm.run(100)
    else {
        panic!("expected first input");
    };
    assert_eq!(first_kind, crate::InputKind::Integer);
    assert!(
        first_site
            .as_deref()
            .is_some_and(|site| site.starts_with("script:"))
    );

    let mut invalid = vm.snapshot();
    invalid.waiting.as_mut().unwrap().input_site = None;
    assert!(matches!(
        Vm::restore(vm.program.clone(), invalid),
        Err(SnapshotError::Malformed("call or input state"))
    ));
    let restored = Vm::restore(vm.program.clone(), vm.snapshot()).unwrap();
    let restored_event = restored.restore_event().expect("restored input wait");
    let VmEvent::NeedInput {
        input_site: restored_site,
        ..
    } = restored_event
    else {
        panic!("expected restored input");
    };
    assert_eq!(restored_site, first_site);

    vm.resume_input(generation, Value::Int(1)).unwrap();
    let VmEvent::NeedInput {
        input_site: second_site,
        kind: second_kind,
        ..
    } = vm.run(100)
    else {
        panic!("expected second input");
    };
    assert_eq!(second_kind, crate::InputKind::String);
    assert_ne!(second_site, first_site);
}

#[test]
fn repeated_script_input_keeps_its_site_key() {
    let mut vm = vm("@SYSTEM_TITLE\n$LOOP\nINPUT\nIF RESULT == 0\nGOTO LOOP\nENDIF\nRETURN\n");
    let VmEvent::NeedInput {
        generation,
        input_site: first_site,
        ..
    } = vm.run(100)
    else {
        panic!("expected first input");
    };
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::NeedInput {
        input_site: second_site,
        ..
    } = vm.run(100)
    else {
        panic!("expected repeated input");
    };
    assert_eq!(second_site, first_site);
}

#[test]
fn input_site_survives_user_function_argument_evaluation() {
    let mut vm = vm(
        "@SYSTEM_TITLE\n$LOOP\nINPUT DEFAULT_VALUE(7)\nIF RESULT == 0\nGOTO LOOP\nENDIF\nRETURN\n@DEFAULT_VALUE(V)\n#FUNCTION\nRETURNF V\n",
    );
    let VmEvent::NeedInput {
        generation,
        input_site: first_site,
        ..
    } = vm.run(100)
    else {
        panic!("expected first input");
    };
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::NeedInput {
        input_site: second_site,
        ..
    } = vm.run(100)
    else {
        panic!("expected repeated input");
    };
    assert_eq!(second_site, first_site);
}

#[test]
fn breakbutton_emits_a_button_generation_invalidation_op() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTBUTTON \"old\", 1\nBREAKBUTTON\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output batch");
    };
    assert!(ops.iter().any(|op| matches!(op, OutputOp::BreakButton)));
}

#[test]
fn standard_argument_arrays_grow_to_fit_parameter_slots() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL WORK, 7, \"text\"\nPRINTVL GETVAR(\"ARG@WORK:150\")\nRETURN\n@WORK, ARG:150, ARGS:120\nPRINTFORML {ARG:150}:%ARGS:120%\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["7:text", "7"])
        }
    );
}

#[test]
fn executes_compiled_expressions() {
    let mut vm = vm("@SYSTEM_TITLE\nX = 2\nPRINTVL X * 5\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "10".into() }, OutputOp::Newline]
        }
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn qualified_argument_storage_preserves_private_shadowing() {
    let mut vm = vm(
        "#DIM VALUE = 5\n#DIM ARG, 2\n@SYSTEM_TITLE\nCALL WORK, 7\nPRINTVL VALUE\nRETURN\n@WORK, VALUE\n#DIM VALUE\n#DIM ARG = 3\nVALUE += ARG\nPRINTVL VALUE\nPRINTVL GETVAR(\"VALUE\")\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["10", "10", "5"])
        }
    );
}

#[test]
fn signed_minimum_division_overflow_faults() {
    for source in [
        "#DIM A\n@SYSTEM_TITLE\nA = -9223372036854775807 - 1\nPRINTVL A / -1\nRETURN\n",
        "@SYSTEM_TITLE\nPRINTVL MINIMUM() / -1\nRETURN\n@MINIMUM()\n#FUNCTION\nRETURNF -9223372036854775807 - 1\n",
        "#DIM A\n@SYSTEM_TITLE\nA = -9223372036854775807 - 1\nPRINTVL A % -1\nRETURN\n",
        "@SYSTEM_TITLE\nPRINTVL MINIMUM() % -1\nRETURN\n@MINIMUM()\n#FUNCTION\nRETURNF -9223372036854775807 - 1\n",
    ] {
        let mut vm = vm(source);
        assert!(matches!(
            vm.run(100),
            VmEvent::Fault { fault } if fault.code == "E_DIV_OVERFLOW"
        ));
    }
}

#[test]
fn compatibility_allows_omitted_nondefault_function_arguments() {
    let source = "#DIM INPUTVALUE\n@SYSTEM_TITLE\nPRINTVL GETMETH(\"VALUE\")\nRETURN\n@VALUE(INPUTVALUE)\n#FUNCTION\nRETURNF INPUTVALUE\n";
    let mut strict = vm(source);
    assert!(matches!(
        strict.run(100),
        VmEvent::Fault { fault } if fault.code == "E_CALL_ARG_OPTIONAL"
    ));

    let mut compatible = vm_with_runtime_flags(source, &[("CompatiFuncArgOptional", 1)]);
    assert_eq!(
        compatible.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["0"])
        }
    );
}

#[test]
fn omitted_standard_and_private_parameters_receive_type_defaults() {
    let mut vm = vm("@SYSTEM_TITLE\nARG = 99\nARGS = stale\nCALL SHOW\nRETURN\n\
         @SHOW(ARG:0, ARGS:0, VALUE, TEXT)\n#DIM VALUE = 9\n#DIMS TEXT = \"initial\"\n\
         PRINTFORML {ARG}:{VALUE}[%ARGS%][%TEXT%]\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["0:0[][]"]),
        }
    );
}

#[test]
fn function_argument_autoconversion_is_configurable() {
    let source = "@SYSTEM_TITLE\nPRINTSL GETMETHS(\"VALUE\", \"\", 42)\nRETURN\n@VALUE(TEXT)\n#DIMS TEXT\n#FUNCTIONS\nRETURNF TEXT\n";
    let mut strict = vm(source);
    assert!(matches!(
        strict.run(100),
        VmEvent::Fault { fault } if fault.code == "E_CALL_ARG_TYPE"
    ));

    let mut compatible = vm_with_runtime_flags(source, &[("CompatiFuncArgAutoConvert", 1)]);
    assert_eq!(
        compatible.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["42"])
        }
    );
}

#[test]
fn compat_rand_accepts_omitted_and_zero_arguments() {
    let mut compatible = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nPRINTVL RAND:0\nPRINTVL RAND\nRETURN\n",
        &[("CompatiRAND", 1)],
    );
    assert_eq!(
        compatible.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["0", "0"])
        }
    );
}

#[test]
fn times_not_rigorous_uses_f64_rounding() {
    let source = "#DIM X\n@SYSTEM_TITLE\nX = 9007199254740993\nTIMES X, 1.0\nPRINTVL X\nRETURN\n";
    let mut strict = vm(source);
    assert_eq!(
        strict.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["9007199254740993"])
        }
    );

    let mut compatible = vm_with_runtime_flags(source, &[("TimesNotRigorousCalculation", 1)]);
    assert_eq!(
        compatible.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["9007199254740992"])
        }
    );
}

#[test]
fn times_static_factors_follow_dotnet_double_parsing() {
    let source = "#DIM X\n@SYSTEM_TITLE\nX = 10\nTIMES X, 0.29999999999999999\nPRINTVL X\nX = 10\nTIMES X, 0.99999999999999999\nPRINTVL X\nRETURN\n";
    let mut strict = vm(source);
    assert_eq!(
        strict.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["3", "10"])
        }
    );

    let mut compatible = vm_with_runtime_flags(source, &[("TimesNotRigorousCalculation", 1)]);
    assert_eq!(
        compatible.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["3", "10"])
        }
    );
}

#[test]
fn times_static_decimal_overflow_faults_before_long_fallback() {
    let mut decimal_overflow =
        vm("#DIM X\n@SYSTEM_TITLE\nX = 9223372036854775807\nTIMES X, 1e20\nRETURN\n");
    assert!(matches!(
        decimal_overflow.run(100),
        VmEvent::Fault { fault } if fault.code == "E_TIMES_OVERFLOW"
    ));

    let mut long_overflow =
        vm("#DIM X\n@SYSTEM_TITLE\nX = 9223372036854775807\nTIMES X, 2.0\nPRINTVL X\nRETURN\n");
    assert_eq!(
        long_overflow.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["-9223372036854775808"])
        }
    );
}

#[test]
fn dynamic_function_lookup_respects_function_case_compatibility() {
    let mut vm = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nCALLFORM Mixed\nRETURN\n@Mixed\nPRINTL mixed\nRETURN\n@MIXED\nPRINTL upper\nRETURN\n",
        &[("CompatiFunctionNoignoreCase", 1)],
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["mixed"])
        }
    );

    let mut vm = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nCALLFORM mixed\nRETURN\n@Mixed\nRETURN\n",
        &[("CompatiFunctionNoignoreCase", 1)],
    );
    assert!(matches!(
        vm.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_CALL_TARGET"
    ));
}

#[test]
fn returnform_accepts_one_trailing_separator_and_requires_integer_results() {
    let mut trailing = vm("@SYSTEM_TITLE\nCALL RETURN_ONE\nPRINTVL RESULT:0\nRETURN\n\
         @RETURN_ONE\nRETURNFORM 1,\n");
    assert_eq!(
        trailing.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"]),
        }
    );

    let mut typed = vm(
        "#DIMS R21_VALUE\n@SYSTEM_TITLE\nR21_VALUE '= UNICODE(34) + \"7\" + UNICODE(34)\nPRINTFORML expression=[%R21_VALUE%]\nCALL RETURN_VALUE\nRETURN\n\
         @RETURN_VALUE\nRETURNFORM %R21_VALUE%\n",
    );
    assert_eq!(
        typed.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["expression=[\"7\"]"]),
        }
    );
    assert!(matches!(
        typed.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_RETURNFORM_SYNTAX"
    ));

    for form in [",", ",1", "1,,"] {
        let mut invalid = vm(&format!(
            "#DIMS R21_FORM\n@SYSTEM_TITLE\nR21_FORM '= \"{form}\"\nCALL RETURN_FORM\nRETURN\n\
             @RETURN_FORM\nRETURNFORM %R21_FORM%\n"
        ));
        assert!(
            matches!(
                invalid.run(1_000),
                VmEvent::Fault { fault } if fault.code == "E_RETURNFORM_SYNTAX"
            ),
            "RETURNFORM {form:?} should reject an empty field"
        );
    }
}

#[test]
fn formed_targets_preserve_interpolated_outer_whitespace() {
    let mut call = vm(
        "#DIMS R21_NAME\n@SYSTEM_TITLE\nR21_NAME '= \" R21_TARGET \"\nPRINTFORML name=[%R21_NAME%]\nTRYCALLFORM %R21_NAME%\nPRINTL missed\nRETURN\n\
         @R21_TARGET\nPRINTL hit\nRETURN\n",
    );
    assert_eq!(
        call.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["name=[ R21_TARGET ]", "missed"]),
        }
    );

    let mut goto = vm(
        "#DIMS R21_NAME\n@SYSTEM_TITLE\nR21_NAME '= \" R21_JUMP \"\nPRINTFORML name=[%R21_NAME%]\nTRYGOTOFORM %R21_NAME%\nPRINTL missed\nRETURN\n\
         $R21_JUMP\nPRINTL hit\nRETURN\n",
    );
    assert_eq!(
        goto.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["name=[ R21_JUMP ]", "missed"]),
        }
    );

    let mut exists = vm(
        "@SYSTEM_TITLE\nPRINTVL EXISTFUNCTION(\"R21_TARGET\")\nPRINTVL EXISTFUNCTION(\" R21_TARGET \")\n\
         PRINTVL EXISTFUNCTION(\"R21_TARGET\", 1)\nPRINTVL EXISTFUNCTION(\" R21_TARGET \", 1)\nRETURN\n\
         @R21_TARGET\nRETURN\n",
    );
    assert_eq!(
        exists.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "0", "1", "0"]),
        }
    );
}

#[test]
fn unresolved_expression_calls_only_fault_when_evaluated() {
    let source = "@SYSTEM_TITLE\nPRINTVL SAFE(1)\nRETURN\n\
        @SAFE(ARG)\n#FUNCTION\nIF ARG\nRETURNF 7\nELSEIF MISSING(ARG) || [[MISSING(ALIAS)]]\nRETURNF 8\nENDIF\nRETURNF 9\n";
    let mut runtime = vm(source);
    let VmEvent::OutputBatch { ops } = runtime.run(100) else {
        panic!("expected output from the reachable branch");
    };
    assert_eq!(output_text(&ops), "7");
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));

    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL MISSING(0)\nRETURN\n");
    assert!(matches!(
        vm.run(100),
        VmEvent::Fault { fault } if fault.code == "E_GETMETH_TARGET"
    ));
}

#[test]
fn varset_resets_private_scalars_between_reentrant_calls() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL COUNT_BYTES(65535)\nCALL COUNT_BYTES(65535)\nRETURN\n\
         @COUNT_BYTES(VALUE)\n#DIM VALUE\n#DIM COUNT\n#DIM BYTES, 3\n\
         VARSET COUNT\nWHILE VALUE > 0\nBYTES:COUNT = VALUE & 0xFF\nVALUE = VALUE >> 8\nCOUNT++\nWEND\n\
         PRINTVL COUNT\nRETURN\n",
    );
    let function = vm
        .program
        .functions
        .iter()
        .find(|function| function.name == "COUNT_BYTES")
        .expect("COUNT_BYTES");
    let count = function.local_variables[function
        .local_names
        .iter()
        .position(|name| name == "COUNT")
        .expect("COUNT")];
    vm.data.dense_variables[count as usize] = None;
    let VmEvent::OutputBatch { ops } = vm.run(10_000) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "2\n2");
}

#[test]
fn executes_the_first_statement_of_a_true_if_block() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nMASTER = 0\nIF NO:MASTER == 0\n MAXBASE:MASTER:0 = 2000\n MAXBASE:MASTER:1 = 1200\nENDIF\nPRINTFORM {MAXBASE:MASTER:0}/{MAXBASE:MASTER:1}\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops, .. } = vm.run(100) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "2000/1200");
}

#[test]
fn executes_prefix_and_postfix_variable_mutation() {
    let mut vm = vm(
        "#DIM VALUES, 10\n#DIM INDEX\n@SYSTEM_TITLE\nINDEX = 2\nPRINTVL INDEX++\nPRINTVL INDEX\nPRINTVL ++INDEX\nVALUES:(INDEX++) = 7\nPRINTVL INDEX\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected mutation output");
    };
    assert_eq!(output_text(&ops), "2\n3\n4\n5");
    assert_eq!(vm.get(vm.variable_ids["VALUES"], &[4]), &Value::Int(7));
}

#[test]
fn multiple_assignment_resolves_named_indices() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![IndexName {
            variable: "VALUES".into(),
            dimension: 0,
            name: "Second".into(),
            index: 1,
            source: "VALUES.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM VALUES, 3\n#DIMS NAME\n@SYSTEM_TITLE\nNAME = \"Second\"\nVALUES:NAME = 7, 8\nPRINTVL VALUES:0\nPRINTVL VALUES:1\nPRINTVL VALUES:2\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["0", "7", "8"]),
        }
    );
}

#[test]
fn multiple_assignment_rejects_unknown_named_indices() {
    let mut vm = vm(
        "#DIM VALUES, 3\n#DIMS NAME\n@SYSTEM_TITLE\nNAME = \"Missing\"\nVALUES:NAME = 1, 2\nRETURN\n",
    );
    assert!(matches!(
        vm.run(100),
        VmEvent::Fault { fault } if fault.code == "E_INDEX_RANGE"
    ));
}

#[test]
fn multiple_assignment_starts_at_the_last_dimension_index() {
    let mut vm = vm(
        "#DIM VALUES, 2, 2\n@SYSTEM_TITLE\nVALUES:1:0 = 7, 8\nPRINTVL VALUES:1:0\nPRINTVL VALUES:1:1\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["7", "8"]),
        }
    );
}

#[test]
fn multiple_assignment_keeps_character_indices() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![IndexName {
            variable: "MAXBASE".into(),
            dimension: 0,
            name: "Third".into(),
            index: 2,
            source: "MAXBASE.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIMS NAME\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nNAME = \"Third\"\nMAXBASE:1:NAME = 7, 8\nPRINTVL MAXBASE:1:2\nPRINTVL MAXBASE:1:3\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["7", "8"]),
        }
    );
}

#[test]
fn indexed_assignments_follow_operator_specific_order() {
    let mut vm = vm(
        "#DIM A, 10\n#DIM I\n@SYSTEM_TITLE\nA:INC() += INC()\nPRINTVL I\nPRINTVL A:2\nI = 0\nA:INC() = INC(), INC()\nPRINTVL I\nPRINTVL A:1\nPRINTVL A:2\nPRINTVL A:3\nPRINTVL A:4\nRETURN\n@INC()\n#FUNCTION\nI += 1\nRETURNF I\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["3", "0", "3", "0", "0", "1", "2"]),
        }
    );
}

#[test]
fn dynamic_variable_access_resolves_named_indices() {
    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            index_names: vec![IndexName {
                variable: "A".into(),
                dimension: 0,
                name: "PICK".into(),
                index: 2,
                source: "A.csv".into(),
            }],
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "#DIM A, 3\n#DIMS IDX, 1\n#DIM DUMMY\n@SYSTEM_TITLE\nA:0 = 3\nA:1 = 5\nA:2 = 8\nIDX:0 = \"PICK\"\nPRINTVL GETVAR(\"A:(IDX:0)\")\nPRINTVL SETVAR(\"A:(IDX:0)\", 99)\nPRINTFORML {A:0}|{A:1}|{A:2}\nDUMMY = VARSETEX(\"A:PICK\", 7)\nPRINTFORML {A:0}|{A:1}|{A:2}\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap(),
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["8", "1", "3|5|99", "7|7|7"]),
        }
    );
}

#[test]
fn mutation_commands_re_evaluate_targets_at_reference_boundaries() {
    let mut bit_vm = vm(
        "#DIM A, 10\n#DIM I\n@SYSTEM_TITLE\nI = 0\nSETBIT A:INC(), INC(), INC()\nPRINTVL I\nPRINTVL A:1\nPRINTVL A:2\nPRINTVL A:3\nRETURN\n@INC()\n#FUNCTION\nI += 1\nRETURNF I\n",
    );
    assert_eq!(
        bit_vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["6", "0", "0", "2"]),
        }
    );

    let mut shift_vm = vm(
        "#DIM A, 3\n#DIM I\n@SYSTEM_TITLE\nA = 1, 2, 3\nI = 0\nARRAYSHIFT A, INC(), INC(), INC(), INC()\nPRINTVL I\nPRINTFORML {A:0},{A:1},{A:2}\nRETURN\n@INC()\n#FUNCTION\nI += 1\nRETURNF I\n",
    );
    assert_eq!(
        shift_vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["4", "1,2,4"]),
        }
    );
}

#[test]
fn array_range_arguments_use_active_int32_narrowing() {
    let mut vm = vm("#DIM A, 3\n\
         @SYSTEM_TITLE\n\
         A = 1, 2, 3\n\
         ARRAYSHIFT A, 4294967296, 9\n\
         ARRAYSORT A, FORWARD, 0, 4294967296\n\
         PRINTFORML {A:0},{A:1},{A:2}\n\
         RETURN\n");
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1,2,3"]),
        }
    );
}

#[test]
fn times_re_evaluates_target_for_the_write() {
    let mut vm = vm(
        "#DIM A, 4\n#DIM I\n@SYSTEM_TITLE\nA:1 = 10\nA:2 = 5\nI = 0\nTIMES A:INC(), 2\nPRINTVL I\nPRINTVL A:1\nPRINTVL A:2\nRETURN\n@INC()\n#FUNCTION\nI += 1\nRETURNF I\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["2", "10", "20"]),
        }
    );
}

#[test]
fn dynamic_variable_names_are_evaluated_for_diagnostics_and_resolution() {
    let mut vm = vm(
        "#DIM A, 1\n#DIM B, 1\n#DIM I\n@SYSTEM_TITLE\nA:0 = 1\nB:0 = 2\nPRINTVL GETVAR(NAME())\nPRINTVL I\nRETURN\n@NAME()\n#FUNCTIONS\nI += 1\nIF I == 1\nRETURNF \"A:0\"\nENDIF\nRETURNF \"B:0\"\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["2", "2"]),
        }
    );
}

#[test]
fn large_varsetex_range_yields_between_chunks() {
    let mut vm = vm(
        "#DIM VALUES, 300\n#DIM DUMMY\n@SYSTEM_TITLE\nDUMMY = VARSETEX(\"VALUES\", 7)\nPRINTFORML {VALUES:0}|{VALUES:255}|{VALUES:256}|{VALUES:299}\nRETURN\n",
    );
    assert!(matches!(vm.run(1_000), VmEvent::Yield));
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).expect("restore VARSETEX continuation");
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["7|7|7|7"]),
        }
    );
}

#[test]
fn title_loaddata_enters_the_shop_input_loop() {
    let mut vm = default_title_vm(
        "@TITLE_LOADGAME\nLOADDATA 0\nRETURN\n@EVENTLOAD\nPRINTL loaded\n@SHOW_SHOP\nPRINTL shop\n@USERSHOP\nRETURN\n",
        1,
    );
    assert!(matches!(vm.run(1_000), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(1_000) else {
        panic!("expected title input");
    };
    let document = vm.save_document("slot zero".into()).unwrap();
    vm.resume_input(generation, Value::Int(1)).unwrap();
    let VmEvent::HostRequest { id, request } = vm.run(1_000) else {
        panic!("expected LOADDATA request");
    };
    assert!(matches!(request, HostRequest::ReadSaveData { .. }));
    vm.resume_host(
        id,
        HostResponse::SaveData {
            document: Some(document),
        },
    )
    .unwrap();
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected title LOADDATA event: {event:?}"),
        }
    }
    assert_eq!(vm.system_phase, super::RuntimePhase::Shop);
}

#[test]
fn dynamic_local_declaration_initializes_its_runtime_storage() {
    let mut vm = vm("@SYSTEM_TITLE\nVARI VALUE = 42\nPRINTVL VALUE\nRETURN\n");
    let function = &vm.program.functions[0];
    let variable = function.local_variables[function
        .local_names
        .iter()
        .position(|name| name == "VALUE")
        .unwrap()] as usize;
    assert_eq!(vm.run(1), VmEvent::Yield);
    assert_eq!(
        vm.data.dense_variables[variable].as_ref().unwrap()[0],
        Value::Int(42)
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "42".into() }, OutputOp::Newline,]
        }
    );
}

#[test]
fn initializes_mutable_indices_declared_in_erh_headers() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "ERB/INDEX.ERH".into(),
                text: "#DIM na_OGName = 0\n#DIM na_Name = 2\n#DIM na_Callname = 3\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nPRINTVL na_OGName\nPRINTVL na_Name\nPRINTVL na_Callname\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected ERH initializer output");
    };
    assert_eq!(output_text(&ops), "0\n2\n3");
}

#[test]
fn counted_loop_temporaries_are_unique_across_source_files() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "ERB/OUTER.ERB".into(),
                text: "#DIM CALLS\n@SYSTEM_TITLE\nFOR LOCAL:0, 0, 20\nCALL INNER(LOCAL:0)\nCALLS++\nNEXT\nPRINTVL CALLS\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/INNER.ERB".into(),
                text: "@INNER(LIMIT)\n#DIM LIMIT\nFOR LOCAL:0, 0, LIMIT\nNEXT\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(10_000) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "20");
}

#[test]
fn input_arguments_share_the_expression_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nTINPUT SLOW(25), SLOW(7), 0, \"too late\", 1\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 20\nNEXT\nRETURNF V\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).unwrap();
    for _ in 0..300 {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::NeedInput {
                timeout_ms,
                display_time_remain,
                timeout_message,
                can_click,
                ..
            } => {
                assert_eq!(timeout_ms, Some(25));
                assert!(!display_time_remain);
                assert_eq!(timeout_message.as_deref(), Some("too late"));
                assert!(can_click);
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("timed input expressions did not complete");
}

#[test]
fn console_state_arguments_share_the_expression_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCLEARLINE SLOW(2)\nREDRAW SLOW(1)\nSETCOLOR SLOW(1), SLOW(2), SLOW(3)\nDRAWLINEFORM {SLOW(9)}\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 5\nNEXT\nRETURNF V\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).unwrap();
    let mut output = Vec::new();
    for _ in 0..300 {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                output.extend(ops);
                if output.len() == 4 {
                    assert_eq!(
                        output,
                        vec![
                            OutputOp::Clear { lines: 2 },
                            OutputOp::Redraw { mode: 1 },
                            OutputOp::Color {
                                rgb: Some(0x010203)
                            },
                            OutputOp::Rule {
                                pattern: Some("9".into())
                            },
                        ]
                    );
                    return;
                }
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("console state expressions did not complete");
}

#[test]
fn scalar_command_arguments_share_the_expression_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nSTRLEN SLOW()\nPRINTVL RESULT\nRETURN\n@SLOW()\n#FUNCTIONS\n#DIM I\nFOR I, 0, 10\nNEXT\nRETURNF \"abc\"\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).unwrap();
    for _ in 0..100 {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "3".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("scalar command expression did not complete");
}

#[test]
fn assignment_targets_share_the_expression_scheduler() {
    let mut vm = vm(
        "#DIM A, 10\n@SYSTEM_TITLE\nA:SLOW(2) = SLOW(7)\nA:SLOW(2) += SLOW(3)\nTIMES A:SLOW(2), 2\nPRINTVL A:2\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 5\nNEXT\nRETURNF V\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program.clone(), vm.snapshot()).unwrap();
    for _ in 0..300 {
        match vm.run(1) {
            VmEvent::Yield => {
                vm = Vm::restore(program.clone(), vm.snapshot()).unwrap();
            }
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "20".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("assignment target expressions did not complete");
}

#[test]
fn multiple_assignment_rhs_and_target_survive_snapshot_restore() {
    let mut vm = vm(
        "#DIM A, 10\n@SYSTEM_TITLE\nA:SLOW(2) = SLOW(7), SLOW(8)\nPRINTVL A:2\nPRINTVL A:3\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 5\nNEXT\nRETURNF V\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program.clone(), vm.snapshot()).unwrap();
    let mut output = Vec::new();
    for _ in 0..300 {
        match vm.run(1) {
            VmEvent::Yield => {
                vm = Vm::restore(program.clone(), vm.snapshot()).unwrap();
            }
            VmEvent::OutputBatch { ops } => {
                output.extend(ops);
                if output == text_lines(&["7", "8"]) {
                    return;
                }
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("multiple assignment expressions did not complete");
}

#[test]
fn local_command_expressions_share_the_expression_scheduler() {
    let mut vm = vm(
        "#DIM A, 4\n#DIMS PARTS, 3\n#DIM COUNT, 2\n@SYSTEM_TITLE\nVARI D = SLOW(6)\nVARSET A, SLOW(7), SLOW(0), SLOW(1)\nA:SLOW(1) = SLOW(4), SLOW(A:1 + 1)\nSPLIT \"a,b\", \",\", PARTS, COUNT:SLOW(1)\nPRINTVL A:0\nPRINTVL A:1\nPRINTVL A:2\nPRINTVL D\nPRINTVL COUNT:1\nPRINTSL PARTS:0\nPRINTSL PARTS:1\nCALL SHOW, SLOW(8)\nCALLFORM SHOW_{SLOW(0)}, 9\nGOTOFORM ROUTE_{SLOW(2)}\nPRINTL wrong\n$ROUTE_2\nPRINTL reached\nRETURN\n@SHOW, ARG:0\nPRINTVL ARG:0\nRETURN\n@SHOW_0, ARG:0\nPRINTVL ARG:0\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 5\nNEXT\nRETURNF V\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).unwrap();
    let mut output = Vec::new();
    for _ in 0..500 {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                output.extend(ops);
                if output == text_lines(&["7", "4", "1", "6", "2", "a", "b", "8", "9", "reached"]) {
                    return;
                }
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("local command expressions did not complete");
}

#[test]
fn for_loop_updates_an_indexed_loop_variable() {
    let mut vm =
        vm("@SYSTEM_TITLE\nFOR LOCAL:0, 0, 3\nPRINTVL LOCAL:0\nNEXT\nPRINTVL LOCAL:0\nRETURN\n");
    let mut output = Vec::new();
    for _ in 0..100 {
        match vm.run(10) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["0", "1", "2", "3"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("indexed FOR loop did not complete");
}

#[test]
fn for_loop_captures_its_end_before_the_body_changes_result() {
    let mut vm = vm(
        "#DIMS PARTS, 8\n@SYSTEM_TITLE\nRESULT = 4\nFOR LOCAL, 0, RESULT\nSPLIT \"a,b\", \",\", PARTS\nPRINTVL LOCAL\nNEXT\nRETURN\n",
    );
    let mut output = Vec::new();
    for _ in 0..100 {
        match vm.run(10) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["0", "1", "2", "3"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("FOR loop with a mutated RESULT bound did not complete");
}

#[test]
fn called_function_loops_do_not_overwrite_caller_loop_state() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nFOR LOCAL, 0, 3\nCALL INNER\nPRINTVL LOCAL\nNEXT\nRETURN\n\
         @INNER\nFOR LOCAL, 0, 1\nNEXT\nRETURN\n",
    );
    let mut output = Vec::new();
    for _ in 0..100 {
        match vm.run(10) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["0", "1", "2"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("nested function loops did not complete");
}

#[test]
fn executes_loops_and_indexed_variables() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nFOR I, 0, 4\nCFLAG:1:I = I * 2\nNEXT\nPRINTVL CFLAG:1:3\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "6".into() }, OutputOp::Newline]
        }
    );
    let snapshot = vm.snapshot();
    assert_eq!(snapshot.indexed_variables.len(), 3);
}

#[test]
fn executes_registry_resolved_builtins() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL MAX(ABS(-7), TOINT(\"3.9\"))\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "7".into() }, OutputOp::Newline]
        }
    );
}

#[test]
fn executes_inline_user_expression_functions() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL DOUBLE(5) + 1\nPRINTFORML value={LABEL(\"ok\")}\nRETURN\n@DOUBLE(ARG:0)\n#FUNCTION\nRETURNF ARG:0 * 2\n@LABEL(ARGS:0)\n#FUNCTIONS\nRETURNF ARGS:0 + \"!\"\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "11".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "value=ok!".into()
                },
                OutputOp::Newline,
            ]
        }
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn preserves_body_function_identity_after_a_skipped_function() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL SHOW\nRETURN\n@BROKEN\nNOT_A_COMMAND\n@SHOW\n#DIMS DYNAMIC OPTIONS = \"first\", \"second\"\nPRINTSL OPTIONS:0\nPRINTSL OPTIONS:1\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["first", "second"]),
        }
    );
}

#[test]
fn optional_dynamic_calls_do_not_hide_skipped_functions() {
    let mut vm =
        vm("@SYSTEM_TITLE\nTRYCALLFORM BROKEN\nPRINTL hidden\nRETURN\n@BROKEN\nNOT_A_COMMAND\n");
    assert!(matches!(
        vm.run(1_000),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_CALL_SKIPPED"
    ));
}

#[test]
fn direct_calls_report_skipped_targets_with_the_call_span() {
    let mut vm = vm("@SYSTEM_TITLE\nCALL BROKEN\nRETURN\n@BROKEN\nNOT_A_COMMAND\n");
    let VmEvent::Fault { fault } = vm.run(1_000) else {
        panic!("expected skipped call fault");
    };
    assert_eq!(fault.code, "E_CALL_SKIPPED");
    assert_eq!(fault.span.line, 2);
    assert!(fault.message.contains("BROKEN"));
}

#[test]
fn static_expression_calls_report_skipped_targets_before_arguments_run() {
    let mut vm = vm(
        "#DIM SIDE\n@SYSTEM_TITLE\nPRINTVL BROKEN(TOUCH())\nRETURN\n\
         @BROKEN(V)\n#FUNCTION\nNOT_A_COMMAND\n\
         @TOUCH()\n#FUNCTION\nSIDE++\nRETURNF 1\n",
    );
    let VmEvent::Fault { fault } = vm.run(1_000) else {
        panic!("expected skipped expression call fault");
    };
    assert_eq!(fault.code, "E_CALL_SKIPPED");
    assert_eq!(vm.get(vm.variable_ids["SIDE"], &[]).as_int(), 0);
}

#[test]
fn static_expression_calls_reject_event_targets() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL EVENTCOM()\nRETURN\n\
         @EVENTCOM\n#FUNCTION\nRETURNF 1\n");
    assert!(matches!(
        vm.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_CALL_EVENT"
    ));
}

#[test]
fn dynamic_method_fallbacks_do_not_hide_skipped_functions() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL GETMETH(\"BROKEN\", 7)\nRETURN\n@BROKEN\n#FUNCTION\nNOT_A_COMMAND\n",
    );
    assert!(matches!(
        vm.run(1_000),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_CALL_SKIPPED"
    ));
}

#[test]
fn dynamic_skipped_expression_methods_reject_arguments_before_evaluation() {
    let mut vm = vm(
        "#DIM SIDE\n@SYSTEM_TITLE\nPRINTVL GETMETH(\"BROKEN\", TOUCH())\nRETURN\n\
         @BROKEN(V)\n#FUNCTION\nNOT_A_COMMAND\n\
         @TOUCH()\n#FUNCTION\nSIDE++\nRETURNF 1\n",
    );
    let VmEvent::Fault { fault } = vm.run(1_000) else {
        panic!("expected skipped expression method fault");
    };
    assert_eq!(fault.code, "E_CALL_SKIPPED");
    assert_eq!(vm.get(vm.variable_ids["SIDE"], &[]).as_int(), 0);
}

#[test]
fn preserves_static_registry_with_mixed_standard_parameters() {
    let mut vm = vm(r#"@SYSTEM_TITLE
LOCAL = REGISTRY("MAKE", "character data")
LOCAL = REGISTRY("SET", "character data", 3)
PRINTVL REGISTRY("GET", "character data", 3)
RETURN
@REGISTRY(COMMAND, ARGS:0, ARG:0)
#FUNCTION
#DIMS COMMAND
#DIMS NAMES, 8
#DIM FLAGS, 8, 8
#DIM COUNT
SELECTCASE COMMAND
CASE "MAKE"
    COUNT++
    NAMES:COUNT = %ARGS:0%
CASE "SET"
    LOCAL = FINDELEMENT(NAMES, ESCAPE(ARGS:0), 1, , 1)
    FLAGS:(LOCAL):(ARG:0) = 1
CASE "GET"
    LOCAL = FINDELEMENT(NAMES, ESCAPE(ARGS:0), 1, , 1)
RETURNF FLAGS:(LOCAL):(ARG:0)
ENDSELECT
"#);
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"]),
        }
    );
}

#[test]
fn expression_functions_respect_the_outer_step_budget() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL SLOW()\nRETURN\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 100\nNEXT\nRETURNF 7\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    for _ in 0..400 {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "7".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("expression function did not complete");
}

#[test]
fn nested_expression_arguments_share_the_outer_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL ID(SLOW())\nRETURN\n@ID(ARG:0)\n#FUNCTION\nRETURNF ARG:0\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 20\nNEXT\nRETURNF 9\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).expect("restore nested argument");
    for _ in 0..150 {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "9".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("nested expression argument did not complete");
}

#[test]
fn nested_statement_expressions_preserve_the_caller_continuation() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL OUTER()\nRETURN\n@OUTER()\n#FUNCTION\n#DIM X\nX = INNER()\nRETURNF X + 1\n@INNER()\n#FUNCTION\nRETURNF 4\n",
    );
    for _ in 0..40 {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "5".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("nested statement expression did not complete");
}

#[test]
fn schedules_nested_expression_functions_at_their_own_return_depth() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL OUTER(3)\nRETURN\n@OUTER(ARG:0)\n#FUNCTION\nRETURNF INNER(ARG:0) + 1\n@INNER(ARG:0)\n#FUNCTION\nRETURNF ARG:0 * 2\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "7".into() }, OutputOp::Newline]
        }
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn nested_return_expressions_share_the_outer_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL OUTER()\nRETURN\n@OUTER()\n#FUNCTION\nRETURNF SLOW() + 1\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 30\nNEXT\nRETURNF 6\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    for _ in 0..200 {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => {
                assert_eq!(
                    ops,
                    vec![OutputOp::Text { text: "7".into() }, OutputOp::Newline]
                );
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("nested return expression did not complete");
}

#[test]
fn printdata_arguments_share_the_expression_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTDATAL\nDATAFORM value={SLOW()}\nENDDATA\nRETURN\n@SLOW()\n#FUNCTION\n#DIM I\nFOR I, 0, 20\nNEXT\nRETURNF 7\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    for _ in 0..150 {
        match vm.run(1) {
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
    panic!("PRINTDATA expression did not complete");
}

#[test]
fn resumed_waits_inside_expression_functions_fault() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL BLOCKING()\nRETURN\n@BLOCKING()\n#FUNCTION\nPRINTDATAW\nDATAFORM value={VALUE()}\nENDDATA\nRETURNF 1\n@VALUE()\n#FUNCTION\nRETURNF 7\n",
    );
    assert!(matches!(vm.run(1_000), VmEvent::OutputBatch { .. }));
    let event = vm.run(1_000);
    assert!(
        matches!(&event, VmEvent::Fault { fault } if fault.code == "E_EXPR_SUSPEND"),
        "unexpected event: {event:?}"
    );
}

#[test]
fn rejects_suspension_from_expression_functions() {
    let mut vm =
        vm("@SYSTEM_TITLE\nPRINTVL BLOCKING()\nRETURN\n@BLOCKING()\n#FUNCTION\nINPUT\nRETURNF 1\n");
    assert!(matches!(
        vm.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_EXPR_SUSPEND"
    ));
}

#[test]
fn resolves_formed_calls_at_runtime() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nN = 2\nCALLFORM SHOW_{N}, 7\nTRYCALLFORM MISSING_{N}\nRESULT = 8\nCALLFORMF VALUE_{N}\nPRINTVL RESULT:0\nRETURN\n@SHOW_2, ARG:0\nPRINTVL ARG:0\nRETURN\n@VALUE_2\n#FUNCTION\nRETURNF 9\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "7".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "8".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn executes_bulk_numeric_and_console_commands() {
    let mut vm = vm(
        "#DIM VALUES, 5\n@SYSTEM_TITLE\nVARSET VALUES, 3, 1, 4\nTIMES VALUES:2, 1.5\nSETBIT VALUES:2, 0, 3\nCLEARBIT VALUES:2, 0\nINVERTBIT VALUES:2, 1\nSETCOLOR 1, 2, 3\nPRINTVL VALUES:2\nRESETCOLOR\nCLEARLINE 1\nREDRAW 1\nDRAWLINE\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Color {
                    rgb: Some(0x01_02_03)
                },
                OutputOp::Text { text: "14".into() },
                OutputOp::Newline,
                OutputOp::Color {
                    rgb: Some(0xc0_c0_c0)
                },
                OutputOp::Clear { lines: 1 },
                OutputOp::Redraw { mode: 1 },
                OutputOp::Rule {
                    pattern: Some("-".into())
                },
            ]
        }
    );
    let values = vm
        .snapshot()
        .dense_variables
        .into_iter()
        .flatten()
        .find(|values| values.len() == 5)
        .unwrap();
    assert_eq!(
        values,
        vec![
            Value::Int(0),
            Value::Int(3),
            Value::Int(14),
            Value::Int(3),
            Value::Int(0)
        ]
    );
}

#[test]
fn packed_console_colors_use_the_low_rgb_bits() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nSETCOLOR 0x132CD322\nSETBGCOLOR 0xF040506\nINPUT\nSETCOLOR -1\nSETBGCOLOR -2\nINPUT\nRETURN\n",
    );
    let generation = run_to_input(&mut vm);
    let snapshot = vm.snapshot();
    assert_eq!(snapshot.foreground_color, 0x2C_D322);
    assert_eq!(snapshot.background_color, 0x04_05_06);
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let generation = run_to_input(&mut vm);
    let snapshot = vm.snapshot();
    assert_eq!(snapshot.foreground_color, 0xFF_FFFF);
    assert_eq!(snapshot.background_color, 0xFF_FFFE);
    vm.resume_input(generation, Value::Int(0)).unwrap();
}

#[test]
fn executes_printdata_blocks_and_records_the_choice() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTDATAL PICK\nDATAFORM first {1 + 1}\nDATALIST\nDATA row-a\nDATAFORM row-{3}\nENDLIST\nENDDATA\nPRINTVL PICK\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "row-a".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "row-3".into()
                },
                OutputOp::Newline,
                OutputOp::Text { text: "1".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn call_arguments_use_restored_frames() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nARG:0 = 9\nCALL DOUBLE, 3\nPRINTVL ARG:0\nRETURN\n@DOUBLE, ARG:0\nARG:0 = ARG:0 * 2\nPRINTVL ARG:0\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "6".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "9".into() },
                OutputOp::Newline,
            ]
        }
    );
    assert!(vm.snapshot().call_stack.is_empty());
}

#[test]
fn named_parameters_bind_function_local_declarations() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL SHOW(39)\nRETURN\n@SHOW(VALUE)\n#DIM VALUE\nPRINTVL VALUE\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["39"])
        }
    );
}

#[test]
fn indexed_arg_parameters_bind_every_positional_argument() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL SHOW, -1000, 1000, 0, 30, 1, 2, 3\nRETURN\n\
         @SHOW(ARG:0, ARG:1, ARG:2, ARG:3, ARG:4, ARG:5, ARG:6)\n\
         PRINTFORML {ARG:0},{ARG:1},{ARG:2},{ARG:3},{ARG:4},{ARG:5},{ARG:6}\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["-1000,1000,0,30,1,2,3"])
        }
    );
}

#[test]
fn omitted_mixed_standard_parameter_uses_implicit_zero() {
    let mut vm = vm("@SYSTEM_TITLE\n\
         ARG = 1\n\
         CALL ADD_CHARACTER(20)\n\
         PRINTVL CHARANUM\n\
         PRINTVL NO:0\n\
         RETURN\n\
         @ADD_CHARACTER(C_ID, ARG:0)\n\
         #DIM C_ID\n\
         SIF !ARG\n\
           ADDVOIDCHARA\n\
         NO:(CHARANUM - 1) = C_ID\n\
         RETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "20"]),
        }
    );
}

#[test]
fn initializes_sparse_local_declarations() {
    let mut vm = vm(
        "#DIM FILL_A, 1000000\n#DIM FILL_B, 1000000\n@SYSTEM_TITLE\n#DIM WIDTH = 30\n\
         #DIMS LABEL = \"ready\"\nPRINTVL WIDTH\nPRINTSL LABEL\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["30", "ready"])
        }
    );
}

#[test]
fn integer_call_arguments_coerce_to_string_parameters() {
    let mut vm = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nCALL SHOW(42,)\nRETURN\n@SHOW(ARGS:0)\nPRINTSL ARGS:0\nRETURN\n",
        &[("CompatiFuncArgAutoConvert", 1)],
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["42"])
        }
    );
}

#[test]
fn tail_reference_parameters_release_discarded_dynamic_storage() {
    let mut vm = vm("@SYSTEM_TITLE\n\
         CALL FIRST\n\
         RETURN\n\
         @FIRST\n\
         VARI BUFFER, 1\n\
         BUFFER:0 = 5\n\
         JUMP SECOND, BUFFER\n\
         @SECOND(DATA)\n\
         #DIM REF DATA\n\
         PRINTVL DATA:0\n\
         DATA:0 = 9\n\
         RETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["5"])
        }
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));

    let first = vm
        .program
        .functions
        .iter()
        .find(|function| function.name == "FIRST")
        .unwrap();
    let buffer = first.local_variables[first
        .local_names
        .iter()
        .position(|name| name == "BUFFER")
        .unwrap()] as usize;
    assert_eq!(
        vm.data.dense_variables[buffer].as_deref(),
        Some([Value::Int(0)].as_slice())
    );
    assert!(vm.data.indexed_variables.variable(buffer as u32).is_none());
    assert!(Vm::restore(vm.program.clone(), vm.snapshot()).is_ok());
}

#[test]
fn tail_reference_parameters_prune_replaced_dynamic_storage() {
    let mut vm = vm("#DIM ROOT, 1\n@SYSTEM_TITLE\nCALL WALK, 8, ROOT\nRETURN\n\
         @WALK(ARG, DATA)\n#DIM DYNAMIC BUFFER, 1\n#DIM REF DATA\n\
         BUFFER:0 = ARG\nIF ARG > 1\nJUMP WALK, ARG - 1, BUFFER\nENDIF\nINPUT\nRETURN\n");
    let generation = run_to_input(&mut vm);
    assert_eq!(vm.call_stack.len(), 1);
    assert_eq!(vm.data.reference_storages.len(), 1);
    assert_eq!(vm.data.reference_storage_bindings.len(), 1);

    let snapshot = vm.snapshot();
    assert_eq!(snapshot.reference_storages.len(), 1);
    let mut restored = Vm::restore(vm.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(restored.run(100), VmEvent::Halt { .. }));
    assert!(restored.data.reference_storages.is_empty());
}

#[test]
fn tail_jump_from_expression_function_returns_its_default_value() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL SEED()\nPRINTVL F()\nRETURN\n\
         @SEED()\n#FUNCTION\nRETURNF 42\n\
         @F()\n#FUNCTION\nJUMP H\nRETURNF 99\n\
         @H\nRETURN 7\n");
    let mut output = String::new();
    for _ in 0..100 {
        match vm.run(100) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output, "42\n0");
}

#[test]
fn tail_expression_return_context_survives_snapshot_restore() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL F()\nRETURN\n\
         @F()\n#FUNCTION\nJUMP H\nRETURNF 99\n\
         @H\nRETURN 7\n");
    let target = vm
        .program
        .functions
        .iter()
        .find(|function| function.name == "H")
        .map(|function| function.id)
        .expect("tail target");
    let mut prefix = String::new();
    let snapshot = loop {
        match vm.run(1) {
            VmEvent::OutputBatch { ops } => prefix.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => panic!("tail target returned before snapshot"),
            event => panic!("unexpected event: {event:?}"),
        }
        if vm.current_function == Some(target)
            && vm
                .call_stack
                .last()
                .is_some_and(|frame| frame.expression_return_type.is_some())
        {
            break vm.snapshot();
        }
    };
    let mut restored = Vm::restore(vm.program.clone(), snapshot).expect("restore snapshot");
    let mut suffix = String::new();
    for _ in 0..100 {
        match restored.run(100) {
            VmEvent::OutputBatch { ops } => suffix.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(prefix, "");
    assert_eq!(suffix, "0");
}

#[test]
fn jump_reuses_the_current_call_frame() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL FIRST\nPRINTVL 9\nRETURN\n@FIRST\nJUMP SECOND\n@SECOND\nPRINTVL 2\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "2".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "9".into() },
                OutputOp::Newline,
            ]
        }
    );
    assert!(vm.snapshot().call_stack.is_empty());
}

#[test]
fn executes_selectcase_without_fallthrough() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nX = 15\nSELECTCASE X\nCASE 1, 2\nPRINTL list\nCASE 10 TO 20\nPRINTL range\nCASE IS >= 30\nPRINTL comparison\nCASEELSE\nPRINTL other\nENDSELECT\nPRINTL done\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "range".into()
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
fn load_game_resumes_the_shop_input_loop() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(ProjectConfig {
            auto_save: false,
            save_data_count: 1,
            ..ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\n\
                   BEGIN SHOP\n\
                   @SHOW_SHOP\n\
                   PRINTL shop\n\
                   RETURN\n\
                   @USERSHOP\n\
                   SIF RESULT == 300\n\
                       LOADGAME\n\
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
            event => panic!("unexpected initial shop event: {event:?}"),
        }
    };
    let document = vm.save_document("slot zero".into()).unwrap();
    vm.resume_input(generation, Value::Int(300)).unwrap();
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
    loop {
        match vm.run(1_000) {
            VmEvent::NeedInput { .. } => break,
            VmEvent::HostRequest {
                id,
                request: HostRequest::ReadSaveData { .. },
            } => {
                vm.resume_host(
                    id,
                    HostResponse::SaveData {
                        document: Some(document.clone()),
                    },
                )
                .unwrap();
            }
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected post-load shop event: {event:?}"),
        }
    }
}

#[test]
fn begin_train_runs_the_system_command_loop() {
    let mut vm = vm("#DIMS TRAINNAME, 2\n\
             @SYSTEM_TITLE\n\
             TRAINNAME:0 = \"FIRST\"\n\
             TRAINNAME:1 = \"SECOND\"\n\
             BEGIN TRAIN\n\
             @EVENTTRAIN\n\
             PRINTL event-train\n\
             RETURN\n\
             @SHOW_STATUS\n\
             PRINTL status\n\
             RETURN\n\
             @COM_ABLE0\n\
             RETURN 1\n\
             @COM_ABLE1\n\
             RETURN 0\n\
             @SHOW_USERCOM\n\
             PRINTL user\n\
             RETURN\n\
             @USERCOM\n\
             PRINTL invalid\n\
             RETURN\n\
             @EVENTCOM\n\
             PRINTL event-com\n\
             RETURN\n\
             @COM0\n\
             PRINTL command-zero\n\
             RETURN 0\n\
             @EVENTCOMEND\n\
             PRINTL event-com-end\n\
             RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected train menu output");
    };
    assert!(ops.iter().any(|op| {
            matches!(op, OutputOp::Button { label, value } if label.to_string_lossy().contains("FIRST") && value == &Value::Int(0))
        }), "{ops:?}");
    assert!(
        !ops.iter()
            .any(|op| matches!(op, OutputOp::Button { label, .. } if label.to_string_lossy().contains("SECOND")))
    );
    let VmEvent::NeedInput {
        generation,
        input_site,
        ..
    } = vm.run(100)
    else {
        panic!("expected train command input");
    };
    assert_eq!(input_site.as_deref(), Some("system:train-select"));
    let snapshot = vm.snapshot();
    assert!(snapshot.train_task.is_some());
    let mut vm = Vm::restore(vm.program.clone(), snapshot).unwrap();
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected train command output");
    };
    let text = ops
        .iter()
        .filter_map(|op| match op {
            OutputOp::Text { text } => Some(text.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .concat();
    assert!(text.contains("event-com"));
    assert!(text.contains("command-zero"));
    assert!(!text.contains("event-com-end"));
    assert!(matches!(vm.run(100), VmEvent::NeedInput { .. }));
}

fn train_output_text(ops: &[OutputOp]) -> String {
    ops.iter()
        .filter_map(|op| match op {
            OutputOp::Text { text }
            | OutputOp::PlainText { text }
            | OutputOp::SingleLine { text }
            | OutputOp::Reuse { text } => Some(text.to_string_lossy()),
            OutputOp::Button { label, .. } => Some(label.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .concat()
}

fn run_train_until_input(vm: &mut Vm) -> (u64, String) {
    let mut text = String::new();
    for _ in 0..100 {
        match vm.run(1_000) {
            VmEvent::OutputBatch { ops } => text.push_str(&train_output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::NeedInput { generation, .. } => return (generation, text),
            event => panic!("unexpected train event: {event:?}"),
        }
    }
    panic!("train fixture did not suspend");
}

fn run_train_until_input_kind(vm: &mut Vm) -> (u64, crate::InputKind) {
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

fn train_wait_fixture(event_com_end: Option<&str>, result: i64) -> Vm {
    let mut source = format!(
        "#DIMS TRAINNAME, 1\n\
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
         RETURN {result}\n\
         @SOURCE_CHECK\n\
         RETURN\n"
    );
    if let Some(event_com_end) = event_com_end {
        source.push_str("@EVENTCOMEND\n");
        source.push_str(event_com_end);
        source.push_str("\nRETURN\n");
    }
    vm(&source)
}

#[test]
fn train_end_wait_is_implicit_only_without_an_explicit_wait() {
    for event_com_end in [Some("RETURN"), None] {
        let mut vm = train_wait_fixture(event_com_end, 1);
        let (selection_generation, _) = run_train_until_input_kind(&mut vm);
        vm.resume_input(selection_generation, Value::Int(0))
            .unwrap();
        let (wait_generation, kind) = run_train_until_input_kind(&mut vm);
        assert_eq!(kind, crate::InputKind::EnterKey);
        vm.resume_input(wait_generation, Value::Int(0)).unwrap();
        let (_, kind) = run_train_until_input_kind(&mut vm);
        assert_eq!(kind, crate::InputKind::Integer);
    }

    let mut vm = train_wait_fixture(Some("WAIT"), 1);
    let (selection_generation, _) = run_train_until_input_kind(&mut vm);
    vm.resume_input(selection_generation, Value::Int(0))
        .unwrap();
    let (wait_generation, kind) = run_train_until_input_kind(&mut vm);
    assert_eq!(kind, crate::InputKind::EnterKey);
    vm.resume_input(wait_generation, Value::Int(0)).unwrap();
    let (_, kind) = run_train_until_input_kind(&mut vm);
    assert_eq!(kind, crate::InputKind::Integer);

    let mut vm = train_wait_fixture(Some("RETURN"), 0);
    let (selection_generation, _) = run_train_until_input_kind(&mut vm);
    vm.resume_input(selection_generation, Value::Int(0))
        .unwrap();
    let (_, kind) = run_train_until_input_kind(&mut vm);
    assert_eq!(kind, crate::InputKind::Integer);
}

#[test]
fn temporary_eventcomend_output_returns_to_menu_without_implicit_wait() {
    let mut vm = vm("#DIMS TRAINNAME, 1\n\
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
         REUSELASTLINE \"retry\"\n\
         RETURN\n");
    let (generation, kind) = run_train_until_input_kind(&mut vm);
    assert_eq!(kind, crate::InputKind::Integer);
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let (_, kind) = run_train_until_input_kind(&mut vm);
    assert_eq!(kind, crate::InputKind::Integer);
}

fn train_command_vm(result: i64) -> Vm {
    let mut vm = vm(&format!(
        "#DIMS TRAINNAME, 1\n\
         #DIM EVENT_TRAIN_COUNT\n\
         #DIM EVENT_COM_COUNT\n\
         #DIM SOURCE_CHECK_COUNT\n\
         #DIM EVENT_COM_END_COUNT\n\
         @SYSTEM_TITLE\n\
         TRAINNAME:0 = \"COMMAND\"\n\
         BEGIN TRAIN\n\
         @EVENTTRAIN\n\
         EVENT_TRAIN_COUNT += 1\n\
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
         EVENT_COM_COUNT += 1\n\
         RETURN\n\
         @COM0\n\
         RETURN {result}\n\
         @SOURCE_CHECK\n\
         SOURCE_CHECK_COUNT += 1\n\
         RETURN\n\
         @EVENTCOMEND\n\
         EVENT_COM_END_COUNT += 1\n\
         RETURN\n"
    ));
    let (generation, _) = run_train_until_input(&mut vm);
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let (_, _) = run_train_until_input(&mut vm);
    vm
}

#[test]
fn train_command_callbacks_follow_success_and_failure_paths() {
    let success = train_command_vm(1);
    assert_eq!(success.integer_variable("EVENT_TRAIN_COUNT"), 1);
    assert_eq!(success.integer_variable("EVENT_COM_COUNT"), 1);
    assert_eq!(success.integer_variable("SOURCE_CHECK_COUNT"), 1);
    assert_eq!(success.integer_variable("EVENT_COM_END_COUNT"), 1);

    let failure = train_command_vm(0);
    assert_eq!(failure.integer_variable("EVENT_TRAIN_COUNT"), 1);
    assert_eq!(failure.integer_variable("EVENT_COM_COUNT"), 1);
    assert_eq!(failure.integer_variable("SOURCE_CHECK_COUNT"), 0);
    assert_eq!(failure.integer_variable("EVENT_COM_END_COUNT"), 0);
}

#[test]
fn dotrain_from_eventcomend_clears_pending_train_end_wait() {
    let mut vm = vm("#DIMS TRAINNAME, 2\n\
         #DIM EVENT_COM_END_COUNT\n\
         @SYSTEM_TITLE\n\
         TRAINNAME:0 = \"FIRST\"\n\
         TRAINNAME:1 = \"SECOND\"\n\
         BEGIN TRAIN\n\
         @EVENTTRAIN\n\
         RETURN\n\
         @SHOW_STATUS\n\
         RETURN\n\
         @COM_ABLE0\n\
         RETURN 1\n\
         @COM_ABLE1\n\
         RETURN 1\n\
         @SHOW_USERCOM\n\
         RETURN\n\
         @USERCOM\n\
         RETURN\n\
         @EVENTCOM\n\
         RETURN\n\
         @COM0\n\
         RETURN 1\n\
         @COM1\n\
         RETURN 0\n\
         @SOURCE_CHECK\n\
         RETURN\n\
         @EVENTCOMEND\n\
         EVENT_COM_END_COUNT += 1\n\
         SIF EVENT_COM_END_COUNT == 1\n\
             DOTRAIN 1\n\
         RETURN\n");
    let (generation, _) = run_train_until_input(&mut vm);
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let (generation, _) = run_train_until_input(&mut vm);
    let snapshot = vm.snapshot();
    assert!(
        !snapshot
            .train_task
            .as_ref()
            .is_some_and(|task| task.need_wait_to_event_com_end)
    );
    let restored = Vm::restore(vm.program.clone(), snapshot).unwrap();
    assert!(
        !restored
            .snapshot()
            .train_task
            .as_ref()
            .is_some_and(|task| task.need_wait_to_event_com_end)
    );
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let (generation, kind) = run_train_until_input_kind(&mut vm);
    assert_eq!(kind, crate::InputKind::EnterKey);
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let (_, kind) = run_train_until_input_kind(&mut vm);
    assert_eq!(kind, crate::InputKind::Integer);
}

#[test]
fn auxiliary_usercom_returns_to_menu_without_replaying_train_callbacks() {
    let mut vm = vm("#DIMS TRAINNAME, 1\n\
         #DIM EVENT_TRAIN_COUNT\n\
         #DIM EVENT_COM_END_COUNT\n\
         @SYSTEM_TITLE\n\
         TRAINNAME:0 = \"\"\n\
         BEGIN TRAIN\n\
         @EVENTTRAIN\n\
         EVENT_TRAIN_COUNT += 1\n\
         PREVCOM = 42\n\
         RETURN\n\
         @SHOW_STATUS\n\
         RETURN\n\
         @SHOW_USERCOM\n\
         PRINTBUTTON \"image\", 816\n\
         RETURN\n\
         @USERCOM\n\
         SIF RESULT == 816\n\
             PRINTL auxiliary\n\
         RETURN\n\
         @EVENTCOMEND\n\
         EVENT_COM_END_COUNT += 1\n\
         RETURN\n");
    let (generation, _) = run_train_until_input(&mut vm);
    vm.resume_input(generation, Value::Int(816)).unwrap();
    let (_, text) = run_train_until_input(&mut vm);
    assert!(text.contains("auxiliary"));
    assert_eq!(vm.integer_variable("PREVCOM"), 42);
    assert_eq!(vm.integer_variable("EVENT_TRAIN_COUNT"), 1);
    assert_eq!(vm.integer_variable("EVENT_COM_END_COUNT"), 0);
}

#[test]
fn temporary_usercom_line_retries_without_rescanning_menu() {
    let mut vm = vm("#DIMS TRAINNAME, 1\n\
         #DIM SHOW_USERCOM_COUNT\n\
         @SYSTEM_TITLE\n\
         TRAINNAME:0 = \"\"\n\
         BEGIN TRAIN\n\
         @EVENTTRAIN\n\
         RETURN\n\
         @SHOW_STATUS\n\
         RETURN\n\
         @SHOW_USERCOM\n\
         SHOW_USERCOM_COUNT += 1\n\
         PRINTBUTTON \"image\", 816\n\
         RETURN\n\
         @USERCOM\n\
         REUSELASTLINE \"retry\"\n\
         RETURN\n");
    let (generation, _) = run_train_until_input(&mut vm);
    vm.resume_input(generation, Value::Int(816)).unwrap();
    let (_, text) = run_train_until_input(&mut vm);
    assert!(text.contains("retry"));
    assert_eq!(vm.integer_variable("SHOW_USERCOM_COUNT"), 1);
}

#[test]
fn dotrain_from_usercom_executes_the_selected_command() {
    let mut vm = vm("#DIMS TRAINNAME, 1\n\
         #DIM COMMAND_COUNT\n\
         @SYSTEM_TITLE\n\
         TRAINNAME:0 = \"COMMAND\"\n\
         BEGIN TRAIN\n\
         @EVENTTRAIN\n\
         RETURN\n\
         @SHOW_STATUS\n\
         RETURN\n\
         @COM_ABLE0\n\
         RETURN 0\n\
         @SHOW_USERCOM\n\
         PRINTBUTTON \"image\", 816\n\
         RETURN\n\
         @USERCOM\n\
         SIF RESULT == 816\n\
             DOTRAIN 0\n\
         RETURN\n\
         @EVENTCOM\n\
         RETURN\n\
         @COM0\n\
         COMMAND_COUNT += 1\n\
         RETURN 0\n");
    let (generation, _) = run_train_until_input(&mut vm);
    vm.resume_input(generation, Value::Int(816)).unwrap();
    let _ = run_train_until_input(&mut vm);
    assert_eq!(vm.integer_variable("COMMAND_COUNT"), 1);
}

#[test]
fn snapshot_during_usercom_wait_does_not_replay_callbacks() {
    let mut vm = vm("#DIMS TRAINNAME, 1\n\
         #DIM EVENT_TRAIN_COUNT\n\
         #DIM EVENT_COM_END_COUNT\n\
         @SYSTEM_TITLE\n\
         TRAINNAME:0 = \"\"\n\
         BEGIN TRAIN\n\
         @EVENTTRAIN\n\
         EVENT_TRAIN_COUNT += 1\n\
         RETURN\n\
         @SHOW_STATUS\n\
         RETURN\n\
         @SHOW_USERCOM\n\
         PRINTBUTTON \"image\", 816\n\
         RETURN\n\
         @USERCOM\n\
         INPUT\n\
         RETURN\n\
         @EVENTCOMEND\n\
         EVENT_COM_END_COUNT += 1\n\
         RETURN\n");
    let (generation, _) = run_train_until_input(&mut vm);
    vm.resume_input(generation, Value::Int(816)).unwrap();
    let (generation, _) = run_train_until_input(&mut vm);
    let mut restored = Vm::restore(vm.program.clone(), vm.snapshot()).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    let _ = run_train_until_input(&mut restored);
    assert_eq!(restored.integer_variable("EVENT_TRAIN_COUNT"), 1);
    assert_eq!(restored.integer_variable("EVENT_COM_END_COUNT"), 0);
}

#[test]
fn executes_basic_form_output() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nDAY = 3\nNAME:0 = \"Subject\"\nTARGET = 0\nPRINTFORML day={DAY} %NAME:0% ***\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "day=3 Subject Subject".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn empty_function_returns_to_its_caller() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL EMPTY\nPRINTL returned\nRETURN\n@EMPTY\n@AFTER\nPRINTL wrong\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "returned".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn omitted_call_arguments_use_declared_defaults() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL SHOW, , \"given\"\nRETURN\n@SHOW, ARG:0 = 7, ARGS:0 = \"default\"\nPRINTVL ARG:0\nPRINTSL ARGS:0\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "7".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "given".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn indexed_reference_arguments_bind_the_whole_array() {
    let mut vm = vm(
        "#DIM DATA, 2\n@SYSTEM_TITLE\nCALL EDIT, DATA:0\nPRINTVL DATA:1\nRETURN\n@EDIT, VALUE\n#DIM REF VALUE\nVALUE:1 = 9\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["9"]),
        }
    );
}

#[test]
fn parameter_defaults_bind_after_explicit_arguments() {
    let mut vm = vm(
        "#DIM X\n@SYSTEM_TITLE\nCALL SHOW, 5\nPRINTVL X\nCALL SHOW, 10\nPRINTVL X\nPRINTVL SHOWF(20)\nRETURN\n@SHOW, ARG:0, ARG:1 = ARG:0 + 1\nX = ARG:1\nRETURN\n@SHOWF, ARG:0, ARG:1 = ARG:0 + 1\n#FUNCTION\nRETURNF ARG:1\n",
    );
    let mut output = String::new();
    for _ in 0..100 {
        match vm.run(100) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output, "6\n11\n21");
}

#[test]
fn rejects_call_argument_type_mismatches() {
    let mut vm =
        vm("@SYSTEM_TITLE\nCALLFORM SHOW_{1}, \"wrong\"\nRETURN\n@SHOW_1, ARG:0\nRETURN\n");
    assert!(matches!(
        vm.run(100),
        VmEvent::Fault {
            fault: crate::RuntimeFault { code, .. }
        } if code == "E_CALL_ARG_TYPE"
    ));
}

#[test]
fn executes_compound_assignments() {
    let mut vm = vm("@SYSTEM_TITLE\nX = 3\nX *= 4\nX |= 1p4\nX >>= 1\nPRINTVL X\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "14".into() }, OutputOp::Newline,]
        }
    );
}

#[test]
fn compound_assignments_follow_active_target_order() {
    let mut vm = vm(
        "#DIM A, 3\n#DIM B, 3\n#DIM C, 3\n#DIM D, 3\n#DIM E, 3\n#DIM F, 3\n#DIM I\n@SYSTEM_TITLE\nA = 10, 20, 30\nB = 10, 20, 30\nC = 2, 3, 4\nD = 20, 5, 30\nE = 20, 5, 30\nF = 10, 20, 30\nI = 0\nA:IDX() += RHS()\nPRINTFORML {A:0}/{A:1}/{I}\nI = 0\nB:IDX() -= RHS()\nPRINTFORML {B:0}/{B:1}/{I}\nI = 0\nC:IDX() *= RHS()\nPRINTFORML {C:0}/{C:1}/{I}\nI = 0\nD:IDX() /= RHS()\nPRINTFORML {D:0}/{D:1}/{I}\nI = 0\nE:IDX() %= RHS()\nPRINTFORML {E:0}/{E:1}/{I}\nI = 0\nF:IDX() += 1\nPRINTFORML {F:0}/{F:1}/{I}\nRETURN\n@IDX()\n#FUNCTION\nI += 1\nRETURNF I - 1\n@RHS()\n#FUNCTION\nRETURNF 5\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["10/15/2", "10/5/2", "2/10/2", "20/4/2", "20/0/2", "11/20/1"]),
        }
    );
}

#[test]
fn compound_division_zero_guards_before_target_indices() {
    let mut vm = vm(
        "#DIM A, 2\n#DIM I\n@SYSTEM_TITLE\nA = 10, 20\nA:IDX() /= ZERO()\nRETURN\n@IDX()\n#FUNCTION\nI += 1\nRETURNF I - 1\n@ZERO()\n#FUNCTION\nRETURNF 0\n",
    );
    assert!(matches!(
        vm.run(1_000),
        VmEvent::Fault { fault } if fault.code == "E_DIV_ZERO"
    ));
    assert_eq!(vm.get(vm.variable_ids["I"], &[]), &Value::Int(0));
}

#[test]
fn restart_preserves_dynamic_locals() {
    let mut vm = vm(
        "@SYSTEM_TITLE\n#DIM DYNAMIC COUNT\nCOUNT++\nSIF COUNT < 3\nRESTART\nPRINTVL COUNT\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![OutputOp::Text { text: "3".into() }, OutputOp::Newline]
        }
    );
}

#[test]
fn dynamic_private_initializers_run_for_each_call() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL DYNAMIC_VALUE\nCALL DYNAMIC_VALUE\nRETURN\n@DYNAMIC_VALUE\n#DIM DYNAMIC VALUE = 3\nPRINTVL VALUE\nVALUE = 9\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "3".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "3".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn dynamic_parameter_defaults_override_private_initializer_values() {
    let mut vm = vm_with_runtime_flags(
        "@SYSTEM_TITLE\nCALL INT_PARAM, 41\nCALL INT_PARAM\nCALL STRING_PARAM, \"given\"\nCALL STRING_PARAM\nRETURN\n@INT_PARAM, VALUE:0\n#DIM DYNAMIC VALUE, 2 = 9, 10\nPRINTFORML {VALUE:0}/{VALUE:1}\nRETURN\n@STRING_PARAM, LABEL:0\n#DIMS DYNAMIC LABEL, 2 = \"initial\", \"other\"\nPRINTFORML <{LABEL:0}>/{LABEL:1}\nRETURN\n",
        &[("CompatiFuncArgOptional", 0)],
    );
    let mut output = Vec::new();
    loop {
        match vm.run(1_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(
        output,
        text_lines(&["41/10", "0/10", "<given>/other", "<>/other"])
    );
}

#[test]
fn tryccall_selects_success_and_missing_branches() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nTRYCCALL PRESENT\nPRINTL success\nCATCH\nPRINTL wrong\nENDCATCH\nTRYCCALLFORM MISSING_{1}\nPRINTL wrong\nCATCH\nPRINTL fallback\nENDCATCH\nRETURN\n@PRESENT\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "success".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "fallback".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn function_dim_declarations_have_distinct_storage() {
    let mut vm = vm(
        "@SYSTEM_TITLE\n#DIM VALUE\nVALUE = 9\nCALL INNER\nPRINTVL VALUE\nRETURN\n@INNER\n#DIM VALUE\nPRINTVL VALUE\nVALUE = 5\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "0".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "9".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn logical_and_ternary_skip_unselected_expressions() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL 0 && (1 / 0)\nPRINTVL 1 || (1 / 0)\nPRINTVL 0 ? (1 / 0) # 7\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "0".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "1".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "7".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn initializes_global_and_static_local_declarations() {
    let mut vm = vm(
        "#DIM GLOBAL_VALUE = 7\n#DIM GLOBAL_ARRAY = 2, 3, 4\n#DIMS GLOBAL_TEXT = \"hello\"\n@SYSTEM_TITLE\nPRINTVL GLOBAL_VALUE\nPRINTVL GLOBAL_ARRAY:2\nPRINTSL GLOBAL_TEXT\nCALL LOCAL_VALUES\nCALL LOCAL_VALUES\nRETURN\n@LOCAL_VALUES\n#DIM VALUE = 9\n#DIMS TEXTS = \"a\", \"b\"\nPRINTVL VALUE\nPRINTSL TEXTS:1\nVALUE = 1\nTEXTS:1 = \"changed\"\nRETURN\n",
    );
    assert_eq!(
        vm.run(200),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "7".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "4".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "hello".into()
                },
                OutputOp::Newline,
                OutputOp::Text { text: "9".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "b".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "1".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "changed".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn evaluates_declaration_initializer_expressions_in_order() {
    let mut vm = vm(
        "#DIM CONST BASE_VALUE = 20 + 1\n#DIM CONST DOUBLE_VALUE = BASE_VALUE * 2\n#DIMS LABELS = \"a\", \"b\", \"c\"\n#DIM CONST LABEL_COUNT = VARSIZE(\"LABELS\")\n@SYSTEM_TITLE\nPRINTVL DOUBLE_VALUE\nPRINTVL LABEL_COUNT\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "42".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "3".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn begin_returns_to_the_caller_before_switching_phases() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = 7\nCALL WRAPPER\nPRINTVL RESULT\nRETURN\n@WRAPPER\nBEGIN FIRST\nPRINTL wrong\nRETURN\n@EVENTFIRST\nPRINTL first\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "7".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "first".into()
                },
                OutputOp::Newline,
            ]
        }
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn callevent_rejects_nested_dispatch_after_tail_jump_and_restore() {
    let mut original = vm(
        "@SYSTEM_TITLE\nCALLEVENT EVENTCOM\nRETURN\n@EVENTCOM\nJUMP HELPER\n@HELPER\nINPUT\nCALLEVENT EVENTTURNEND\nRETURN\n@EVENTTURNEND\nRETURN\n",
    );
    let generation = run_to_input(&mut original);
    let mut restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert!(matches!(
        restored.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_CALLEVENT_NESTED"
    ));
}

#[test]
fn save_command_arguments_share_the_expression_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nSAVEDATA SLOW(3), \"slot\"\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 10\nNEXT\nRETURNF V\n",
    );
    assert_eq!(vm.run(1), VmEvent::Yield);
    let program = vm.program.clone();
    let mut vm = Vm::restore(program, vm.snapshot()).unwrap();
    loop {
        match vm.run(1) {
            VmEvent::Yield => {}
            VmEvent::HostRequest {
                request:
                    HostRequest::WriteSaveData {
                        path,
                        document,
                        binary,
                        compressed,
                        utf8,
                    },
                ..
            } => {
                assert_eq!(path, "save03.sav");
                assert!(!binary);
                assert!(!compressed);
                assert!(utf8);
                assert_eq!(document.description, "slot");
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
}

#[test]
fn mixed_form_commands_preserve_targets_and_expand_expression_arguments() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "ERB/DEFS.ERH".into(),
                text: "#DEFINE TOKEN OTHER\n#DEFINE VALUE 7\n#DEFINE INPUT_OPTION 1\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: concat!(
                    "@SYSTEM_TITLE\n",
                    "CALLFORM TOKEN{0}(VALUE)\n",
                    "TRYCALLFORM TOKEN{0}, VALUE\n",
                    "TRYCALLLIST\nFUNC TOKEN{0}, VALUE\nENDFUNC\n",
                    "GOTOFORM TOKEN{0}\n",
                    "$OTHER0\nPRINTL wrong target\nRETURN\n",
                    "$TOKEN0\nINPUTS TOKEN{VALUE,2}, INPUT_OPTION\nRETURN\n",
                    "@TOKEN0(ARG)\nPRINTVL ARG\nRETURN\n",
                )
                .into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert!(program.skipped_functions.is_empty());
    let mut vm = Vm::new(program);
    let mut output = Vec::new();
    loop {
        match vm.run(100) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::NeedInput { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output, text_lines(&["7", "7", "7"]));
    assert_eq!(
        vm.input.waiting().unwrap().default_value,
        Some(Value::String("TOKEN 7"))
    );
}

#[test]
fn macros_expand_only_inside_form_expressions_in_runtime_output() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "ERB/TEST.ERH".into(),
                text: "#DEFINE 조수 CALLNAME:ASSI\n#DEFINE 값 7\n#DEFINE LOOPWORD LOOPWORD\n#DEFINE TEXT_ALIAS TEXT\n"
                    .into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: concat!(
                    "#DIMS TEXT\n",
                    "@SYSTEM_TITLE\n",
                    "PRINTL ★:조수 ○:조수가능 ●:전 조수\n",
                    "PRINTFORML 값={값}\n",
                    "PRINTDATAL\nDATA 조수={값}\nENDDATA\n",
                    "PRINTDATAL\nDATAFORM 조수={값}\nENDDATA\n",
                    "TEXT = 조수 {값}\n",
                    "PRINTSL TEXT\n",
                    "TEXT '= TOSTR(값)\n",
                    "PRINTSL TEXT\n",
                    "RESULT = 값\n",
                    "PRINTVL RESULT\n",
                    "TEXT = LOOPWORD\n",
                    "PRINTSL TEXT\n",
                    "SET TEXT_ALIAS = 조수 {값}\n",
                    "PRINTSL TEXT\n",
                    "TEXT = 　\"값\"　\n",
                    "PRINTSL TEXT\n",
                    "RETURN\n",
                )
                .into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert!(program.skipped_functions.is_empty());

    let mut vm = Vm::new(program);
    let mut output = Vec::new();
    loop {
        match vm.run(100) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(
        output,
        text_lines(&[
            "★:조수 ○:조수가능 ●:전 조수",
            "값=7",
            "조수={값}",
            "조수=7",
            "조수 7",
            "7",
            "7",
            "LOOPWORD",
            "조수 7",
            "　\"값\"　",
        ])
    );

    let recursive_numeric = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "ERB/TEST.ERH".into(),
                text: "#DEFINE LOOPWORD LOOPWORD\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nRESULT = LOOPWORD\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    });
    let recursive_numeric = recursive_numeric.expect("compiler should isolate function errors");
    let system_title = recursive_numeric
        .skipped_functions
        .iter()
        .find(|function| function.name == "SYSTEM_TITLE")
        .expect("recursive numeric macro should skip SYSTEM_TITLE");
    assert!(
        system_title
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_MACRO_RECURSION")
    );
}

#[test]
fn loop_and_printdata_target_calls_survive_snapshots() {
    let source = "#DIM CALLS\n#DIM A, 2\n@SYSTEM_TITLE\nFOR A:IDX(), 0, 2\nNEXT\nPRINTDATAL A:IDX()\nDATA first\nDATA second\nENDDATA\nPRINTVL CALLS\nPRINTVL A:0\nRETURN\n@IDX()\n#FUNCTION\nCALLS++\nRETURNF 0\n";
    let mut baseline = vm(source);
    let mut restored = vm(source);
    let mut seen_loop = false;
    let mut seen_print = false;
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    for (runtime, output, restore) in [
        (&mut baseline, &mut expected, false),
        (&mut restored, &mut actual, true),
    ] {
        for _ in 0..1000 {
            match runtime.run(1) {
                VmEvent::Yield => {
                    if restore {
                        let snapshot = runtime.snapshot();
                        for pending in &snapshot.pending_expressions {
                            if let PendingExpression::Values { continuation, .. } = pending {
                                let is_loop = matches!(
                                    continuation.as_ref(),
                                    ExpressionContinuation::LoopTest { .. }
                                );
                                let is_print = matches!(
                                    continuation.as_ref(),
                                    ExpressionContinuation::PrintDataTarget { .. }
                                );
                                seen_loop |= is_loop;
                                seen_print |= is_print;
                            }
                        }
                        *runtime = Vm::restore(runtime.program.clone(), snapshot).unwrap();
                    }
                }
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
        }
    }
    assert!(seen_loop && seen_print);
    assert_eq!(actual, expected);
    assert_eq!(restored.snapshot().rng, baseline.snapshot().rng);
}

#[test]
fn omitted_loop_conditions_and_indexed_character_role() {
    let mut vm = vm(
        "#DIM N\n@SYSTEM_TITLE\nREPEAT\nPRINTL body\nREND\nDO\nN++\nLOOP\nADDVOIDCHARA\nTARGET:0 = -1\nPICKUPCHARA TARGET:0\nPRINTVL N\nPRINTVL CHARANUM\nRETURN\n",
    );
    assert_eq!(
        vm.run(1000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "0"])
        }
    );
}

#[test]
fn loop_and_printdata_host_indices_restore_and_reject_tampering() {
    for command in [
        "FOR A:IDX(), 0, 1\nNEXT",
        "PRINTDATAL A:IDX()\nDATA first\nDATA second\nENDDATA",
    ] {
        let source = format!(
            "#DIM A, 2\n@SYSTEM_TITLE\n{command}\nRETURN\n@IDX()\n#FUNCTION\nRESULT = GETTIME()\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        let mut checked = false;
        for _ in 0..20 {
            match runtime.run(100) {
                VmEvent::HostRequest {
                    id,
                    request: HostRequest::Clock,
                } => {
                    let snapshot = runtime.snapshot();
                    let mut bad = snapshot.clone();
                    let mut tampered = false;
                    for pending in &mut bad.pending_expressions {
                        if let PendingExpression::Values { continuation, .. } = pending {
                            match continuation.as_mut() {
                                ExpressionContinuation::PrintDataTarget { expressions, .. } => {
                                    expressions.push(smallvec::smallvec![ExprOp::String(u32::MAX)]);
                                    tampered = true;
                                }
                                ExpressionContinuation::LoopTest { jump, .. } => {
                                    *jump = u32::MAX;
                                    tampered = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    if tampered {
                        checked = true;
                        assert!(matches!(
                            Vm::restore(runtime.program.clone(), bad),
                            Err(SnapshotError::Malformed("pending expression"))
                        ));
                    }
                    runtime = Vm::restore(runtime.program.clone(), snapshot).unwrap();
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
                }
                VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
        }
        assert!(checked, "{command}");
    }
}

fn run_order_fixture(source: &str, restore: bool) -> (Vec<OutputOp>, Option<String>, bool) {
    let mut runtime = vm(source);
    let mut output = Vec::new();
    let mut suspended = false;
    for _ in 0..10_000 {
        match runtime.run(1) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Fault { fault } => return (output, Some(fault.code), suspended),
            VmEvent::Halt { .. } => return (output, None, suspended),
            event => panic!("unexpected event: {event:?}"),
        }
        if restore {
            let snapshot = runtime.snapshot();
            suspended |= snapshot.pending_expressions.iter().any(|pending| {
                matches!(pending, PendingExpression::Values { continuation, .. } if matches!(continuation.as_ref(), ExpressionContinuation::PrintData { .. } | ExpressionContinuation::PickupCharacters { .. }))
            });
            runtime = Vm::restore(runtime.program.clone(), snapshot).unwrap();
        }
    }
    panic!("fixture did not finish")
}

#[test]
fn indexed_for_skips_zero_step_read_and_checks_loop_counter_bounds() {
    let zero = "#DIM A, 1\n#DIM N\n@SYSTEM_TITLE\nFOR A:IDX(), 0, 1, 0\nPRINTL body\nNEXT\nPRINTVL N\nRETURN\n@IDX()\n#FUNCTION\nN++\nRETURNF (N - 1) / (2 - N)\n";
    let (output, fault, _) = run_order_fixture(zero, false);
    assert_eq!(output, text_lines(&["1"]));
    assert_eq!(fault, None);

    let out_of_range = "#DIM A, 1\n#DIM N\n@SYSTEM_TITLE\nFOR A:IDX(), 0, 1, 1\nPRINTL body\nRETURN\nNEXT\nRETURN\n@IDX()\n#FUNCTION\nN++\nRETURNF N - 1\n";
    let (output, fault, _) = run_order_fixture(out_of_range, false);
    assert!(output.is_empty());
    assert_eq!(fault.as_deref(), Some("E_INDEX_RANGE"));
}

#[test]
fn printdata_emits_each_line_before_the_next_expression() {
    let source = "@SYSTEM_TITLE\nPRINTDATAL\nDATALIST\nDATA first\nDATAFORM {F()}\nENDLIST\nENDDATA\nRETURN\n@F()\n#FUNCTION\nPRINTL side\nRETURNF 2\n";
    let (expected, fault, _) = run_order_fixture(source, false);
    assert_eq!(expected, text_lines(&["first", "side", "2"]));
    assert_eq!(fault, None);
    let (restored, fault, suspended) = run_order_fixture(source, true);
    assert!(suspended);
    assert_eq!(restored, expected);
    assert_eq!(fault, None);

    let failing = "#DIM Z\n@SYSTEM_TITLE\nPRINTDATAL\nDATALIST\nDATA first\nDATAFORM {F()}\nENDLIST\nENDDATA\nRETURN\n@F()\n#FUNCTION\nRETURNF 1 / Z\n";
    let (output, fault, _) = run_order_fixture(failing, false);
    assert_eq!(output, text_lines(&["first"]));
    assert_eq!(fault.as_deref(), Some("E_DIV_ZERO"));
}

#[test]
fn pickup_uses_the_count_before_arguments_without_reviving_deleted_characters() {
    let grow = "@SYSTEM_TITLE\nDELALLCHARA\nPICKUPCHARA GROW()\nRETURN\n@GROW()\n#FUNCTION\nADDVOIDCHARA\nRETURNF 0\n";
    let (_, fault, _) = run_order_fixture(grow, false);
    assert_eq!(fault.as_deref(), Some("E_CHARACTER_RANGE"));

    let shrink = "@SYSTEM_TITLE\nDELALLCHARA\nADDVOIDCHARA\nTARGET = 0\nPICKUPCHARA SHRINK()\nPRINTVL CHARANUM\nPRINTVL TARGET\nRETURN\n@SHRINK()\n#FUNCTION\nDELALLCHARA\nRETURNF 0\n";
    let (output, fault, _) = run_order_fixture(shrink, false);
    assert_eq!(output, text_lines(&["0", "0"]));
    assert_eq!(fault, None);
    let (restored, fault, suspended) = run_order_fixture(shrink, true);
    assert!(suspended);
    assert_eq!(restored, output);
    assert_eq!(fault, None);

    let missing_swap = "@SYSTEM_TITLE\nDELALLCHARA\nADDVOIDCHARA\nADDVOIDCHARA\nPICKUPCHARA SHRINK()\nRETURN\n@SHRINK()\n#FUNCTION\nDELCHARA 0\nRETURNF 1\n";
    let (_, fault, _) = run_order_fixture(missing_swap, false);
    assert_eq!(fault.as_deref(), Some("E_CHARACTER_RANGE"));
}

#[test]
fn compound_reads_validate_the_first_target_before_writing() {
    for operation in ["+=", "-=", "*=", "/=", "%="] {
        let source = format!(
            "#DIM ARR, 2\n#DIM N\n@SYSTEM_TITLE\nARR:0 = 9\nARR:IDX() {operation} SIDE()\nPRINTL reached\nRETURN\n@IDX()\n#FUNCTION\nN += 1\nIF N == 1\nRETURNF 2\nENDIF\nRETURNF 0\n@SIDE()\n#FUNCTION\nPRINTL side\nRETURNF 7\n"
        );
        let expected = if matches!(operation, "/=" | "%=") {
            text_lines(&["side"])
        } else {
            Vec::new()
        };
        for restore in [false, true] {
            let (output, fault, _) = run_order_fixture(&source, restore);
            assert_eq!(output, expected, "{operation}, restore={restore}");
            assert_eq!(
                fault.as_deref(),
                Some("E_INDEX_RANGE"),
                "{operation}, restore={restore}"
            );
        }
    }
}

#[test]
fn prohibited_variables_reject_writes_and_size_queries() {
    for statement in [
        "GLOBAL:1 = 7",
        "GLOBAL = 7",
        "GLOBAL:0 += 7",
        "VARSET GLOBAL, 7",
        "PRINTVL VARSIZE(\"GLOBAL\")",
    ] {
        let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            initial_variables: vec![BundleVariable {
                name: "GLOBAL".into(),
                indices: Vec::new(),
                value: None,
                dimensions: None,
                forbidden: true,
            }],
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: format!("@SYSTEM_TITLE\n{statement}\nINPUT\nRETURN\n"),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap();
        let mut runtime = Vm::new(program);
        assert!(
            matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_FORBIDDEN_VARIABLE"),
            "{statement}"
        );
    }
}

#[test]
fn builtin_guards_and_named_indices_preserve_operand_order() {
    let invalid = "#DIM N\n@SYSTEM_TITLE\nPRINTVL VARSIZE(\"MISSING\", SIDE())\nRETURN\n@SIDE()\n#FUNCTION\nPRINTL side\nRETURNF 0\n";
    for restore in [false, true] {
        let (output, fault, _) = run_order_fixture(invalid, restore);
        assert!(output.is_empty());
        assert_eq!(fault.as_deref(), Some("E_VARSIZE_VARIABLE"));
    }
    let empty = "@SYSTEM_TITLE\nPRINTVL ENCODETOUNI(\"\", SIDE())\nRETURN\n@SIDE()\n#FUNCTION\nPRINTL side\nRETURNF 0\n";
    assert_eq!(run_order_fixture(empty, false).0, text_lines(&["-1"]));

    let replace = "@SYSTEM_TITLE\nPRINTSL REPLACE(\"a\", \"(\", SIDE())\nRETURN\n@SIDE()\n#FUNCTIONS\nPRINTL side\nRETURNF \"x\"\n";
    let (output, fault, _) = run_order_fixture(replace, false);
    assert!(output.is_empty());
    assert_eq!(fault.as_deref(), Some("E_BUILTIN_REGEX"));

    let getnum = "#DIM ORDER\n@SYSTEM_TITLE\nRESULT = GETNUM(RESULT, KEY(), DIMENSION())\nPRINTVL ORDER\nRETURN\n@KEY()\n#FUNCTIONS\nORDER = ORDER * 10 + 1\nRETURNF \"missing\"\n@DIMENSION()\n#FUNCTION\nORDER = ORDER * 10 + 2\nRETURNF 1\n";
    let getnumb = "#DIM ORDER\n@SYSTEM_TITLE\nRESULT = GETNUMB(NAME(), KEY())\nPRINTVL ORDER\nRETURN\n@NAME()\n#FUNCTIONS\nORDER = ORDER * 10 + 1\nRETURNF \"RESULT\"\n@KEY()\n#FUNCTIONS\nORDER = ORDER * 10 + 2\nRETURNF \"missing\"\n";
    for restore in [false, true] {
        assert_eq!(run_order_fixture(getnum, restore).0, text_lines(&["21"]));
        assert_eq!(run_order_fixture(getnumb, restore).0, text_lines(&["121"]));
    }

    let missing = "@SYSTEM_TITLE\nPRINTVL GETNUMB(NAME(), KEY())\nRETURN\n@NAME()\n#FUNCTIONS\nPRINTL name\nRETURNF \"MISSING\"\n@KEY()\n#FUNCTIONS\nPRINTL key\nRETURNF \"missing\"\n";
    for restore in [false, true] {
        let (output, fault, _) = run_order_fixture(missing, restore);
        assert_eq!(output, text_lines(&["name", "name"]));
        assert_eq!(fault.as_deref(), Some("E_GETNUMB_VARIABLE"));
    }
}

#[test]
fn dynamic_variable_name_lookups_keep_whitespace_and_i32_dimensions() {
    let source = "@SYSTEM_TITLE\nPRINTVL EXISTVAR(\" MONEY \")\nPRINTVL VARSIZE(\"RESULT\", 4294967296)\nPRINTSL REPLACE(\"a[b\", \"[\", \"-\", 4294967298)\nRETURN\n";
    assert_eq!(
        run_order_fixture(source, false).0,
        text_lines(&["0", "1000", "a-b"])
    );
    let invalid = "@SYSTEM_TITLE\nPRINTVL VARSIZE(\" RESULT \")\nRETURN\n";
    assert_eq!(
        run_order_fixture(invalid, false).1.as_deref(),
        Some("E_VARSIZE_VARIABLE")
    );
}

#[test]
fn next_distinguishes_uninitialized_for_from_an_executed_zero_step() {
    let skipped = "#DIM ARR, 2\n#DIM CALLED\n@SYSTEM_TITLE\nGOTO INSIDE\nFOR ARR:SIDE(), 0, 2\n$INSIDE\nNEXT\nPRINTVL CALLED\nRETURN\n@SIDE()\n#FUNCTION\nCALLED += 1\nRETURNF 0\n";
    let entered = "#DIM ARR, 2\n#DIM CALLED\n#DIM VISITS\n@SYSTEM_TITLE\nFOR ARR:SIDE(), 0, 2, 0\n$INSIDE\nNEXT\nIF VISITS == 0\nVISITS = 1\nGOTO INSIDE\nENDIF\nPRINTVL CALLED\nRETURN\n@SIDE()\n#FUNCTION\nCALLED += 1\nRETURNF 0\n";
    let absent_character = "@SYSTEM_TITLE\nDELALLCHARA\nGOTO INSIDE\nFOR CFLAG, 0, 2\n$INSIDE\nNEXT\nPRINTL reached\nRETURN\n";
    for restore in [false, true] {
        assert_eq!(run_order_fixture(skipped, restore).0, text_lines(&["0"]));
        assert_eq!(run_order_fixture(entered, restore).0, text_lines(&["2"]));
        let (output, fault, _) = run_order_fixture(absent_character, restore);
        assert_eq!(output, text_lines(&["reached"]));
        assert_eq!(fault, None);
    }
}

#[test]
fn for_initialization_survives_a_suspended_start_expression() {
    let source = "#DIM ARR, 2\n#DIM CALLED\n#DIM VISITS\n@SYSTEM_TITLE\nFOR ARR:SIDE(), GETTIME(), 2, 0\n$INSIDE\nNEXT\nIF VISITS == 0\nVISITS = 1\nGOTO INSIDE\nENDIF\nPRINTVL CALLED\nRETURN\n@SIDE()\n#FUNCTION\nCALLED += 1\nRETURNF 0\n";
    let mut runtime = vm(source);
    let id = loop {
        match runtime.run(1_000) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => break id,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected clock request, got {event:?}"),
        }
    };
    let step = *runtime.metadata.for_step_variables.iter().next().unwrap();
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.variables[step as usize], Value::Int(0));
    let mut restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    restored
        .resume_host(
            id,
            HostResponse::Clock {
                packed: 0,
                text: "".into(),
                milliseconds: 0,
            },
        )
        .unwrap();
    let mut output = Vec::new();
    loop {
        match restored.run(1_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("expected halt, got {event:?}"),
        }
    }
    assert_eq!(output, text_lines(&["2"]));
}
