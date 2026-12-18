use super::*;

#[test]
fn function_enumeration_uses_callable_registry() {
    let mut vm = vm_with_runtime_flags(
        "#DIMS NAMES, 8\n\
         @SYSTEM_TITLE\n\
         PRINTVL ENUMFUNCBEGINSWITH(\"dup\", NAMES)\n\
         PRINTSL NAMES:0\n\
         PRINTVL ENUMFUNCBEGINSWITH(\"event\", NAMES)\n\
         PRINTSL NAMES:0\n\
         RETURN\n\
         @DUP\n\
         RETURN\n\
         @DUP\n\
         RETURN\n\
         @EVENTFIRST\n\
         RETURN\n",
        &[("IgnoreCase", 0), ("CompatiCallEvent", 1)],
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "DUP", "1", "EVENTFIRST"]),
        }
    );
}

#[test]
fn macro_enumeration_preserves_source_spelling() {
    let mut vm = Vm::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![
                ProgramSource {
                    path: "ERH/MACRO.ERH".into(),
                    text: "#DEFINE MiXeD 1\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "ERB/TEST.ERB".into(),
                    text: "#DIMS NAMES, 4\n\
                             @SYSTEM_TITLE\n\
                             PRINTVL ENUMMACROBEGINSWITH(\"mixed\", NAMES)\n\
                             PRINTSL NAMES:0\n\
                             PRINTVL ISDEFINED(\"MiXeD\")\n\
                             PRINTVL ISDEFINED(\"mixed\")\n\
                             RETURN\n"
                        .into(),
                    layer: 0,
                },
            ],
            ..ProgramBundle::default()
        })
        .expect("compile macro enumeration fixture"),
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "MiXeD", "1", "1"]),
        }
    );
}

#[test]
fn enumeration_uppercase_does_not_expand_sharp_s() {
    let mut vm = vm("#DIMS NAMES, 8\n\
         @SYSTEM_TITLE\n\
         PRINTVL ENUMFUNCWITH(\"straße\", NAMES)\n\
         PRINTSL NAMES:0\n\
         PRINTVL ENUMFUNCWITH(\"STRASSE\", NAMES)\n\
         PRINTSL NAMES:0\n\
         RETURN\n\
         @Straße\n\
         RETURN\n\
         @STRASSE\n\
         RETURN\n");
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "Straße", "1", "STRASSE"]),
        }
    );
}

#[test]
fn variable_enumeration_ignores_project_case_flag() {
    let mut vm = vm_with_runtime_flags(
        "#DIM MiVar\n#DIMS NAMES, 4\n\
         @SYSTEM_TITLE\n\
         PRINTVL ENUMVARBEGINSWITH(\"mIv\", NAMES)\n\
         PRINTSL NAMES:0\n\
         RETURN\n",
        &[("IgnoreCase", 0)],
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "MiVar"]),
        }
    );
}
