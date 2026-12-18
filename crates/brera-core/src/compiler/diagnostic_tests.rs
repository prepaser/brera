use super::*;

#[test]
fn deferred_assignment_macros_share_the_expanded_source_limit() {
    let text = "@SYSTEM_TITLE\nRESULT = VALUE\nRETURN\n";
    let mut compiler = Compiler::new(CompatibilityProfile::EmuEe);
    compiler.expanded_source_bytes = crate::MAX_COMPILE_SOURCE_BYTES - text.len() as u64 - 1;
    let program = compiler
        .compile(vec![
            ProgramSource {
                path: "ERB/DEFS.ERH".into(),
                text: "#DEFINE VALUE 1234567890\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: text.into(),
                layer: 0,
            },
        ])
        .unwrap();
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "SYSTEM_TITLE"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_SOURCE_SIZE")
    }));
}

#[test]
fn verifier_isolation_preserves_first_owner_and_unowned_diagnostics() {
    let mut program = Compiler::new(CompatibilityProfile::EmuEe)
        .compile(vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@FIRST\nRETURN\n@SECOND\nRETURN\n@DISABLED\nRETURN\n"
                .into(),
            layer: 0,
        }])
        .unwrap();
    let first = program.function_id("FIRST").unwrap() as usize;
    let second = program.function_id("SECOND").unwrap() as usize;
    let disabled = program.function_id("DISABLED").unwrap() as usize;
    let shared = Span::line(0, 100, 4);
    let header = program.functions[first].span;
    let disabled_span = Span::line(0, 200, 4);
    let missing = Span::line(0, 300, 4);
    program.code[program.functions[first].entry as usize] = Instruction::Return {
        values: Arc::from([]),
        function_value: false,
        span: shared,
    };
    program.functions[second].span = shared;
    program.functions[disabled].callable = false;
    program.functions[disabled].span = disabled_span;
    let diagnostics = [shared, header, shared, disabled_span, missing]
        .into_iter()
        .enumerate()
        .map(|(index, span)| Diagnostic::error("E_TEST", index.to_string(), span))
        .collect::<Vec<_>>();
    let fatal = isolate_verifier_errors(&mut program, diagnostics.clone(), &HashMap::new());

    assert_eq!(fatal, diagnostics[3..]);
    assert!(!program.functions[first].callable);
    assert!(program.functions[second].callable);
    assert_eq!(program.skipped_functions.len(), 1);
    assert_eq!(program.skipped_functions[0].diagnostics, diagnostics[..3]);
}
