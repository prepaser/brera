use std::sync::Arc;

use crate::{
    BundleVariable, CharacterTemplate, CompatibilityProfile, Compiler, ExprOp, HotkeyInstruction,
    InitialValue, Instruction, ProgramBundle, ProgramSource, builtin, compile_bundle,
};
use crate::{Program, ProgramLayout, ProgramLayoutIssue};

fn bundle_value(name: &str, indices: &[i64], value: InitialValue) -> BundleVariable {
    BundleVariable {
        name: name.into(),
        indices: indices.into(),
        value: Some(value),
        dimensions: None,
        forbidden: false,
    }
}

fn initial_bundle(
    initial_variables: Vec<BundleVariable>,
    template_values: Vec<BundleVariable>,
) -> ProgramBundle {
    ProgramBundle {
        initial_variables,
        character_templates: vec![CharacterTemplate {
            no: 1,
            csv_no: 1,
            special: false,
            values: template_values,
        }],
        sources: vec![ProgramSource {
            path: "initial-values.erb".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }
}

fn compile_layout(text: &str) -> Program {
    compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            layer: 0,
            text: text.into(),
        }],
        ..ProgramBundle::default()
    })
    .unwrap()
}

#[test]
fn function_body_changes_preserve_layout() {
    let current = compile_layout("#DIM VALUE, 2\n@SYSTEM_TITLE\nVALUE:0 = 1\nRETURN\n");
    let candidate = compile_layout("#DIM VALUE, 2\n@SYSTEM_TITLE\nVALUE:0 = 2\nRETURN\n");
    let current = ProgramLayout::from(&current);
    let candidate = ProgramLayout::from(&candidate);
    assert!(current.is_compatible_with(&candidate));
    assert!(current.compare(&candidate).is_empty());
}

#[test]
fn function_string_changes_preserve_layout() {
    let current = compile_layout("@SYSTEM_TITLE\nPRINTL \"old\"\nINPUT\nRETURN\n");
    let candidate = compile_layout("@SYSTEM_TITLE\nPRINTL \"new\"\nINPUT\nRETURN\n");
    assert!(
        ProgramLayout::from(&current)
            .compare(&ProgramLayout::from(&candidate))
            .is_empty()
    );
}

#[test]
fn variable_shape_changes_report_the_exact_entry() {
    let current = compile_layout("#DIM VALUE, 2\n@SYSTEM_TITLE\nRETURN\n");
    let candidate = compile_layout("#DIM VALUE, 3\n@SYSTEM_TITLE\nRETURN\n");
    let issues = ProgramLayout::from(&current).compare(&ProgramLayout::from(&candidate));
    assert!(matches!(
        issues.as_slice(),
        [ProgramLayoutIssue::Variable { current, candidate, .. }]
            if current.name == "VALUE" && current.dimensions == [2] && candidate.dimensions == [3]
    ));
}

#[test]
fn function_signature_changes_are_incompatible() {
    let current = compile_layout(
        "#DIM ARG\n#DIM ARG2\n@SYSTEM_TITLE\nCALL WORK, 1\nRETURN\n@WORK(ARG)\nRETURN\n",
    );
    let candidate = compile_layout(
        "#DIM ARG\n#DIM ARG2\n@SYSTEM_TITLE\nCALL WORK, 1, 2\nRETURN\n@WORK(ARG, ARG2)\nRETURN\n",
    );
    let issues = ProgramLayout::from(&current).compare(&ProgramLayout::from(&candidate));
    assert!(matches!(
        issues.as_slice(),
        [ProgramLayoutIssue::Function { current, candidate, .. }]
            if current.name == "WORK" && current.parameters.len() == 1 && candidate.parameters.len() == 2
    ));
}

#[test]
fn parameter_target_index_changes_are_incompatible() {
    let current = compile_layout(
        "@SYSTEM_TITLE\nCALL WORK, 7\nRETURN\n@WORK(ARG:0)\nINPUT\nPRINTVL ARG:0\nRETURN\n",
    );
    let candidate = compile_layout(
        "@SYSTEM_TITLE\nCALL WORK, 7\nRETURN\n@WORK(ARG:1)\nINPUT\nPRINTVL ARG:1\nRETURN\n",
    );
    let issues = ProgramLayout::from(&current).compare(&ProgramLayout::from(&candidate));
    assert!(issues.iter().any(|issue| matches!(
        issue,
        ProgramLayoutIssue::Function { current, candidate, .. }
            if current.name == "WORK" && current.parameters != candidate.parameters
    )));
}

#[test]
fn readonly_initial_values_are_layout_state() {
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
    let current = ProgramLayout::from(&compile_bundle(bundle("old")).unwrap());
    let candidate = ProgramLayout::from(&compile_bundle(bundle("new")).unwrap());
    let issues = current.compare(&candidate);
    assert!(issues.iter().any(|issue| matches!(issue,
        ProgramLayoutIssue::State { component } if component == "initialVariables")));
}

#[test]
fn mutable_initial_values_do_not_change_layout_state() {
    let bundle = |value| ProgramBundle {
        initial_variables: vec![BundleVariable {
            name: "CUSTOM_VALUE".into(),
            indices: Vec::new(),
            value: Some(InitialValue::Int(value)),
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
    let current = ProgramLayout::from(&compile_bundle(bundle(1)).unwrap());
    let candidate = ProgramLayout::from(&compile_bundle(bundle(2)).unwrap());
    assert!(current.compare(&candidate).is_empty());
}

#[test]
fn gamebase_version_definition_is_layout_state() {
    let bundle = |defined| ProgramBundle {
        gamebase_version_defined: defined,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nINPUT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    };
    let current = ProgramLayout::from(&compile_bundle(bundle(false)).unwrap());
    let candidate = ProgramLayout::from(&compile_bundle(bundle(true)).unwrap());
    let issues = current.compare(&candidate);
    assert!(issues.iter().any(|issue| matches!(issue,
        ProgramLayoutIssue::State { component } if component == "gamebaseVersionDefined")));
}

#[test]
fn accepts_typed_sparse_bundle_and_character_initializers() {
    compile_bundle(initial_bundle(
        vec![
            bundle_value("FLAG", &[9_999], InitialValue::Int(1)),
            bundle_value("DYNAMIC_SPARSE", &[2, 7, 11], InitialValue::Int(3)),
        ],
        vec![
            bundle_value("CFLAG", &[9_999], InitialValue::Int(1)),
            bundle_value("CSTR", &[99], InitialValue::String("ok".into())),
        ],
    ))
    .expect("valid project and dynamic sparse initializers");
}

#[test]
fn rejects_malformed_direct_bundle_initializers() {
    let diagnostics = compile_bundle(initial_bundle(
        vec![
            bundle_value("FLAG", &[0], InitialValue::String("wrong".into())),
            bundle_value("FLAG", &[0, 0], InitialValue::Int(1)),
            bundle_value("FLAG", &[-1], InitialValue::Int(1)),
            bundle_value("FLAG", &[10_000], InitialValue::Int(1)),
            bundle_value("CFLAG", &[0], InitialValue::Int(1)),
        ],
        vec![
            bundle_value("FLAG", &[0], InitialValue::Int(1)),
            bundle_value("CSTR", &[0], InitialValue::Int(1)),
            bundle_value("CFLAG", &[], InitialValue::Int(1)),
            bundle_value("CFLAG", &[-1], InitialValue::Int(1)),
            bundle_value("CFLAG", &[10_000], InitialValue::Int(1)),
        ],
    ))
    .expect_err("malformed direct bundle initializers must fail verification");
    for code in [
        "E_VERIFY_INITIAL_TYPE",
        "E_VERIFY_INITIAL_CHARACTER",
        "E_VERIFY_TEMPLATE_VARIABLE",
        "E_VERIFY_INITIAL_RANK",
        "E_VERIFY_INITIAL_INDEX",
        "E_VERIFY_INITIAL_RANGE",
    ] {
        assert!(
            diagnostics.iter().any(|diagnostic| diagnostic.code == code),
            "missing {code}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_malformed_source_order_metadata() {
    let mut program = Compiler::new(CompatibilityProfile::EmuEe)
        .compile(vec![
            ProgramSource {
                path: "main.erb".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "extra.erb".into(),
                text: "@EXTRA\nRETURN\n".into(),
                layer: 0,
            },
        ])
        .expect("compile");
    program.source_order.pop();
    assert!(
        crate::verify_program(&program)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_SOURCE_ORDER")
    );
    program.source_order = vec![0, 0];
    assert!(
        crate::verify_program(&program)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_SOURCE_ORDER")
    );
    program.source_order = vec![100, 200];
    assert!(
        !crate::verify_program(&program)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_SOURCE_ORDER")
    );
}

#[test]
fn rejects_invalid_jump_and_expression_ids() {
    let mut program = Compiler::new(CompatibilityProfile::EmuEe)
        .compile(vec![ProgramSource {
            path: "verify.erb".into(),
            text: "@START\nPRINTL ok\n".into(),
            layer: 0,
        }])
        .expect("compile");
    let print = program
        .code
        .iter()
        .position(|instruction| matches!(instruction, Instruction::Print { .. }))
        .expect("print instruction");
    let return_instruction = program
        .code
        .iter()
        .position(|instruction| matches!(instruction, Instruction::Return { .. }))
        .expect("return instruction");
    let span = program.code[print].span();
    program.code[print] = Instruction::Jump {
        target: u32::MAX,
        span,
    };
    if let Instruction::Return { values, .. } = &mut program.code[return_instruction] {
        *values = Arc::from([smallvec::smallvec![ExprOp::String(u32::MAX)]]);
    }
    program.code.push(Instruction::PickupCharacters(Box::new(
        crate::PickupCharactersInstruction {
            values: vec![smallvec::smallvec![ExprOp::Int(0)]],
            allow_negative: Vec::new(),
            span,
        },
    )));
    program.functions[0].end = program.code.len() as u32;
    let diagnostics = crate::verify_program(&program);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_JUMP_TARGET")
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_STRING_ID")
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_PICKUPCHARA")
    );
}

#[test]
fn rejects_unavailable_builtin_ids_in_cached_bytecode() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "cached.erb".into(),
            text: "@SYSTEM_TITLE\nPRINTVL ABS(1)\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile");
    let unavailable = builtin("CALLSHARP").expect("registry entry").id;
    let expression = program
        .code
        .iter_mut()
        .find_map(|instruction| match instruction.untracked_mut() {
            Instruction::Print { value, .. } => Some(value),
            Instruction::PrintValues { values, .. } => values.first_mut(),
            _ => None,
        })
        .expect("print expression");
    let ExprOp::Builtin(expression) = &mut expression[0] else {
        panic!("expected builtin expression");
    };
    expression.builtin = unavailable;

    let diagnostics = crate::verify_program(&program);
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "E_VERIFY_BUILTIN_IMPLEMENTATION" && diagnostic.span.line == 2
    }));
}

#[test]
fn rejects_invalid_hotkey_jump_targets() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "main.erb".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "HOTKEY.ERB".into(),
                text: "@HOTKEY(KEY)\nSIF KEY == KEYS:A\nRETURN 1\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .expect("compile hotkey");
    assert_eq!(program.sources, ["main.erb", "HOTKEY.ERB"]);
    let instruction = &mut program.hotkey.as_mut().expect("hotkey").code[0];
    let HotkeyInstruction::JumpIfFalse { target, .. } = instruction else {
        panic!("expected conditional jump");
    };
    *target = 0;
    let diagnostics = crate::verify_program(&program);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_HOTKEY_JUMP")
    );
}

#[test]
fn rejects_invalid_cached_dispatch_times_and_entry_invariants() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "cached-control.erb".into(),
            text: "#DIM VALUE\n#DIMS TEXT\n@SYSTEM_TITLE\nTIMES VALUE, 1\nSELECTCASE VALUE\nCASE 1\nVALUE = 10\nCASE 2\nVALUE = 20\nENDSELECT\nTEXT = \"b\"\nSELECTCASE TEXT\nCASE \"a\"\nVALUE = 30\nCASE \"b\"\nVALUE = 40\nENDSELECT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile");

    let mut integer_cases = false;
    let mut string_cases = false;
    for instruction in &mut program.code {
        match instruction.untracked_mut() {
            Instruction::Times(value) => {
                value.denominator = 0;
                value.numerator.clear();
            }
            Instruction::SelectDispatch(value) if value.integers.len() >= 2 => {
                value.integers[1].value = value.integers[0].value;
                integer_cases = true;
            }
            Instruction::SelectDispatch(value) if value.strings.len() >= 2 => {
                value.strings.swap(0, 1);
                string_cases = true;
            }
            _ => {}
        }
    }
    assert!(integer_cases);
    assert!(string_cases);
    program.entry = Some(u32::MAX);

    let diagnostics = crate::verify_program(&program);
    for code in [
        "E_VERIFY_FUNCTION_TARGET",
        "E_VERIFY_EXPR_RESULT",
        "E_VERIFY_TIMES_DENOMINATOR",
        "E_VERIFY_SELECT_INTEGER_CASES",
        "E_VERIFY_SELECT_STRING_CASES",
    ] {
        assert!(
            diagnostics.iter().any(|diagnostic| diagnostic.code == code),
            "missing {code}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_non_callable_entry_and_dispatch_functions() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "callable-invariants.erb".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile");
    let entry = program.entry.expect("entry");
    let dispatch_member = program
        .dispatch_chains
        .iter()
        .flatten()
        .copied()
        .find(|function| *function != crate::DISPATCH_STAGE)
        .expect("dispatch member");
    program.functions[entry as usize].callable = false;
    let diagnostics = crate::verify_program(&program);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_ENTRY_CALLABLE")
    );

    program.functions[entry as usize].callable = true;
    program.functions[dispatch_member as usize].callable = false;
    let diagnostics = crate::verify_program(&program);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_DISPATCH_CALLABLE")
    );
}

#[test]
fn rejects_truncated_dispatch_chain_tables_but_accepts_empty_entries() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "dispatch-table.erb".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@BROKEN\nPRINTSL ESCAPE(1)\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("skipped functions leave valid empty dispatch entries");
    assert_eq!(program.dispatch_chains.len(), program.functions.len());
    assert!(program.dispatch_chains.iter().any(Vec::is_empty));
    assert!(crate::verify_program(&program).is_empty());

    program.dispatch_chains.pop();
    assert!(
        crate::verify_program(&program)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_DISPATCH_CHAIN")
    );
}

#[test]
fn rejects_non_event_members_in_event_dispatch_chains() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "dispatch-chain.erb".into(),
            text: "@SYSTEM_TITLE\nCALLEVENT EVENTFIRST\nRETURN\n@EVENTFIRST\nRETURN\n@REGULAR\nPRINTL regular\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile");
    let event = program.function_id("EVENTFIRST").expect("event");
    let regular = program.function_id("REGULAR").expect("regular");
    program.dispatch_chains[event as usize] = vec![regular];

    let diagnostics = crate::verify_program(&program);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.code == "E_VERIFY_DISPATCH_EVENT" })
    );
}

#[test]
fn rejects_invalid_event_dispatch_stage_markers() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "dispatch-stage.erb".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile");
    let event = program.function_id("EVENTFIRST").expect("event");
    program.dispatch_chains[event as usize] = vec![crate::DISPATCH_STAGE, event];

    assert!(
        crate::verify_program(&program)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_DISPATCH_CHAIN")
    );
}

#[test]
fn rejects_event_members_from_another_group() {
    let mut program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "dispatch-groups.erb".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nRETURN\n@EVENTSHOP\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile");
    let first = program.function_id("EVENTFIRST").expect("first event");
    let shop = program.function_id("EVENTSHOP").expect("shop event");
    program.dispatch_chains[first as usize] = vec![shop];

    assert!(
        crate::verify_program(&program)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_DISPATCH_EVENT")
    );
}

#[test]
fn accepts_skipped_functions_without_verifying_their_invalid_body() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "skipped-function.erb".into(),
            text: "@SYSTEM_TITLE\nCALL BROKEN\nRETURN\n@BROKEN\nPRINTSL ESCAPE(1)\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("function-local diagnostics should isolate the invalid function");
    assert!(
        program
            .skipped_functions
            .iter()
            .any(|function| function.name == "BROKEN")
    );
    assert!(crate::verify_program(&program).is_empty());
}

#[test]
fn rejects_statically_known_builtin_argument_types() {
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "types.erb".into(),
                text: "@SYSTEM_TITLE\nPRINTSL ESCAPE(1)\nPRINTVL ALLSAMES(1, \"1\")\nPRINTVL CBRT(\"8\")\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("builtin type errors are isolated to their function");
    let diagnostics = &program.skipped_functions[0].diagnostics;
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "E_BUILTIN_TYPE")
            .count(),
        3
    );
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.span.line > 0)
    );

    compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "concat.erb".into(),
            text: "@SYSTEM_TITLE\nPRINTSL ESCAPE(\"a\" + \"b\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("string concatenation preserves its static type");
}

#[test]
fn rejects_statically_known_function_argument_and_return_types() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "function-types.erb".into(),
            text: "@SYSTEM_TITLE\nCALL SHOW, \"wrong\"\nPRINTSL VALUE()\nRETURN\n\
                       @SHOW, ARG:0\nRETURN\n\
                       @VALUE\n#FUNCTIONS\nRETURNF 1\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("known function type mismatches are isolated");
    let diagnostics = program
        .skipped_functions
        .iter()
        .flat_map(|function| &function.diagnostics)
        .collect::<Vec<_>>();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_CALL_ARG_TYPE")
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_RETURN_TYPE")
    );
}

#[test]
fn rejects_mixed_type_ternary_branches() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ternary-types.erb".into(),
            text: "@SYSTEM_TITLE\nCALL SHOW, 1 ? 3 # \"x\"\nRETURN\n@SHOW, ARG:0\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("mixed ternary diagnostics are isolated");
    assert!(
        program
            .skipped_functions
            .iter()
            .flat_map(|function| &function.diagnostics)
            .any(|diagnostic| diagnostic.code == "E_VERIFY_TERNARY_TYPE")
    );
}

#[test]
fn rejects_incompatible_binary_and_assignment_types() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "binary-types.erb".into(),
            text: "#DIM I\n#DIMS S\n@SYSTEM_TITLE\nPRINTVL \"10\" - 3\nI = \"1\"\nI += \"2\"\nS '= 1\nS += 1\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("type diagnostics should isolate the function");
    let codes = program
        .skipped_functions
        .iter()
        .flat_map(|function| &function.diagnostics)
        .map(|diagnostic| diagnostic.code.as_str())
        .collect::<Vec<_>>();
    assert!(codes.contains(&"E_VERIFY_BINARY_TYPE"), "{codes:?}");
    assert!(codes.contains(&"E_VERIFY_ASSIGN_TYPE"), "{codes:?}");
}

#[test]
fn user_function_call_compatibility_flags_control_omission_and_conversion() {
    let compile = |config| {
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            project_config: Some(config),
            sources: vec![ProgramSource {
                path: "function-arguments.erb".into(),
                text: "#DIMS GLOBAL VALUE\n@SYSTEM_TITLE\nCALL SHOW\nCALL SHOW, 1\nRETURN\n@SHOW, VALUE\nRETURN\n"
                    .into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("function argument diagnostics are isolated")
    };
    let diagnostics = |program: &crate::Program| {
        program
            .skipped_functions
            .iter()
            .flat_map(|function| &function.diagnostics)
            .map(|diagnostic| diagnostic.code.clone())
            .collect::<Vec<_>>()
    };

    let baseline = compile(crate::ProjectConfig::default());
    assert!(
        diagnostics(&baseline)
            .iter()
            .any(|code| code == "E_VERIFY_CALL_ARG_OMITTED")
    );
    assert!(
        diagnostics(&baseline)
            .iter()
            .any(|code| code == "E_VERIFY_CALL_ARG_TYPE")
    );

    let mut config = crate::ProjectConfig::default();
    config.runtime_values.insert(
        "CompatiFuncArgOptional".into(),
        crate::ProjectConfigValue::Int(1),
    );
    config.runtime_values.insert(
        "CompatiFuncArgAutoConvert".into(),
        crate::ProjectConfigValue::Int(1),
    );
    let compatible = compile(config);
    assert!(diagnostics(&compatible).is_empty());
}

#[test]
fn rejects_statically_known_parameter_default_types() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "parameter-default.erb".into(),
            text: "@SYSTEM_TITLE\nCALL SHOW\nRETURN\n@SHOW, ARG:0 = \"wrong\"\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("known parameter default type mismatch is isolated");
    let diagnostics = &program.skipped_functions[0].diagnostics;
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_PARAMETER_TYPE")
    );
}

#[test]
fn ignores_a_trailing_comma_in_user_function_calls() {
    compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "trailing-call-comma.erb".into(),
            text: "@SYSTEM_TITLE\nCALL SHOW, 1, 2,\nLOCAL = VALUE(3, 4,)\nRETURN\n\
                   @SHOW, ARG:0, ARG:1\nRETURN\n\
                   @VALUE, ARG:0, ARG:1\n#FUNCTION\nRETURNF ARG:0 + ARG:1\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("EmuEE does not treat a trailing comma as another omitted argument");
}

#[test]
fn rejects_invalid_reference_arguments() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "reference-arguments.erb".into(),
            text: "#DIM ONE, 2\n\
                       #DIM TWO, 2, 2\n\
                       #DIMS TEXT, 2\n\
                       @SYSTEM_TITLE\n\
                       CALL EDIT(1)\n\
                       CALL EDIT(TWO)\n\
                       CALL EDIT(TEXT)\n\
                       CALL EDIT()\n\
                       RETURN\n\
                       @EDIT(DATA)\n\
                       #DIM REF DATA\n\
                       RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid reference arguments are isolated");
    let diagnostics = &program.skipped_functions[0].diagnostics;
    for code in [
        "E_VERIFY_CALL_REF_VARIABLE",
        "E_VERIFY_CALL_REF_TYPE",
        "E_VERIFY_CALL_REF_REQUIRED",
    ] {
        assert!(
            diagnostics.iter().any(|diagnostic| diagnostic.code == code),
            "missing {code}: {diagnostics:?}"
        );
    }
}

#[test]
fn accepts_indexed_non_character_reference_arguments() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "reference-indexed.erb".into(),
            text: "#DIM MATRIX, 2, 2\n\
                       @SYSTEM_TITLE\n\
                       CALL EDIT(MATRIX:0:0)\n\
                       RETURN\n\
                       @EDIT(DATA)\n\
                       #DIM REF DATA, 0, 0\n\
                       RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("indexed reference arguments should compile");
    assert!(program.skipped_functions.is_empty(), "{program:?}");
}

#[test]
fn rejects_non_assignable_parameter_targets() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "constant-parameter.erb".into(),
            text: "#DIM CONST LOCK = 1\n\
                       @SYSTEM_TITLE\n\
                       CALL EDIT, 9\n\
                       RETURN\n\
                       @EDIT, LOCK\n\
                       RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid parameter targets are isolated");
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "EDIT"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_VERIFY_PARAMETER_TARGET")
    }));
}

#[test]
fn rejects_computed_parameter_targets() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "computed-parameter.erb".into(),
            text: "@SYSTEM_TITLE\n\
                       CALL EDIT, 9\n\
                       RETURN\n\
                       @EDIT, CHARANUM\n\
                       RETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid computed parameter targets are isolated");
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "EDIT"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_VERIFY_PARAMETER_TARGET")
    }));
}

#[test]
fn compatibility_error_lines_preserve_verifier_faults() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("CompatiErrorLine".into(), crate::ProjectConfigValue::Int(1));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/RECOVERY.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTVL 1 + \"\"\nPRINTL done\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("recoverable verifier error remains callable");
    assert!(program.skipped_functions.is_empty());
    assert!(program.code.iter().any(|instruction| matches!(
        instruction,
        crate::Instruction::Fault(value) if value.code == "E_VERIFY_BINARY_TYPE"
    )));
}

#[test]
fn dynamic_initializer_layout_compares_resolved_strings() {
    let old = compile_layout(
        "@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n@F\n#DIMS DYNAMIC S = \"same\"\nPRINTSL S\nRETURN\n",
    );
    let shifted = compile_layout(
        "@SYSTEM_TITLE\nINPUT\nPRINTL replacement\nPRINTL old\nRETURN\n@F\n#DIMS DYNAMIC S = \"same\"\nPRINTSL S\nRETURN\n",
    );
    let changed = compile_layout(
        "@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n@F\n#DIMS DYNAMIC S = \"different\"\nPRINTSL S\nRETURN\n",
    );
    assert!(old.skipped_functions.is_empty());
    assert!(shifted.skipped_functions.is_empty());
    assert!(changed.skipped_functions.is_empty());
    let id = old
        .variables
        .iter()
        .position(|name| name == "__BRERA_LOCAL_1_S")
        .unwrap();
    assert_ne!(
        old.variable_layouts[id].initial_values,
        shifted.variable_layouts[id].initial_values
    );
    assert_eq!(
        old.variable_layouts[id].initial_values,
        changed.variable_layouts[id].initial_values
    );
    let old = ProgramLayout::from(&old);
    let shifted = ProgramLayout::from(&shifted);
    let changed = ProgramLayout::from(&changed);
    assert!(old.is_compatible_with(&shifted));
    assert!(old.compare(&shifted).is_empty());
    assert!(!old.is_compatible_with(&changed));
    assert!(
        old.compare(&changed)
            .iter()
            .any(|issue| matches!(issue, ProgramLayoutIssue::Variable { .. }))
    );
}

#[test]
fn nested_dynamic_initializer_layout_compares_resolved_strings() {
    let source = |prefix: &str, suffix: &str| {
        format!(
            "@SYSTEM_TITLE\n{prefix}CALL WORK, 7\nRETURN\n@WORK(ARG)\n#DIMS DYNAMIC S = TOSTR(ARG) + \"{suffix}\"\nPRINTSL S\nRETURN\n"
        )
    };
    let old = ProgramLayout::from(&compile_layout(&source("", "same")));
    let shifted = ProgramLayout::from(&compile_layout(&source("PRINTL unrelated\n", "same")));
    let changed = ProgramLayout::from(&compile_layout(&source("", "different")));
    assert!(old.compare(&shifted).is_empty());
    assert!(old.is_compatible_with(&shifted));
    assert!(!old.is_compatible_with(&changed));
}

#[test]
fn parameter_target_and_defaults_compare_resolved_strings() {
    let source = |prefix: &str, index: &str| {
        format!(
            "@SYSTEM_TITLE\n{prefix}CALL WORK, 7\nRETURN\n@WORK(ARG:TOINT(\"{index}\"))\nPRINTVL ARG:1\nRETURN\n"
        )
    };
    let old = ProgramLayout::from(&compile_layout(&source("", "1")));
    let shifted = ProgramLayout::from(&compile_layout(&source("PRINTL unrelated\n", "1")));
    let changed = ProgramLayout::from(&compile_layout(&source("", "2")));
    assert!(old.is_compatible_with(&shifted));
    assert!(!old.is_compatible_with(&changed));
    assert!(
        old.compare(&changed)
            .iter()
            .any(|issue| matches!(issue, ProgramLayoutIssue::Function { .. }))
    );

    let defaults = |value| {
        format!("@SYSTEM_TITLE\nCALL WORK\nRETURN\n@WORK(ARG = {value})\nPRINTVL ARG\nRETURN\n")
    };
    let default_old = ProgramLayout::from(&compile_layout(&defaults(7)));
    let default_changed = ProgramLayout::from(&compile_layout(&defaults(8)));
    assert!(!default_old.is_compatible_with(&default_changed));
}

#[test]
fn complex_initializer_layout_resolves_nested_string_ids() {
    let source = |prefix: &str, path: &str| {
        format!(
            "#DIMS OUT, 2\n@SYSTEM_TITLE\n{prefix}RETURN\n@WORK\n#DIM DYNAMIC D = XML_GET_BYNAME(\"doc\", \"{path}\", OUT, 1)\nPRINTVL D\nRETURN\n"
        )
    };
    let old = ProgramLayout::from(&compile_layout(&source("", "/root")));
    let shifted = ProgramLayout::from(&compile_layout(&source("PRINTL unrelated\n", "/root")));
    let changed = ProgramLayout::from(&compile_layout(&source("", "/other")));
    assert!(old.is_compatible_with(&shifted));
    assert!(!old.is_compatible_with(&changed));

    let wire = serde_json::to_vec(&old).unwrap();
    let decoded: ProgramLayout = serde_json::from_slice(&wire).unwrap();
    assert_eq!(decoded, old);
    assert!(decoded.is_compatible_with(&shifted));
    assert!(!decoded.is_compatible_with(&changed));
}

#[test]
fn string_parameter_default_compares_value_across_pools() {
    let source = |prefix: &str, value: &str| {
        format!(
            "@SYSTEM_TITLE\n{prefix}CALL WORK\nRETURN\n@WORK(ARGS = \"{value}\")\nPRINTSL ARGS\nRETURN\n"
        )
    };
    let old = ProgramLayout::from(&compile_layout(&source("", "same")));
    let shifted = ProgramLayout::from(&compile_layout(&source("PRINTL unrelated\n", "same")));
    let changed = ProgramLayout::from(&compile_layout(&source("", "different")));
    assert!(old.is_compatible_with(&shifted));
    assert!(!old.is_compatible_with(&changed));
}

#[test]
fn layout_reuses_large_literals_and_handles_invalid_ids() {
    use brera_model::{LayoutExpression, LayoutLiteral};
    let mut program = compile_layout(
        "@SYSTEM_TITLE\nRETURN\n@F\n#DIMS DYNAMIC S, 2 = \"same\", \"same\"\nRETURN\n",
    );
    let variable = program
        .variables
        .iter()
        .position(|name| name == "__BRERA_LOCAL_1_S")
        .unwrap();
    let string = program
        .strings
        .iter()
        .position(|value| value == "same")
        .unwrap();
    program.strings[string] = "x".repeat(512 * 1024);
    let duplicate = program.strings.len() as u32;
    program.strings.push(program.strings[string].clone());
    let values = &mut program.variable_layouts[variable].initial_values;
    values[1] = vec![ExprOp::String(duplicate)].into();
    let layout = ProgramLayout::from(&program);
    let values = &layout.variables[variable].initial_values;
    let (
        LayoutExpression::WithStrings {
            literals: first, ..
        },
        LayoutExpression::WithStrings {
            literals: second, ..
        },
    ) = (&values[0], &values[1])
    else {
        panic!("expected string initializers")
    };
    let (LayoutLiteral::Text(first), LayoutLiteral::Text(second)) = (&first[0], &second[0]) else {
        panic!("expected text literals")
    };
    assert!(Arc::ptr_eq(first, second));
    assert!(format!("{:?}", layout.variables[variable]).len() < 2_000);

    let mut equivalent = program.clone();
    equivalent.variable_layouts[variable].initial_values[1] =
        vec![ExprOp::String(string as u32)].into();
    assert!(layout.is_compatible_with(&ProgramLayout::from(&equivalent)));
    equivalent.variable_layouts[variable].initial_values[1] = vec![ExprOp::String(u32::MAX)].into();
    let invalid = ProgramLayout::from(&equivalent);
    assert!(!layout.is_compatible_with(&invalid));
    assert!(!invalid.is_compatible_with(&invalid));
    assert!(invalid.compare(&invalid).iter().any(|issue| matches!(issue,
        ProgramLayoutIssue::State { component } if component == "invalidStringLiteral"
    )));
}

#[test]
fn utf16_literal_layout_and_verifier_use_pooled_values() {
    let mut program =
        compile_layout("@SYSTEM_TITLE\nRETURN\n@F\n#DIMS DYNAMIC S = \"x\"\nRETURN\n");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "__BRERA_LOCAL_1_S")
        .unwrap();
    let id = program.strings.len() as u32;
    program.strings.push("0064d800".into());
    program.variable_layouts[variable].initial_values[0] = vec![ExprOp::Utf16String(id)].into();
    assert!(crate::verify_program(&program).is_empty());
    let layout = ProgramLayout::from(&program);
    let mut shifted = program.clone();
    shifted.strings.push("0064d800".into());
    shifted.variable_layouts[variable].initial_values[0] = vec![ExprOp::Utf16String(id + 1)].into();
    assert!(layout.is_compatible_with(&ProgramLayout::from(&shifted)));
    shifted.strings[id as usize + 1] = "0065d800".into();
    assert!(!layout.is_compatible_with(&ProgramLayout::from(&shifted)));
    for invalid in ["d8000", "D800", "d80g", "d800dc00", "0064"] {
        shifted.strings[id as usize + 1] = invalid.into();
        assert!(
            crate::verify_program(&shifted)
                .iter()
                .any(|d| d.code == "E_VERIFY_STRING_ID"),
            "{invalid}"
        );
    }
}

#[test]
fn rejects_deep_compiled_expression_without_recursing_unbounded() {
    let mut program = compile_layout("@SYSTEM_TITLE\nPRINTVL 1\nRETURN\n");
    let mut expression = smallvec::smallvec![ExprOp::Int(1)];
    for _ in 0..300 {
        expression = smallvec::smallvec![ExprOp::Int(1), ExprOp::LogicalAnd(Box::new(expression))];
    }
    let value = program
        .code
        .iter_mut()
        .find_map(|instruction| match instruction.untracked_mut() {
            Instruction::Print { value, .. } => Some(value),
            Instruction::PrintValues { values, .. } => values.first_mut(),
            _ => None,
        })
        .unwrap();
    *value = expression;
    assert!(
        crate::verify_program(&program)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_EXPR_DEPTH")
    );
}
