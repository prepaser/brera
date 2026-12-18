use super::*;

pub(super) fn vm(source: &str) -> Vm {
    vm_with_extended(source, ExtendedDataConfig::default())
}

pub(super) fn vm_with_runtime_flags(source: &str, flags: &[(&str, i64)]) -> Vm {
    let mut project_config = ProjectConfig::default();
    for (key, value) in flags {
        project_config
            .runtime_values
            .insert((*key).into(), brera_core::ProjectConfigValue::Int(*value));
    }
    Vm::new(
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
    )
}

pub(super) fn vm_with_extended(source: &str, extended_data: ExtendedDataConfig) -> Vm {
    Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: Vec::new(),
            extended_data,
            translations: brera_core::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
        })
        .unwrap(),
    )
}

pub(super) fn run_to_input(vm: &mut Vm) -> u64 {
    for _ in 0..100 {
        match vm.run(100) {
            VmEvent::NeedInput { generation, .. } => return generation,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected input, got {event:?}"),
        }
    }
    panic!("input fixture did not suspend")
}

pub(super) fn text_lines(lines: &[&str]) -> Vec<OutputOp> {
    lines
        .iter()
        .flat_map(|line| {
            [
                OutputOp::Text {
                    text: (*line).into(),
                },
                OutputOp::Newline,
            ]
        })
        .collect()
}

pub(super) fn default_title_vm(source: &str, save_data_count: i64) -> Vm {
    let string = |name: &str, value: &str| BundleVariable {
        name: name.into(),
        indices: Vec::new(),
        value: Some(InitialValue::String(value.into())),
        dimensions: None,
        forbidden: false,
    };
    let integer = |name: &str, value| BundleVariable {
        name: name.into(),
        indices: Vec::new(),
        value: Some(InitialValue::Int(value)),
        dimensions: None,
        forbidden: false,
    };
    Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            initial_variables: vec![
                string("GAMEBASE_TITLE", "Default title"),
                string("GAMEBASE_AUTHOR", "Author"),
                string("GAMEBASE_YEAR", "2026"),
                string("GAMEBASE_INFO", "Details"),
                integer("GAMEBASE_VERSION", 1_234),
                integer("GAMEBASE_DEFAULTCHARA", 1),
            ],
            character_templates: vec![
                CharacterTemplate {
                    no: 0,
                    csv_no: 0,
                    special: false,
                    values: Vec::new(),
                },
                CharacterTemplate {
                    no: 1,
                    csv_no: 1,
                    special: false,
                    values: Vec::new(),
                },
            ],
            project_config: Some(ProjectConfig {
                save_data_count,
                draw_line_string: "=".into(),
                title_menu_string0: "New game".into(),
                title_menu_string1: "Load game".into(),
                ..ProjectConfig::default()
            }),
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap(),
    )
}

pub(super) fn output_text(ops: &[OutputOp]) -> String {
    ops.iter()
        .filter_map(|op| match op {
            OutputOp::Text { text }
            | OutputOp::PlainText { text }
            | OutputOp::SingleLine { text } => Some(text.to_string_lossy()),
            OutputOp::Button { label, .. } => Some(label.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn startup_load_label_is_hidden_by_display_report() {
    let mut config = ProjectConfig::default();
    config.runtime_values.insert(
        "DisplayReport".into(),
        brera_core::ProjectConfigValue::Int(1),
    );
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTL first\nRETURN\n".into(),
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
                OutputOp::Text {
                    text: "first".into(),
                },
                OutputOp::Newline
            ],
        }
    );
}

#[test]
fn clicked_choice_echoes_its_value_on_a_new_line() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTBUTTON \"Pick\", 7\nINPUT\nPRINTL done\nRETURN\n");
    assert!(matches!(vm.run(100), VmEvent::OutputBatch { .. }));
    let VmEvent::NeedInput { generation, .. } = vm.run(100) else {
        panic!("expected input");
    };
    vm.resume_input_with_mouse_echo(generation, Value::Int(7), None, true)
        .unwrap();
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Newline,
                OutputOp::Text { text: "7".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "done".into(),
                },
                OutputOp::Newline,
            ],
        }
    );
}

#[test]
fn nand_and_nor_short_circuit_mutating_operands() {
    let mut vm = vm(
        "#DIM INDEX\n@SYSTEM_TITLE\nPRINTVL 0 !& INDEX++\nPRINTVL INDEX\nPRINTVL 1 !| INDEX++\nPRINTVL INDEX\nPRINTVL 1 !& INDEX++\nPRINTVL INDEX\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected logical output");
    };
    assert_eq!(output_text(&ops), "1\n0\n0\n0\n1\n1");
}

#[test]
fn clearmemory_returns_zero_and_records_browser_approximation() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL CLEARMEMORY()\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected CLEARMEMORY output");
    };
    assert_eq!(output_text(&ops), "0");
    let approximation = &vm.inspect_approximations()[0];
    assert_eq!(approximation.builtin, "CLEARMEMORY");
    assert_eq!(approximation.reason, "browser-no-working-set-gc");
    assert_eq!(approximation.count, 1);
}

#[test]
fn evaluates_computed_runtime_variables() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTVL RAND:1\nPRINTVL __INT_MAX__\nPRINTSL __FUNCTION__\nPRINTSL __FILE__\nPRINTVL LINECOUNT\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "0".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: i64::MAX.to_string().into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "SYSTEM_TITLE".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "ERB/TEST.ERB".into()
                },
                OutputOp::Newline,
                OutputOp::Text { text: "4".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn forced_twait_only_accepts_its_timeout() {
    let mut vm = vm("@SYSTEM_TITLE\nTWAIT 10, 1\nPRINTL done\nRETURN\n");
    let VmEvent::NeedInput {
        generation,
        timeout_ms,
        accept_input,
        ..
    } = vm.run(100)
    else {
        panic!("expected timed wait");
    };
    assert_eq!(timeout_ms, Some(10));
    assert!(!accept_input);
    assert!(
        vm.resume_input(generation, Value::String(String::new()))
            .is_err()
    );
    vm.resume_timeout(generation).unwrap();
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "done".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn binds_omitted_standard_string_argument_index() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nPRINTSL LABEL(\"secondary\")\nRETURN\n@LABEL(ARGS)\n#FUNCTIONS\nSELECTCASE ARGS\nCASE \"secondary\"\nRETURNF \"Secondary\"\nENDSELECT\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "Secondary".into(),
                },
                OutputOp::Newline,
            ],
        }
    );
}

#[test]
fn literal_selectcase_dispatch_preserves_first_match_and_caseelse() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nX = 2\nSELECTCASE X\nCASE 2\nPRINTL first\nCASE 2\nPRINTL duplicate\nCASEELSE\nPRINTL other\nENDSELECT\nARGS = \"missing\"\nSELECTCASE ARGS\nCASE \"found\"\nPRINTL found\nCASEELSE\nPRINTL fallback\nENDSELECT\nRETURN\n",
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
                    text: "fallback".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn game_save_load_rebuilds_static_private_registries() {
    let source = r#"#DIM HUGE_A, 1000000
#DIM HUGE_B, 1000000
@SYSTEM_TITLE
CALL MAKE_ALL
RETURN
@EVENTLOAD
CALL MAKE_ALL
RETURN
@MAKE_ALL
SIF LOCAL
    RETURN
CALLF REGISTRY_TEST("MAKE", "character data")
LOCAL++
@REGISTRY_TEST(COMMAND, ARGS:0)
#FUNCTION
#DIMS COMMAND
#DIMS NAMES, 4
#DIM COUNT
SELECTCASE COMMAND
CASE "MAKE"
    SIF FINDELEMENT(NAMES, ESCAPE(ARGS:0), 1, , 1) > 0
        THROW duplicate %ARGS:0%
    COUNT++
    NAMES:COUNT = %ARGS:0%
ENDSELECT
RETURNF 0
"#;
    let mut vm = vm(source);
    assert!(matches!(vm.run(10_000), VmEvent::Halt { .. }));
    let document = vm.save_document("slot".into()).unwrap();

    vm.load_document(0, &document).unwrap();
    let event = vm.function_ids["EVENTLOAD"];
    vm.current_function = Some(event);
    vm.pc = vm
        .program
        .function(event)
        .expect("EVENTLOAD function")
        .entry;
    vm.halted = false;

    assert!(matches!(vm.run(10_000), VmEvent::Halt { .. }));
}
#[test]
fn static_private_variables_persist_across_calls() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL DEFAULT_STATIC\nCALL DEFAULT_STATIC\nCALL EXPLICIT_STATIC\nCALL EXPLICIT_STATIC\nRETURN\n@DEFAULT_STATIC\n#DIM VALUE\nVALUE++\nPRINTVL VALUE\nRETURN\n@EXPLICIT_STATIC\n#DIM STATIC VALUE\nVALUE++\nPRINTVL VALUE\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "1".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "2".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "1".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "2".into() },
                OutputOp::Newline,
            ]
        }
    );
}
