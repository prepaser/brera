use super::*;

#[test]
fn moved_input_does_not_map_to_an_unrelated_equal_span() {
    let mut runtime = vm("@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n");
    let generation = run_to_input(&mut runtime);
    let candidate = vm("@SYSTEM_TITLE\nPRINT\nINPUT\nPRINTL new\nRETURN\n").program;
    runtime.hot_reload(candidate).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["new"])
        }
    );
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
}

#[test]
fn moved_call_does_not_repeat_after_an_equal_span_collision() {
    for inserted in ["PRINTL", "CALL G"] {
        let current = "@SYSTEM_TITLE\nCALL F\nPRINTL done\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
        let candidate = format!(
            "@SYSTEM_TITLE\n{inserted}\nCALL F\nPRINTL done\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n"
        );
        let mut runtime = vm(current);
        let generation = run_to_input(&mut runtime);
        runtime.hot_reload(vm(&candidate).program).unwrap();
        runtime.resume_input(generation, Value::Int(0)).unwrap();
        assert_eq!(
            runtime.run(100),
            VmEvent::OutputBatch {
                ops: text_lines(&["done"])
            }
        );
        assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
    }
}

#[test]
fn moved_call_context_distinguishes_arraycopy_operands() {
    let current = "#DIM A,1 = 3\n#DIM B,1\n#DIM C,1 = 8\n#DIM D,1\n@SYSTEM_TITLE\nCALL F\nARRAYCOPY \"A\", \"B\"\nPRINTL one\nPRINTL two\nPRINTL three\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
    let candidate = "#DIM A,1 = 3\n#DIM B,1\n#DIM C,1 = 8\n#DIM D,1\n@SYSTEM_TITLE\nCALL G\nCALL F\nARRAYCOPY \"C\", \"D\"\nPRINTL one\nPRINTL two\nPRINTL three\nCALL F\nARRAYCOPY \"A\", \"B\"\nPRINTL one\nPRINTL two\nPRINTL three\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    runtime.hot_reload(vm(candidate).program).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["one", "two", "three"])
        }
    );
    assert_eq!(runtime.evaluate_expression("B:0").unwrap(), Value::Int(3));
    assert_eq!(runtime.evaluate_expression("D:0").unwrap(), Value::Int(0));
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
}

#[test]
fn incompatible_unknown_context_is_not_treated_as_a_strong_match() {
    let current = "#DIM A,3 = 1,2,3\n#DIM C,3 = 8,9,10\n@SYSTEM_TITLE\nCALL F\nARRAYREMOVE A,0,1\nPRINTL one\nPRINTL two\nPRINTL three\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
    let candidate = "#DIM A,3 = 1,2,3\n#DIM C,3 = 8,9,10\n@SYSTEM_TITLE\nCALL G\nCALL F\nARRAYREMOVE C,0,1\nPRINTL one\nPRINTL two\nPRINTL three\nCALL F\nARRAYREMOVE A,0,1\nPRINTL one\nPRINTL two\nCLEARLINE 1\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    assert!(matches!(
        runtime.hot_reload(vm(candidate).program),
        Err(HotReloadError::ProgramCounter { kind: "return", .. })
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["one", "two", "three"])
        }
    );
    assert_eq!(runtime.evaluate_expression("A:0").unwrap(), Value::Int(2));
    assert_eq!(runtime.evaluate_expression("C:0").unwrap(), Value::Int(8));
}

#[test]
fn replaced_callee_is_not_mistaken_for_the_active_call() {
    let current = "@SYSTEM_TITLE\nCALL F\nPRINTL done\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
    let candidate = "@SYSTEM_TITLE\nCALL G\nPRINTL done\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    assert!(matches!(
        runtime.hot_reload(vm(candidate).program),
        Err(HotReloadError::ProgramCounter { kind: "return", .. })
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["done"])
        }
    );
}

#[test]
fn ambiguous_argument_edit_and_moved_call_is_rejected() {
    let current = "@SYSTEM_TITLE\nCALL F,1\nPRINTL done\nRETURN\n@F(ARG)\nINPUT\nRETURN\n";
    let candidate =
        "@SYSTEM_TITLE\nCALL F,2\nCALL F,1\nPRINTL done\nRETURN\n@F(ARG)\nINPUT\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    assert!(matches!(
        runtime.hot_reload(vm(candidate).program),
        Err(HotReloadError::ProgramCounter { kind: "return", .. })
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["done"])
        }
    );
}

#[test]
fn editing_only_the_active_call_arguments_keeps_its_bound_values() {
    let current =
        "@SYSTEM_TITLE\nCALL F,1\nPRINTL old\nRETURN\n@F(ARG)\nINPUT\nPRINTVL ARG\nRETURN\n";
    let candidate =
        "@SYSTEM_TITLE\nCALL F,2\nPRINTL new\nRETURN\n@F(ARG)\nINPUT\nPRINTVL ARG\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    runtime.hot_reload(vm(candidate).program).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "new"])
        }
    );
}

#[test]
fn moved_call_with_changed_context_does_not_fall_back_to_an_edited_call() {
    let current = "@SYSTEM_TITLE\nCALL F,1\nPRINTL done\nRETURN\n@F(ARG)\nINPUT\nRETURN\n";
    let candidate = "@SYSTEM_TITLE\nCALL F,2\nPRINTL inserted\nCALL F,1\nCLEARLINE 1\nRETURN\n@F(ARG)\nINPUT\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    assert!(matches!(
        runtime.hot_reload(vm(candidate).program),
        Err(HotReloadError::ProgramCounter { kind: "return", .. })
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["done"])
        }
    );
}

#[test]
fn complex_argument_with_changed_context_is_not_guessed() {
    let current = "#DIM X\n#DIM Y\n@SYSTEM_TITLE\nCALL F, GETVAR(\"X\")\nPRINTL done\nRETURN\n@F(ARG)\nINPUT\nRETURN\n";
    let candidate = "#DIM X\n#DIM Y\n@SYSTEM_TITLE\nCALL F, GETVAR(\"Y\")\nPRINTL inserted\nCALL F, GETVAR(\"X\")\nCLEARLINE 1\nRETURN\n@F(ARG)\nINPUT\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    assert!(matches!(
        runtime.hot_reload(vm(candidate).program),
        Err(HotReloadError::ProgramCounter { kind: "return", .. })
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["done"])
        }
    );
}

#[test]
fn repeated_identical_call_context_is_rejected_when_its_location_is_ambiguous() {
    let current = "@SYSTEM_TITLE\nCALL F\nPRINTL one\nPRINTL two\nPRINTL three\nPRINTL four\nPRINTL final\nRETURN\n@F\nINPUT\nRETURN\n";
    let candidate = "@SYSTEM_TITLE\nCALL F\nPRINTL aaa\nPRINTL bbb\nPRINTL ccc\nPRINTL ddd\nCALL F\nPRINTL one\nPRINTL two\nPRINTL three\nPRINTL four\nPRINTL final\nRETURN\n@F\nINPUT\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    assert!(matches!(
        runtime.hot_reload(vm(candidate).program),
        Err(HotReloadError::ProgramCounter { kind: "return", .. })
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["one", "two", "three", "four", "final"])
        }
    );
}

#[test]
fn unchanged_input_context_survives_an_edit_in_a_repeated_later_block() {
    let current = "@SYSTEM_TITLE\nINPUT\nPRINTL same\nPRINTL same\nPRINTL same\nPRINTL same\nINPUT\nPRINTL same\nPRINTL same\nPRINTL same\nPRINTL same\nRETURN\n";
    let candidate = "@SYSTEM_TITLE\nINPUT\nPRINTL same\nPRINTL same\nPRINTL same\nPRINTL same\nINPUT\nPRINTL same\nPRINTL same\nPRINTL diff\nPRINTL same\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    runtime.hot_reload(vm(candidate).program).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["same", "same", "same", "same"])
        }
    );
    assert!(matches!(runtime.run(100), VmEvent::NeedInput { .. }));
}

#[test]
fn pending_input_keeps_its_state_when_its_arguments_are_edited() {
    let mut runtime = vm("@SYSTEM_TITLE\nTINPUT 100,0\nPRINTL old\nRETURN\n");
    let generation = run_to_input(&mut runtime);
    let candidate = vm("@SYSTEM_TITLE\nTINPUT 200,0\nPRINTL new\nRETURN\n").program;
    runtime.hot_reload(candidate).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["new"])
        }
    );
}

#[test]
fn moved_timed_wait_does_not_resume_at_an_unrelated_equal_span() {
    let mut runtime = vm("@SYSTEM_TITLE\nTWAIT 10,0\nPRINTL old\nRETURN\n");
    let generation = run_to_input(&mut runtime);
    let candidate = vm("@SYSTEM_TITLE\nPRINTL abc\nTWAIT 10,0\nPRINTL new\nRETURN\n").program;
    runtime.hot_reload(candidate).unwrap();
    runtime.resume_timeout(generation).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["new"])
        }
    );
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
}

#[test]
fn formed_call_targets_are_compared_by_value_across_string_pools() {
    for (formed, target) in [("F", "F"), ("F{ARG}", "F0")] {
        let current = format!(
            "@SYSTEM_TITLE\nCALLFORM {formed}\nPRINTL old\nRETURN\n@{target}\nINPUT\nRETURN\n"
        );
        let candidate = format!(
            "@SYSTEM_TITLE\nPRINTL hello\nCALLFORM {formed}\nPRINTL new\nRETURN\n@{target}\nINPUT\nRETURN\n"
        );
        let mut runtime = vm(&current);
        let generation = run_to_input(&mut runtime);
        assert_eq!(
            runtime
                .inspect_frames()
                .first()
                .map(|frame| frame.0.as_str()),
            Some(target)
        );
        runtime.hot_reload(vm(&candidate).program).unwrap();
        runtime.resume_input(generation, Value::Int(0)).unwrap();
        assert_eq!(
            runtime.run(100),
            VmEvent::OutputBatch {
                ops: text_lines(&["new"])
            }
        );
    }
}

#[test]
fn changed_formed_call_target_is_not_mistaken_for_the_original() {
    let current = "@SYSTEM_TITLE\nCALLFORM F\nPRINTL done\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
    let candidate =
        "@SYSTEM_TITLE\nCALLFORM G\nPRINTL done\nRETURN\n@F\nINPUT\nRETURN\n@G\nRETURN\n";
    let mut runtime = vm(current);
    let generation = run_to_input(&mut runtime);
    assert!(matches!(
        runtime.hot_reload(vm(candidate).program),
        Err(HotReloadError::ProgramCounter { kind: "return", .. })
    ));
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        runtime.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["done"])
        }
    );
}

#[test]
fn formed_call_case_changes_follow_the_function_lookup_policy() {
    let current = "@SYSTEM_TITLE\nCALLFORM F\nPRINTL done\nRETURN\n@F\nINPUT\nRETURN\n";
    let candidate = "@SYSTEM_TITLE\nCALLFORM f\nPRINTL done\nRETURN\n@F\nINPUT\nRETURN\n";
    for (ignore_case, accepted) in [(1, true), (0, false)] {
        let mut runtime = vm_with_runtime_flags(current, &[("IgnoreCase", ignore_case)]);
        let generation = run_to_input(&mut runtime);
        let changed = vm_with_runtime_flags(candidate, &[("IgnoreCase", ignore_case)]).program;
        assert_eq!(runtime.hot_reload(changed).is_ok(), accepted);
        runtime.resume_input(generation, Value::Int(0)).unwrap();
        assert_eq!(
            runtime.run(100),
            VmEvent::OutputBatch {
                ops: text_lines(&["done"])
            }
        );
    }
}
