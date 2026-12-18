use crate::{CompatibilityProfile, ProgramBundle, ProgramSource, compile_bundle};

fn compile(text: &str) -> crate::Program {
    compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/DISPATCH.ERB".into(),
            text: text.into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile dispatch fixture")
}

fn event_functions(program: &crate::Program) -> Vec<&crate::Function> {
    program
        .functions
        .iter()
        .filter(|function| function.event)
        .collect()
}

#[test]
fn skipped_only_event_group_is_absent_without_fallback_members() {
    let program = compile(
        "@SYSTEM_TITLE\nBEGIN FIRST\nCALLEVENT EVENTFIRST\nRETURN\n@EVENTFIRST\nPRINTL representative\nRETURN\n@EVENTFIRST\n#ONLY\nPRINTSL ESCAPE(1)\nRETURN\n@EVENTFIRST\nPRINTL fallback\nRETURN\n",
    );
    let events = event_functions(&program);
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(|function| !function.callable));
    assert!(
        events
            .iter()
            .all(|function| program.dispatch_chains[function.id as usize].is_empty())
    );
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "EVENTFIRST"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_BUILTIN_TYPE")
    }));
    let event = events[0].id;
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::Begin { function, .. } if *function == event
    )));
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::CallEvent { function, .. } if *function == event
    )));
    assert!(crate::verify_program(&program).is_empty());
}

#[test]
fn valid_event_owner_keeps_nonrepresentative_empty_slots() {
    let program = compile(
        "@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nPRINTL representative\nRETURN\n@EVENTFIRST\n#ONLY\nPRINTL only\nRETURN\n@EVENTFIRST\nPRINTL unused\nRETURN\n",
    );
    let events = event_functions(&program);
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(|function| function.callable));
    assert_eq!(
        events
            .iter()
            .filter(|function| !program.dispatch_chains[function.id as usize].is_empty())
            .count(),
        1
    );
    assert!(crate::verify_program(&program).is_empty());
}

#[test]
fn callable_event_group_requires_a_dispatch_owner() {
    let mut program = compile("@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nRETURN\n");
    let event = program.function_id("EVENTFIRST").unwrap();
    program.dispatch_chains[event as usize].clear();
    assert!(
        crate::verify_program(&program)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_DISPATCH_CHAIN")
    );
}

#[test]
fn inrange_minimum_requires_an_integer() {
    let program = compile(
        "#DIM VALUES, 2\n@SYSTEM_TITLE\nPRINTVL INRANGEARRAY(VALUES, \"foo\", 10)\nPRINTVL INRANGECARRAY(CFLAG:0, \"foo\", 10)\nRETURN\n",
    );
    let diagnostics = program
        .skipped_functions
        .iter()
        .flat_map(|function| function.diagnostics.iter())
        .filter(|diagnostic| diagnostic.code == "E_ARRAY_COUNT_TYPE")
        .count();
    assert_eq!(diagnostics, 2);
}

#[test]
fn inrange_integer_minimum_is_valid() {
    let program = compile(
        "#DIM VALUES, 2\n@SYSTEM_TITLE\nPRINTVL INRANGEARRAY(VALUES, 0, 10)\nPRINTVL INRANGECARRAY(CFLAG:0, 0, 10)\nRETURN\n",
    );
    assert!(program.skipped_functions.is_empty());
}
