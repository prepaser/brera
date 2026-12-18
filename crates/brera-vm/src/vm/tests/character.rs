use super::*;

#[test]
fn rejects_character_growth_at_the_shared_limit() {
    let mut vm = vm("@SYSTEM_TITLE\nRETURN\n");
    vm.data.character_count = crate::MAX_CHARACTERS as u32;
    let VmEvent::Fault { fault } = vm
        .ensure_character_capacity(1, brera_core::Span::default())
        .unwrap_err()
    else {
        panic!("expected character limit fault");
    };
    assert_eq!(fault.code, "E_CHARACTER_LIMIT");
}

#[test]
fn varset_clears_only_the_selected_sparse_character_slice() {
    let mut vm = vm("@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\n\
         CFLAG:0:1 = 11\nCFLAG:0:2 = 12\nCFLAG:1:1 = 21\n\
         VARSET CFLAG:0:0, 0\n\
         PRINTFORML {CFLAG:0:1},{CFLAG:0:2},{CFLAG:1:1}\nRETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(10_000) else {
        panic!("expected sparse character output");
    };
    assert_eq!(output_text(&ops), "0,0,21");
    assert!(
        vm.data
            .indexed_variables
            .characters_indexed(vm.variable_ids["CFLAG"])
    );
}

#[test]
fn partial_character_varset_preserves_index_and_other_slots() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nCFLAG:0:1 = 11\nCFLAG:0:2 = 12\nCFLAG:1:1 = 21\nVARSET CFLAG:0:0, 0, 1, 2\nRETURN\n",
    );
    assert!(matches!(runtime.run(1_000), VmEvent::Halt { .. }));
    let variable = runtime.variable_ids["CFLAG"];
    assert!(runtime.data.indexed_variables.characters_indexed(variable));
    assert_eq!(runtime.get(variable, &[0, 1]).as_int(), 0);
    assert_eq!(runtime.get(variable, &[0, 2]).as_int(), 12);
    assert_eq!(runtime.get(variable, &[1, 1]).as_int(), 21);
}

#[test]
fn inspection_selects_the_first_32_sparse_indices_per_variable() {
    let mut runtime = vm("#DIM CHARADATA CVAR, 40\n#DIM BVAR, 100000\n@SYSTEM_TITLE\nRETURN\n");
    runtime.data.character_count = 2;
    let character = runtime.variable_ids["CVAR"];
    let array = runtime.variable_ids["BVAR"];
    for slot in (0..2).rev() {
        for index in (0..40).rev() {
            runtime.set_internal(
                character,
                vec![slot, index],
                Value::Int(slot * 100 + index + 1),
            );
        }
    }
    for index in (0..50).rev() {
        runtime.set_internal(array, vec![index], Value::Int(index + 1));
    }
    let inspected = runtime.inspect();
    let character_values = inspected
        .iter()
        .filter(|(name, _)| name.starts_with("CVAR:"))
        .cloned()
        .collect::<Vec<_>>();
    let array_values = inspected
        .iter()
        .filter(|(name, _)| name.starts_with("BVAR:"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        character_values,
        (0..32)
            .map(|index| (format!("CVAR:0,{index}"), Value::Int(index + 1)))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        array_values,
        (1..=32)
            .map(|index| (format!("BVAR:{index}"), Value::Int(index + 1)))
            .collect::<Vec<_>>()
    );
}

#[test]
fn character_variable_shorthand_uses_target_for_reads_and_writes() {
    let mut vm = vm("@SYSTEM_TITLE\n\
         ADDVOIDCHARA\n\
         ADDVOIDCHARA\n\
         TARGET = 1\n\
         MAXBASE:0:4 = 100\n\
         MAXBASE:1:4 = 2000\n\
         PRINTVL MAXBASE:4\n\
         MAXBASE:4 += 5\n\
         MAXBASE:4++\n\
         PRINTVL MAXBASE:4\n\
         PRINTVL MAXBASE:0:4\n\
         RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(200) else {
        panic!("expected character variable output");
    };
    assert_eq!(output_text(&ops), "2000\n2006\n100");
}

#[test]
fn varset_character_array_shorthand_uses_target_for_the_character_slot() {
    let mut vm = vm("@SYSTEM_TITLE\n\
         ADDVOIDCHARA\n\
         ADDVOIDCHARA\n\
         TARGET = 0\n\
         VARSET CFLAG:1, 9\n\
         PRINTFORML {CFLAG:0:1},{CFLAG:1:1}\n\
         RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(200) else {
        panic!("expected VARSET output");
    };
    assert_eq!(output_text(&ops), "9,0");
}

#[test]
fn sort_character_array_resolves_runtime_string_index_names() {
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
            path: "ERB/TEST.ERB".into(),
            text: "#DIMS KEY_NAME\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nMASTER = -1\nTARGET = -1\nCFLAG:0:0 = 10\nCFLAG:1:0 = 20\nCFLAG:0:1 = 20\nCFLAG:1:1 = 10\nCFLAG:0:2 = 100\nCFLAG:1:2 = 200\nKEY_NAME = \"Score\"\nSORTCHARA CFLAG:KEY_NAME, FORWARD\nPRINTVL CFLAG:0:2\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(200) else {
        panic!("expected SORTCHARA output");
    };
    assert_eq!(output_text(&ops), "200");
}

#[test]
fn character_array_shorthand_defaults_omitted_indices_to_zero() {
    let mut vm = vm("#DIM CHARADATA TAG, 1\n\
         @SYSTEM_TITLE\n\
         ADDVOIDCHARA\n\
         ADDVOIDCHARA\n\
         TARGET = 1\n\
         TAG = 7\n\
         PRINTVL TAG\n\
         PRINTVL TAG:0:0\n\
         PRINTVL TAG:1:0\n\
         RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(200) else {
        panic!("expected character array output");
    };
    assert_eq!(output_text(&ops), "7\n0\n7");
}

#[test]
fn character_variable_shorthand_survives_positional_calls() {
    let mut vm = vm("@SYSTEM_TITLE\n\
         ADDVOIDCHARA\n\
         ADDVOIDCHARA\n\
         TARGET = 1\n\
         BASE:1:4 = 2000\n\
         MAXBASE:1:4 = 2000\n\
         A = BASE:4\n\
         CALL PRINT_BAR_4, A, MAXBASE:4, 32\n\
         RETURN\n\
         @PRINT_BAR_4(ARG, ARG:1, ARG:2)\n\
         PRINTFORML {ARG},{ARG:1},{ARG:2},{ARG * 100 / ARG:1}\n\
         RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(200) else {
        panic!("expected positional call output");
    };
    assert_eq!(output_text(&ops), "2000,2000,32,100");
}

#[test]
fn character_array_commands_use_the_current_target_slot() {
    let mut vm = vm("#DIM CHARADATA VALUES, 3\n\
         @SYSTEM_TITLE\n\
         ADDVOIDCHARA\n\
         ADDVOIDCHARA\n\
         VALUES:0:0 = 30\n\
         VALUES:0:1 = 20\n\
         VALUES:0:2 = 10\n\
         VALUES:1:0 = 3\n\
         VALUES:1:1 = 1\n\
         VALUES:1:2 = 2\n\
         TARGET = 1\n\
         ARRAYSORT VALUES\n\
         ARRAYSHIFT VALUES, 1, 0\n\
         ARRAYREMOVE VALUES, 0, 1\n\
         PRINTFORML {VALUES:1:0},{VALUES:1:1},{VALUES:1:2}\n\
         PRINTFORML {VALUES:0:0},{VALUES:0:1},{VALUES:0:2}\n\
         RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected character array output");
    };
    assert_eq!(output_text(&ops), "1,2,0\n30,20,10");
}

#[test]
fn character_array_swap_normalizes_both_shorthand_targets() {
    let mut vm = vm("@SYSTEM_TITLE\n\
         ADDVOIDCHARA\n\
         ADDVOIDCHARA\n\
         TARGET = 1\n\
         BASE:0:0 = 30\n\
         BASE:0:1 = 40\n\
         BASE:1:0 = 10\n\
         BASE:1:1 = 20\n\
         SWAP BASE:0, BASE:1\n\
         PRINTFORML {BASE:1:0},{BASE:1:1}\n\
         PRINTFORML {BASE:0:0},{BASE:0:1}\n\
         RETURN\n");
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected character swap output");
    };
    assert_eq!(output_text(&ops), "20,10\n30,40");
}

#[test]
fn character_variable_shorthand_rejects_an_invalid_rank() {
    let vm = vm("@SYSTEM_TITLE\nPRINTVL MAXBASE:0:4\nRETURN\n");
    let variable = vm.variable_ids["MAXBASE"];
    let error = vm
        .normalize_variable_indices(variable, &[0, 4, 1], brera_core::Span::default())
        .unwrap_err();
    let VmEvent::Fault { fault } = error else {
        panic!("expected invalid rank fault");
    };
    assert_eq!(fault.code, "E_INDEX_COUNT");
}

#[test]
fn adds_character_templates_and_exposes_csv_names() {
    let template = |csv_no, name: &str, base| CharacterTemplate {
        no: csv_no,
        csv_no,
        special: false,
        values: vec![
            BundleVariable {
                name: "NAME".into(),
                indices: Vec::new(),
                value: Some(InitialValue::String(name.into())),
                dimensions: None,
                forbidden: false,
            },
            BundleVariable {
                name: "MAXBASE".into(),
                indices: vec![0],
                value: Some(InitialValue::Int(base)),
                dimensions: None,
                forbidden: false,
            },
            BundleVariable {
                name: "ABL".into(),
                indices: vec![1],
                value: Some(InitialValue::Int(3)),
                dimensions: None,
                forbidden: false,
            },
            BundleVariable {
                name: "CSTR".into(),
                indices: vec![0],
                value: Some(InitialValue::String("hello".into())),
                dimensions: None,
                forbidden: false,
            },
        ],
    };
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: vec![template(0, "Master", 2_000), template(1, "Subject", 1_500)],
            index_names: Vec::new(),
            extended_data: brera_core::ExtendedDataConfig::default(),
            translations: brera_core::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nADDDEFCHARA\nADDCHARA 1\nPRINTVL CHARANUM\nPRINTSL CSVNAME(1)\nPRINTVL CSVABL(1, 1)\nPRINTSL CSVCSTR(1, 0)\nPRINTSL NAME:1\nPRINTVL BASE:1:0\nADDCOPYCHARA 1\nSWAPCHARA 0, 2\nPRINTSL NAME:0\nCOPYCHARA 0, 1\nDELCHARA 2\nPRINTVL CHARANUM\nPRINTSL NAME:1\nDELALLCHARA\nADDVOIDCHARA\nPRINTVL CHARANUM\nRETURN\n".into(),
                layer: 0,
            }],
        })
        .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "2".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "Subject".into()
                },
                OutputOp::Newline,
                OutputOp::Text { text: "3".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "hello".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "Subject".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "1500".into()
                },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "Subject".into()
                },
                OutputOp::Newline,
                OutputOp::Text { text: "2".into() },
                OutputOp::Newline,
                OutputOp::Text {
                    text: "Subject".into()
                },
                OutputOp::Newline,
                OutputOp::Text { text: "1".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn character_template_names_support_getnum_without_string_axis_indexing() {
    let string = |name: &str, value: &str| BundleVariable {
        name: name.into(),
        indices: Vec::new(),
        value: Some(InitialValue::String(value.into())),
        dimensions: None,
        forbidden: false,
    };
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        character_templates: vec![CharacterTemplate {
            no: 7,
            csv_no: 1,
            special: false,
            values: vec![
                string("NAME", "SubjectC"),
                string("CALLNAME", "Sub"),
                string("NICKNAME", "Nick"),
                string("MASTERNAME", "Master"),
            ],
        }, CharacterTemplate {
            no: 8,
            csv_no: 2,
            special: false,
            values: vec![string("NAME", "SubjectD")],
        }, CharacterTemplate {
            no: 9,
            csv_no: 3,
            special: false,
            values: vec![string("NAME", "SubjectC")],
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM SubjectC\n#DIM CONST NAME_INDEX = GETNUM(NAME, \"SubjectC\")\n@SYSTEM_TITLE\nSubjectC = 1\nADDCHARA 7\nADDCHARA 8\nRELATION:0:\"Nick\" = 42\nPRINTVL NAME_INDEX\nPRINTVL GETNUM(CALLNAME, \"Sub\")\nPRINTVL GETNUM(RELATION, \"Nick\")\nPRINTVL GETNUMB(\"NAME\", \"Master\")\nPRINTSL NAME:SubjectC\nPRINTVL RELATION:0:\"Nick\"\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert!(!program.index_names.iter().any(|entry| {
        matches!(
            program.variables[entry.variable as usize].as_str(),
            "NAME" | "CALLNAME" | "RELATION"
        ) && entry.name == "SubjectC"
    }));
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(200) else {
        panic!("expected GETNUM output");
    };
    assert_eq!(output_text(&ops), "7\n7\n7\n7\nSubjectD\n42");
}

#[test]
fn duplicate_character_aliases_resolve_to_lowest_number_independent_of_source_order() {
    let templates = [9, 7]
        .into_iter()
        .map(|no| CharacterTemplate {
            no,
            csv_no: no,
            special: false,
            values: vec![BundleVariable {
                name: "NAME".into(),
                indices: Vec::new(),
                value: Some(InitialValue::String("Duplicate".into())),
                dimensions: None,
                forbidden: false,
            }],
        })
        .collect();
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        character_templates: templates,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(), layer: 0,
            text: "#DIM CONST N = GETNUM(NAME, \"Duplicate\")\n@SYSTEM_TITLE\nADDCHARA 7\nRELATION:0:\"Duplicate\" = 42\nPRINTVL N\nPRINTVL GETNUM(NAME, \"Duplicate\")\nPRINTVL RELATION:0:7\nRETURN\n".into(),
        }],
        ..ProgramBundle::default()
    }).unwrap();
    let mut runtime = Vm::new(program);
    let VmEvent::OutputBatch { ops } = runtime.run(500) else {
        panic!("expected alias output");
    };
    assert_eq!(output_text(&ops), "7\n7\n42");
}

#[test]
fn translated_character_name_arrays_remain_searchable() {
    let templates = (0..23)
        .map(|no| CharacterTemplate {
            no,
            csv_no: no,
            special: false,
            values: Vec::new(),
        })
        .collect();
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        character_templates: templates,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: r#"
#DIMS CHARADATA nameArray, 4
#DIMS nameArrayTemp, 4
@SYSTEM_TITLE
FOR LOCAL, 0, 23
  ADDCHARA LOCAL
  CALL IndividualNameSet(LOCAL)
NEXT
PRINTSL CALLNAME:20
PRINTSL CALLNAME:21
PRINTSL CALLNAME:22
PRINTVL NOBYNAME("Gamma")
RETURN

@IndividualNameSet(ARG)
CALL IndividualNameGet(NO:ARG)
FOR LOCAL, 0, VARSIZE("nameArray")
  nameArray:ARG:LOCAL '= nameArrayTemp:LOCAL
NEXT
CALLNAME:ARG '= nameArray:ARG:3
RETURN

@IndividualNameGet(ARG)
SELECTCASE ARG
CASE 20
{
nameArrayTemp:0 '=
  "ogname", "ogcallname", "Alpha Example", "Alpha"
}

CASE 21
{
nameArrayTemp:0 '=
  "ogname", "ogcallname", "Beta Example", "Beta"
}
CASE 22
{
nameArrayTemp:0 '=
  "ogname", "ogcallname", "Gamma Example", "Gamma"
}
ENDSELECT
RETURN

@NOBYNAME(ARGS)
#FUNCTION
#DIM C_ID
ARGS '= Capitalize(ARGS)
C_ID = FINDCHARA(CALLNAME, @"%ARGS%", 1)
SIF C_ID == -1
  C_ID = FINDCHARA(NAME, @"%ARGS%", 1)
RETURNF C_ID

@Capitalize(ARGS)
#FUNCTIONS
RETURNF ARGS
"#
            .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(10_000) else {
        panic!("expected translated character output");
    };
    assert_eq!(output_text(&ops), "Alpha\nBeta\nGamma\n22");
}

#[test]
fn expression_functions_find_character_template_strings() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: vec![CharacterTemplate {
            no: 39,
            csv_no: 39,
            special: false,
            values: vec![BundleVariable {
                name: "CSTR".into(),
                indices: vec![99],
                value: Some(InitialValue::String("Target".into())),
                dimensions: None,
                forbidden: false,
            }],
        }],
        index_names: Vec::new(),
        extended_data: brera_core::ExtendedDataConfig::default(),
        translations: brera_core::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nADDCHARA 39\nPRINTVL NAME_TO_CHARA(\"Target\")\nRETURN\n@NAME_TO_CHARA(ARGS:0)\n#FUNCTION\nFOR LOCAL:0, 0, CHARANUM\nSIF CSTR:(LOCAL:0):99 == ARGS:0\nRETURNF LOCAL:0\nNEXT\nRETURNF -1\n".into(),
            layer: 0,
        }],
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "0");
}

#[test]
fn sparse_character_csv_loop_preserves_named_call_arguments() {
    let template = |no, name: &str| CharacterTemplate {
        no,
        csv_no: no,
        special: false,
        values: vec![BundleVariable {
            name: "CSTR".into(),
            indices: vec![99],
            value: Some(InitialValue::String(name.into())),
            dimensions: None,
            forbidden: false,
        }],
    };
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        character_templates: vec![template(0, "Master"), template(39, "Target")],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nFOR LOCAL:0, 0, 40\nSIF EXISTCSV(LOCAL:0)\nCALL ADD_FROM_CSV(LOCAL:0)\nNEXT\nPRINTVL CHARANUM\nPRINTVL NAME_TO_CHARA(\"Target\")\nRETURN\n@ADD_FROM_CSV(CSVNO)\n#DIM CSVNO\nADDCHARA CSVNO\nRETURN\n@NAME_TO_CHARA(ARGS:0)\n#FUNCTION\nFOR LOCAL:0, 0, CHARANUM\nSIF CSTR:(LOCAL:0):99 == ARGS:0\nRETURNF LOCAL:0\nNEXT\nRETURNF -1\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "2\n1");
}

#[test]
fn separates_template_numbers_from_character_file_numbers() {
    let template = |no, csv_no, name: &str| CharacterTemplate {
        no,
        csv_no,
        special: false,
        values: vec![BundleVariable {
            name: "NAME".into(),
            indices: Vec::new(),
            value: Some(InitialValue::String(name.into())),
            dimensions: None,
            forbidden: false,
        }],
    };
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: vec![
                template(10, 0, "file zero"),
                template(0, 10, "template zero"),
            ],
            index_names: Vec::new(),
            extended_data: brera_core::ExtendedDataConfig::default(),
            translations: brera_core::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nADDDEFCHARA\nADDCHARA 0\nPRINTVL NO:0\nPRINTSL NAME:0\nPRINTVL NO:1\nPRINTSL NAME:1\nRETURN\n".into(),
                layer: 0,
            }],
        })
        .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["10", "file zero", "0", "template zero"])
        }
    );
}

#[test]
fn separates_normal_and_sp_character_templates() {
    let template = |special, name: &str| CharacterTemplate {
        no: 1,
        csv_no: 1,
        special,
        values: vec![
            BundleVariable {
                name: "NAME".into(),
                indices: Vec::new(),
                value: Some(InitialValue::String(name.into())),
                dimensions: None,
                forbidden: false,
            },
            BundleVariable {
                name: "CFLAG".into(),
                indices: vec![0],
                value: Some(InitialValue::Int(i64::from(special))),
                dimensions: None,
                forbidden: false,
            },
        ],
    };
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: vec![template(false, "normal"), template(true, "special")],
            index_names: Vec::new(),
            extended_data: brera_core::ExtendedDataConfig::default(),
            translations: brera_core::TranslationTables::default(),
            renames: Vec::new(),
            project_config: Some(ProjectConfig {
                sp_characters: true,
                ..ProjectConfig::default()
            }),
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nADDCHARA 1\nADDSPCHARA 1\nPRINTVL GETCHARA(1)\nPRINTVL GETSPCHARA(1)\nPRINTVL GETCHARA(1, 1)\nPRINTSL CSVNAME(1, 1)\nPRINTSL NAME:0\nPRINTSL NAME:1\nPRINTVL CFLAG:1:0\nRETURN\n"
                    .into(),
                layer: 0,
            }],
        })
        .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["0", "1", "0", "special", "normal", "special", "1"])
        }
    );
}

#[test]
fn preserves_character_template_zero_empty_and_last_values_with_sp_off() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        character_templates: vec![CharacterTemplate {
            no: 1,
            csv_no: 1,
            special: true,
            values: vec![
                BundleVariable {
                    name: "RELATION".into(),
                    indices: vec![0],
                    value: Some(InitialValue::Int(0)),
                    dimensions: None,
                    forbidden: false,
                },
                BundleVariable {
                    name: "CSTR".into(),
                    indices: vec![0],
                    value: Some(InitialValue::String("first".into())),
                    dimensions: None,
                    forbidden: false,
                },
                BundleVariable {
                    name: "CSTR".into(),
                    indices: vec![0],
                    value: Some(InitialValue::String(String::new())),
                    dimensions: None,
                    forbidden: false,
                },
                BundleVariable {
                    name: "CFLAG".into(),
                    indices: vec![0],
                    value: Some(InitialValue::Int(7)),
                    dimensions: None,
                    forbidden: false,
                },
            ],
        }],
        project_config: Some(ProjectConfig {
            relation_default: 7,
            ..ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nADDCHARA 1\nPRINTVL RELATION:0:0\nPRINTSL CSTR:0:0\nPRINTVL CFLAG:0:0\nPRINTVL EXISTCSV(1)\nPRINTSL CSVNAME(1)\nPRINTVL CSVRELATION(1, 0)\nPRINTSL CSVCSTR(1, 0)\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let mut output = Vec::new();
    for _ in 0..10 {
        match vm.run(100) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output_text(&output), "0\n\n7\n1\n\n0\n");
                return;
            }
            event => panic!("unexpected character template event: {event:?}"),
        }
    }
    panic!("character template program did not finish");
}

#[test]
fn resolves_csv_and_erd_names_to_typed_indices() {
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: vec![
                IndexName {
                    variable: "ABL".into(),
                    dimension: 0,
                    name: "Skill".into(),
                    index: 1,
                    source: "ABL.als".into(),
                },
                IndexName {
                    variable: "CUSTOM".into(),
                    dimension: 1,
                    name: "Last".into(),
                    index: 2,
                    source: "CUSTOM@2.erd".into(),
                },
            ],
            extended_data: brera_core::ExtendedDataConfig::default(),
            translations: brera_core::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "#DIM CUSTOM, 2, 3\n@SYSTEM_TITLE\nADDVOIDCHARA\nABL:0:Skill = 7\nCUSTOM:1:Last = 9\nPRINTVL ABL:0:Skill\nPRINTVL CUSTOM:1:Last\nPRINTSL ERDNAME(CUSTOM, 2, 2)\nRETURN\n"
                    .into(),
                layer: 0,
            }],
        })
        .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["7", "9", "Last"])
        }
    );
}

#[test]
fn resolves_runtime_string_values_as_named_variable_indices() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![
            IndexName {
                variable: "MAXBASE".into(),
                dimension: 0,
                name: "Health".into(),
                index: 0,
                source: "BASE.csv".into(),
            },
            IndexName {
                variable: "MAXBASE".into(),
                dimension: 0,
                name: "Energy".into(),
                index: 1,
                source: "BASE.csv".into(),
            },
        ],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nADDVOIDCHARA\nRESULTS = \"Health\"\nMAXBASE:0:RESULTS = 2000\nMAXBASE:0:RESULTS++\nRESULTS = \"Energy\"\nMAXBASE:0:RESULTS = 1200\nRESULTS = \"Health\"\nPRINTFORM {MAXBASE:0:RESULTS}/\nRESULTS = \"Energy\"\nPRINTFORM {MAXBASE:0:RESULTS}\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops, .. } = vm.run(100) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "2001/\n1200");
}

#[test]
fn runtime_named_indices_keep_the_first_duplicate_mapping() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![
            IndexName {
                variable: "MAXBASE".into(),
                dimension: 0,
                name: "Health".into(),
                index: 0,
                source: "BASE.csv".into(),
            },
            IndexName {
                variable: "MAXBASE".into(),
                dimension: 0,
                name: "Health".into(),
                index: 1,
                source: "BASE.csv".into(),
            },
        ],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nADDVOIDCHARA\nMAXBASE:0:0 = 7\nMAXBASE:0:1 = 9\nRESULTS = \"Health\"\nPRINTVL MAXBASE:0:RESULTS\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops, .. } = vm.run(100) else {
        panic!("expected output");
    };
    assert_eq!(output_text(&ops), "7");
}

#[test]
fn faults_for_an_unknown_runtime_named_variable_index() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![IndexName {
            variable: "MAXBASE".into(),
            dimension: 0,
            name: "Health".into(),
            index: 0,
            source: "BASE.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nADDVOIDCHARA\nRESULTS = \"Missing\"\nMAXBASE:0:RESULTS = 1\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::Fault { fault } = vm.run(100) else {
        panic!("expected index fault");
    };
    assert_eq!(fault.code, "E_INDEX_RANGE");
}

#[test]
fn runtime_named_index_keys_remain_exact_when_ignore_case_is_enabled() {
    let mut project_config = ProjectConfig::default();
    project_config
        .runtime_values
        .insert("IgnoreCase".into(), brera_core::ProjectConfigValue::Int(1));
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(project_config),
        index_names: vec![
            IndexName {
                variable: "MAXBASE".into(),
                dimension: 0,
                name: "a".into(),
                index: 1,
                source: "BASE.csv".into(),
            },
            IndexName {
                variable: "MAXBASE".into(),
                dimension: 0,
                name: "A".into(),
                index: 2,
                source: "BASE.csv".into(),
            },
        ],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text:
                "@SYSTEM_TITLE\nPRINTVL GETNUM(MAXBASE, \"a\") + GETNUM(MAXBASE, \"A\")\nRETURN\n"
                    .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let variable = vm.variable_ids["MAXBASE"];
    assert_eq!(
        vm.named_index(variable, &"a".into(), None, Span::default())
            .unwrap(),
        1
    );
    assert_eq!(
        vm.named_index(variable, &"A".into(), None, Span::default())
            .unwrap(),
        2
    );
    assert_eq!(
        vm.named_index(variable, &"Aa".into(), None, Span::default())
            .unwrap(),
        -1
    );
    assert_eq!(
        vm.variable_index(variable, 1, 2, Value::String("a"), Span::default())
            .unwrap(),
        1
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected named-index output");
    };
    assert_eq!(output_text(&ops), "3");
}

#[test]
fn raw_utf16_named_index_keys_do_not_match_replacement_names() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![
            IndexName {
                variable: "A".into(),
                dimension: 0,
                name: "�".into(),
                index: 1,
                source: "A.csv".into(),
            },
            IndexName {
                variable: "CFLAG".into(),
                dimension: 0,
                name: "�".into(),
                index: 1,
                source: "CFLAG.csv".into(),
            },
        ],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM A, 2\n#DIMS IDX\n@SYSTEM_TITLE\nIDX = UNICODE(0xD800)\nPRINTVL GETNUM(A, IDX, INDEX_DIMENSION())\nPRINTVL GETNUMB(\"A\", IDX)\nRETURN\n@INDEX_DIMENSION()\n#FUNCTION\n#DIM I\nFOR I, 0, 10\nNEXT\nRETURNF 1\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let mut output = Vec::new();
    for _ in 0..500 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore named-index snapshot");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected named-index event: {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "-1\n-1");

    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![IndexName {
            variable: "CFLAG".into(),
            dimension: 0,
            name: "�".into(),
            index: 1,
            source: "CFLAG.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text:
                "#DIMS IDX\n@SYSTEM_TITLE\nIDX = UNICODE(0xD800)\nCVARSET CFLAG, IDX, 7\nRETURN\n"
                    .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::Fault { fault } = vm.run(500) else {
        panic!("expected CVARSET index fault");
    };
    assert_eq!(fault.code, "E_CVARSET_INDEX_NAME");

    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![IndexName {
            variable: "A".into(),
            dimension: 0,
            name: "�".into(),
            index: 1,
            source: "A.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM A, 2\n#DIMS IDX\n@SYSTEM_TITLE\nA:1 = 22\nIDX = \"�\"\nPRINTVL A:(IDX)\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::OutputBatch { ops } = vm.run(500) else {
        panic!("expected replacement-name output");
    };
    assert_eq!(output_text(&ops), "22");

    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![IndexName {
            variable: "A".into(),
            dimension: 0,
            name: "�".into(),
            index: 1,
            source: "A.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM A, 2\n#DIMS IDX\n@SYSTEM_TITLE\nIDX = UNICODE(0xD800)\nPRINTVL A:(IDX)\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let VmEvent::Fault { fault } = vm.run(500) else {
        panic!("expected raw-name index fault");
    };
    assert_eq!(fault.code, "E_INDEX_RANGE");
}

#[test]
fn nested_function_expression_reads_named_character_indices() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![
            IndexName {
                variable: "TALENT".into(),
                dimension: 0,
                name: "TraitA".into(),
                index: 121,
                source: "Talent.csv".into(),
            },
            IndexName {
                variable: "TALENT".into(),
                dimension: 0,
                name: "TraitB".into(),
                index: 122,
                source: "Talent.csv".into(),
            },
        ],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "#DIM TraitB\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTALENT:0:TraitB = 1\nPRINTVL TRAITCHECK(0)\nRETURN\n@TRAITCHECK(ARG)\n#FUNCTION\nRETURNF INRANGE(ARG, 0, CHARANUM - 1) ? TALENT:ARG:TraitA || TALENT:ARG:TraitB # 0\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"])
        }
    );
}

#[test]
fn dynamic_calls_read_named_character_indices_from_string_functions() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![IndexName {
            variable: "EQUIP".into(),
            dimension: 0,
            name: "Weapon".into(),
            index: 10,
            source: "EQUIP.csv".into(),
        }],
        initial_variables: vec![BundleVariable {
            name: "EQUIPNAME".into(),
            indices: vec![10],
            value: Some(InitialValue::String("Weapon".into())),
            dimensions: None,
            forbidden: false,
        }],
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET = 1\nEQUIP:Weapon = 2000\nPRINTVL EQUIP:Weapon\nPRINTVL EQUIP:TARGET:Weapon\nCALL SYNC, TARGET\nRETURN\n@SYNC(ARG)\nPRINTVL GETNUM(EQUIP, \"Weapon\")\nPRINTVL EQUIP:ARG:(SLOT())\nCALLFORM APPLY_{EQUIP:ARG:(SLOT())}\nRETURN\n@SLOT(ARG = 0)\n#FUNCTIONS\nRETURNF EQUIPNAME:(GETNUM(EQUIP, \"Weapon\") + ARG)\n@APPLY_2000\nPRINTL reached\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let mut vm = Vm::new(program);
    let mut output = Vec::new();
    loop {
        match vm.run(200) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(
        output,
        text_lines(&["2000", "2000", "10", "2000", "reached"])
    );
    assert_eq!(
        vm.dynamic_function_ids.get("APPLY_2000").copied().flatten(),
        vm.function_ids.get("APPLY_2000").copied()
    );
}

#[test]
fn character_command_arguments_share_the_expression_scheduler() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nNAME:0 = \"A\"\nADDCOPYCHARA SLOW(0)\nNAME:1 = \"B\"\nSWAPCHARA SLOW(0), SLOW(1)\nPICKUPCHARA SLOW(0), SLOW(1)\nPRINTSL NAME:0\nPRINTSL NAME:1\nDELCHARA SLOW(1)\nPRINTVL CHARANUM\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 5\nNEXT\nRETURNF V\n",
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
                if output == text_lines(&["B", "A", "1"]) {
                    return;
                }
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("character command expressions did not complete");
}

#[test]
fn cmatch_scans_scalar_character_strings() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nCALLNAME:0 = \"same\"\nCALLNAME:1 = \"same\"\nPRINTVL CMATCH(CALLNAME, \"same\")\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected scalar CMATCH output");
    };
    assert_eq!(output_text(&ops), "2");
}

#[test]
fn reference_and_character_varset_share_the_expression_scheduler() {
    let mut vm = vm(
        "#DIM A, 2\n@SYSTEM_TITLE\n#DIM REF R, 0\nADDVOIDCHARA\nADDVOIDCHARA\nCVARSET CFLAG, SLOW(0), SLOW(7), SLOW(0), SLOW(2)\nREFBYNAME R, SLOWSTR(\"A\")\nR:1 = 9\nPRINTVL CFLAG:0:0\nPRINTVL CFLAG:1:0\nPRINTVL A:1\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF V\n@SLOWSTR(ARGS:0)\n#FUNCTIONS\n#DIM I\nFOR I, 0, 4\nNEXT\nRETURNF ARGS:0\n",
    );
    let mut output = Vec::new();
    for _ in 0..900 {
        match vm.run(1) {
            VmEvent::Yield => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore scheduled commands");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["7", "7", "9"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("scheduled command sequence did not halt");
}

#[test]
fn validates_character_slot_bounds_for_reads_and_writes() {
    let mut boundary =
        vm("@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nBASE:1:0 = 7\nPRINTVL BASE:1:0\nRETURN\n");
    assert_eq!(
        boundary.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["7"])
        }
    );

    for source in [
        "@SYSTEM_TITLE\nADDVOIDCHARA\nBASE:1:0 = 7\nRETURN\n",
        "@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL BASE:1:0\nRETURN\n",
    ] {
        let mut runtime = vm(source);
        assert!(matches!(
            runtime.run(100),
            VmEvent::Fault {
                fault: RuntimeFault { code, .. }
            } if code == "E_INDEX_RANGE"
        ));
    }
}
