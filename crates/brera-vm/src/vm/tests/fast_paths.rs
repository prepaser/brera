use super::*;

use brera_core::{BinaryOp, Instruction};

fn run_output(source: &str) -> String {
    run_output_from_vm(&mut vm(source))
}

fn run_output_from_vm(vm: &mut Vm) -> String {
    let mut output = String::new();
    for _ in 0..100 {
        match vm.run(10_000) {
            VmEvent::OutputBatch { ops } => output.push_str(&output_text(&ops)),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => return output,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("fixture did not halt");
}

fn fault_code(source: &str) -> String {
    let mut vm = vm(source);
    for _ in 0..10 {
        match vm.run(100) {
            VmEvent::Fault { fault } => return fault.code,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("fixture did not fault");
}

#[test]
fn indexed_benchmark_instruction_is_eligible_for_the_integer_fast_path() {
    let runtime = vm(
        "#DIM A, 256\n#DIM I\n@SYSTEM_TITLE\nFOR I, 0, 100000\nA:(I % 256) += I\nNEXT\nRETURN\n",
    );
    let add = runtime
        .program
        .code
        .iter()
        .find_map(|instruction| match instruction {
            Instruction::Update(value) if value.operation == BinaryOp::Add => Some(value),
            _ => None,
        })
        .expect("indexed benchmark ADD instruction");
    assert!(!add.target.indices.is_empty());
    assert!(runtime.simple_integer_target_supported_for_tests(&add.target, &add.value));
}

#[test]
fn compact_builtin_site_cache_preserves_ids_across_snapshot_restore() {
    assert_eq!(std::mem::size_of::<Option<std::num::NonZeroU16>>(), 2);
    let runtime = vm("@SYSTEM_TITLE\nPRINTVL TOINT(\"3\")\nPRINTVL ABS(-4)\nRETURN\n");
    let sites = runtime
        .program
        .builtin_sites
        .iter()
        .map(|&(pc, builtin)| {
            (
                pc as usize,
                u32::from(
                    runtime.instruction_builtins[pc as usize]
                        .expect("builtin cache site")
                        .get()
                        - 1,
                ),
                builtin,
            )
        })
        .collect::<Vec<_>>();
    assert!(!sites.is_empty());
    assert!(sites.first().unwrap().0 <= sites.last().unwrap().0);
    assert!(sites.iter().all(|(_, cached, builtin)| cached == builtin));

    let restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert_eq!(restored.instruction_builtins, runtime.instruction_builtins);
}

#[test]
fn compact_builtin_site_cache_ignores_unrepresentable_ids() {
    let mut program = vm("@SYSTEM_TITLE\nRETURN\n").program;
    std::sync::Arc::make_mut(&mut program)
        .builtin_sites
        .push((0, u32::MAX));
    let runtime = Vm::new(program);
    assert_eq!(runtime.instruction_builtins[0], None);
}

#[test]
fn positional_calls_preserve_the_owners_argument_storage() {
    let output = run_output(
        "@SYSTEM_TITLE\nCALL INC, 7\nCALL INC\nPRINTVL X\nRETURN\n@INC, ARG:0 = 7\nX += ARG:0\nRETURN\n",
    );
    assert_eq!(output, "14");
}

#[test]
fn simple_integer_indexed_updates_match_the_expression_machine() {
    let fast = "#DIM A, 8\n#DIM I\n@SYSTEM_TITLE\nFOR I, 0, 4\nA:(I % 8) += I\nNEXT\nPRINTVL A:0\nPRINTVL A:1\nPRINTVL A:2\nPRINTVL A:3\nPRINTVL A:4\nRETURN\n";
    let slow = "#DIM A, 8\n#DIM I\n@SYSTEM_TITLE\nFOR I, 0, 4\nA:(TOINT(TOSTR(I)) % 8) += TOINT(TOSTR(I))\nNEXT\nPRINTVL A:0\nPRINTVL A:1\nPRINTVL A:2\nPRINTVL A:3\nPRINTVL A:4\nRETURN\n";
    assert_eq!(run_output(fast), run_output(slow));
}

#[test]
fn explicit_character_updates_match_the_expression_machine() {
    let fast = "#DIM CHARADATA C, 2\n#DIM I\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nC:0:1 = 9223372036854775807\nI = 1\nC:0:1 += I\nC:1:0 += 7\nPRINTVL C:0:1\nPRINTVL C:1:0\nRETURN\n";
    let slow = "#DIM CHARADATA C, 2\n#DIM I\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nC:0:1 = 9223372036854775807\nI = 1\nC:0:1 += TOINT(TOSTR(I))\nC:1:0 += TOINT(TOSTR(7))\nPRINTVL C:0:1\nPRINTVL C:1:0\nRETURN\n";
    assert_eq!(run_output(fast), "-9223372036854775808\n7");
    assert_eq!(run_output(fast), run_output(slow));

    for index in ["-1:0", "1:0", "0:-1", "0:2"] {
        let fast =
            format!("#DIM CHARADATA C, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nC:{index} += 1\nRETURN\n");
        let slow = format!(
            "#DIM CHARADATA C, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nC:{index} += TOINT(TOSTR(1))\nRETURN\n"
        );
        assert_eq!(fault_code(&fast), "E_INDEX_RANGE");
        assert_eq!(fault_code(&fast), fault_code(&slow));
    }
}

#[test]
fn character_add_with_variable_indices_matches_the_expression_machine() {
    let body = "#DIM CHARADATA C, 2\n#DIM I\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nC:0:1 = 9223372036854775807\nFOR TARGET, 0, 2\nFOR I, 0, 2\nC:TARGET:I += VALUE\nNEXT\nNEXT\nTARGET = 1\nC:1 += VALUE\nPRINTVL C:0:0\nPRINTVL C:0:1\nPRINTVL C:1:0\nPRINTVL C:1:1\nRETURN\n";
    let fast = body.replace("VALUE", "1");
    let slow = body.replace("VALUE", "TOINT(TOSTR(1))");
    assert_eq!(run_output(&fast), "1\n-9223372036854775808\n1\n2");
    assert_eq!(run_output(&fast), run_output(&slow));

    let unbound =
        "#DIM CHARADATA C, 2\n#DIM REF R\n@SYSTEM_TITLE\nADDVOIDCHARA\nC:R:0 += 1\nRETURN\n";
    assert_eq!(fault_code(unbound), "E_REF_UNBOUND");

    for (character, index) in [(-1, 0), (1, 0), (0, -1), (0, 2)] {
        let body = format!(
            "#DIM CHARADATA C, 2\n#DIM I\n@SYSTEM_TITLE\nADDVOIDCHARA\nI = {character}\nC:I:{index} += VALUE\nRETURN\n"
        );
        assert_eq!(
            fault_code(&body.replace("VALUE", "1")),
            fault_code(&body.replace("VALUE", "TOINT(TOSTR(1))"))
        );
    }
}

#[test]
fn character_add_with_computed_index_evaluates_side_effects_once() {
    let source = "#DIM CHARADATA C, 2\n#DIM N\n@SYSTEM_TITLE\nADDVOIDCHARA\nC:0:GETINDEX() += 1\nPRINTVL N\nPRINTVL C:0:1\nRETURN\n@GETINDEX()\n#FUNCTION\nN += 1\nRETURNF 1\n";
    assert_eq!(run_output(source), "1\n1");
}

#[test]
fn call_arguments_after_a_function_see_its_writes() {
    let source = "#DIM XVAL\n@SYSTEM_TITLE\nXVAL = 1\nCALL REPORT, XVAL, BUMP(), XVAL\nRETURN\n@REPORT(ARG:0, ARG:1, ARG:2)\nPRINTVL ARG:0\nPRINTVL ARG:1\nPRINTVL ARG:2\nRETURN\n@BUMP()\n#FUNCTION\nXVAL += 1\nRETURNF 7\n";
    assert_eq!(run_output(source), "1\n7\n2");
}

#[test]
fn indexed_loop_tests_match_the_expression_machine() {
    let fast = "#DIM A, 4\n#DIM I\n#DIM TOTAL\n@SYSTEM_TITLE\nI = 1\nFOR A:I, 0, 4\nTOTAL += A:I\nNEXT\nFOR A:2, 5, 0, -2\nTOTAL += A:2\nNEXT\nPRINTVL TOTAL\nPRINTVL A:1\nPRINTVL A:2\nRETURN\n";
    let slow = fast
        .replace("FOR A:I,", "FOR A:TOINT(TOSTR(I)),")
        .replace("FOR A:2,", "FOR A:TOINT(\"2\"),");
    assert_eq!(run_output(fast), "15\n4\n-1");
    assert_eq!(run_output(fast), run_output(&slow));

    let fast = "#DIM A, 2\n#DIM I\n@SYSTEM_TITLE\nFOR A:I, 0, 4\nI = 2\nNEXT\nRETURN\n";
    let slow = fast.replace("FOR A:I,", "FOR A:TOINT(TOSTR(I)),");
    assert_eq!(fault_code(fast), fault_code(&slow));
}

#[test]
fn integer_branches_preserve_short_circuit_and_argument_order() {
    let source = "#DIM V, 2\n@SYSTEM_TITLE\nV:0 = 2\nIF V:0 || V:9\nV:1 = MAX(V:0, BUMP(), V:0)\nENDIF\nSIF V:1 == 0 && BUMP()\nPRINTL unexpected\nPRINTVL V:0\nPRINTVL V:1\nRETURN\n@BUMP()\n#FUNCTION\nV:0 += 1\nRETURNF 1\n";
    assert_eq!(run_output(source), "3\n3");
    assert_eq!(
        fault_code(&source.replace("V:0 ||", "V:0 &&")),
        "E_INDEX_RANGE"
    );
}

#[test]
fn character_integer_reads_follow_the_expression_machine() {
    let source = "#DIM CHARADATA C, 2\n#DIM I\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nC:0:1 = 7\nC:1:1 = 11\nFOR TARGET, 0, 2\nI = 1\nPRINTVL C:TARGET:I + 5\nPRINTVL C:I\nX = C:TARGET:I + C:I + 5\nPRINTVL X\nNEXT\nRETURN\n";
    let slow = source.replace("C:TARGET:I", "TOINT(TOSTR(C:TARGET:I))");
    assert_eq!(run_output(source), "12\n7\n19\n16\n11\n27");
    assert_eq!(run_output(source), run_output(&slow));

    for index in ["-1", "1"] {
        let fast = format!(
            "#DIM CHARADATA C, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL C:{index}:1 + 5\nRETURN\n"
        );
        let slow = fast.replace(
            &format!("C:{index}:1 + 5"),
            &format!("TOINT(TOSTR(C:{index}:1)) + 5"),
        );
        assert_eq!(fault_code(&fast), fault_code(&slow));
    }
}

#[test]
fn simple_integer_indexed_assignments_match_the_expression_machine() {
    let fast = "#DIM A, 8\n#DIM I\n@SYSTEM_TITLE\nFOR I, 0, 4\nA:(I % 8) = I + 1\nNEXT\nPRINTVL A:0\nPRINTVL A:1\nPRINTVL A:2\nPRINTVL A:3\nPRINTVL A:4\nRETURN\n";
    let slow = "#DIM A, 8\n#DIM I\n@SYSTEM_TITLE\nFOR I, 0, 4\nA:(TOINT(TOSTR(I)) % 8) = TOINT(TOSTR(I)) + 1\nNEXT\nPRINTVL A:0\nPRINTVL A:1\nPRINTVL A:2\nPRINTVL A:3\nPRINTVL A:4\nRETURN\n";
    assert_eq!(run_output(fast), run_output(slow));
}

#[test]
fn simple_integer_scalar_assignments_match_the_expression_machine() {
    let fast = "#DIM X\n@SYSTEM_TITLE\nX = 1\nX = X + 2\nX += 3\nPRINTVL X\nRETURN\n";
    let slow = "#DIM X\n@SYSTEM_TITLE\nX = 1\nX = TOINT(TOSTR(X + 2))\nX += TOINT(TOSTR(3))\nPRINTVL X\nRETURN\n";
    assert_eq!(run_output(fast), run_output(slow));
}

#[test]
fn integer_fast_load_uses_dense_storage() {
    let mut runtime = vm("#DIM X\n@SYSTEM_TITLE\nPRINTVL X + 1\nRETURN\n");
    let variable = runtime.variable_ids["X"] as usize;
    runtime.data.dense_variables[variable] = Some(vec![Value::Int(8)]);
    assert_eq!(run_output_from_vm(&mut runtime), "9");
}

#[test]
fn implicit_array_index_zero_keeps_integer_fast_dispatch() {
    let fast = "#DIM A, 8\n@SYSTEM_TITLE\nA = 1\nA += 2\nB = A + 1\nPRINTVL B\nRETURN\n";
    let slow = "#DIM A, 8\n@SYSTEM_TITLE\nA:0 = TOINT(TOSTR(1))\nA:0 += TOINT(TOSTR(2))\nB = TOINT(TOSTR(A:0)) + 1\nPRINTVL B\nRETURN\n";
    assert_eq!(run_output(fast), run_output(slow));
}

#[test]
fn indexed_arguments_observe_intervening_calls() {
    let output = run_output(
        "#DIM DATASET, 4\n@SYSTEM_TITLE\nDATASET:1 = 3\nPRINTVL PACKVALUES(DATASET:1, CHANGEVALUE(), DATASET:1)\nRETURN\n@CHANGEVALUE()\n#FUNCTION\nDATASET:1 = 7\nRETURNF 5\n@PACKVALUES(ARG, ARG:1, ARG:2)\n#FUNCTION\nRETURNF ARG * 100 + ARG:1 * 10 + ARG:2\n",
    );
    assert_eq!(output, "357");
}

#[test]
fn simple_integer_indexed_faults_match_the_expression_machine() {
    let fast = "#DIM A, 2\n@SYSTEM_TITLE\nA:(1 / 0) = 1\nRETURN\n";
    let slow = "#DIM A, 2\n@SYSTEM_TITLE\nA:(TOINT(TOSTR(1)) / 0) = 1\nRETURN\n";
    assert_eq!(fault_code(fast), fault_code(slow));
}

#[test]
fn indexed_update_checks_its_target_read_before_value() {
    let index_fault = "#DIM A, 2\n#DIM REF R\n@SYSTEM_TITLE\nA:(1 / 0) += R\nRETURN\n";
    assert_eq!(fault_code(index_fault), "E_DIV_ZERO");

    let value_fault = "#DIM A, 2\n#DIM REF R\n@SYSTEM_TITLE\nA:0 += R\nRETURN\n";
    assert_eq!(fault_code(value_fault), "E_REF_UNBOUND");

    let constant_target = "#DIM CONST A, 2 = 0, 0\n#DIM REF R\n@SYSTEM_TITLE\nA:0 += R\nRETURN\n";
    assert_eq!(fault_code(constant_target), "E_REF_UNBOUND");
}

#[test]
fn indexed_update_checks_the_first_read_before_a_failing_rhs() {
    let fast = "#DIM A, 2\n#DIM IDX\n#DIM Z\n@SYSTEM_TITLE\nIDX = 2\nA:IDX += 1 / Z\nRETURN\n";
    let slow = "#DIM A, 2\n#DIM IDX\n#DIM Z\n@SYSTEM_TITLE\nIDX = 2\nA:IDX += 1 / TOINT(TOSTR(Z))\nRETURN\n";
    let valid = "#DIM A, 2\n#DIM IDX\n#DIM Z\n@SYSTEM_TITLE\nIDX = 1\nA:IDX += 1 / Z\nRETURN\n";
    assert_eq!(fault_code(fast), "E_INDEX_RANGE");
    assert_eq!(fault_code(slow), "E_INDEX_RANGE");
    assert_eq!(fault_code(valid), "E_DIV_ZERO");
}

#[test]
fn character_transfers_preserve_overlap_budget_and_first_fault() {
    let source = r"#DIM CHARADATA CELLS, 9
@SYSTEM_TITLE
ADDVOIDCHARA
CELLS:0:0 = 7
FOR LOCAL:1, 0, 8
    CELLS:LOCAL:(1 + LOCAL:1) = CELLS:LOCAL:(LOCAL:1)
NEXT
FOR LOCAL:1, 7, 1, -2
    CELLS:0:(LOCAL:1) = 0
NEXT
FOR LOCAL:1, 8, 0, -1
    CELLS:0:(LOCAL:1) += CELLS:0:(LOCAL:1)
NEXT
FOR LOCAL:1, 0, 8
    CELLS:0:(LOCAL:1) -= CELLS:0:(LOCAL:1 + 1)
NEXT
FOR LOCAL:1, 0, 9
    CELLS:0:(LOCAL:1) += 2
NEXT
FOR LOCAL:1, 6, 11
    CELLS:0:(LOCAL:1) -= CELLS:0:(LOCAL:1)
NEXT
RETURN
";
    for budget in [7, 32, 500] {
        let mut fast = vm(source);
        let mut slow = vm(source);
        assert_eq!(fast.metadata.row_transfers.len(), 6);
        std::sync::Arc::get_mut(&mut slow.metadata)
            .unwrap()
            .row_transfers
            .clear();
        let mut faulted = false;
        for _ in 0..100 {
            let event = fast.run(budget);
            assert_eq!(event, slow.run(budget));
            assert_eq!(
                rmp_serde::to_vec_named(&fast.snapshot_view()).unwrap(),
                rmp_serde::to_vec_named(&slow.snapshot_view()).unwrap()
            );
            if matches!(event, VmEvent::Fault { .. }) {
                faulted = true;
                break;
            }
        }
        assert!(faulted);
    }
}
