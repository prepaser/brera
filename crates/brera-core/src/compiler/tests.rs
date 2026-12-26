use crate::{
    CompatibilityProfile, CompileSession, CompileSourceDescriptor, CompileSourceProvider,
    ProgramBundle, ProgramSource, ValueType, compile_bundle,
};

#[test]
fn compile_approximation_index_preserves_order_and_counts() {
    let mut compiler = super::Compiler::new(CompatibilityProfile::default());
    let first = crate::Span::line(0, 1, 5);
    let second = crate::Span::line(0, 2, 5);
    for (builtin, reason, span) in [
        ("A", "first", first),
        ("B", "second", first),
        ("A", "first", second),
        ("A", "first", first),
        ("B", "second", first),
    ] {
        compiler.record_compile_approximation(builtin, reason, span);
    }
    let events = compiler.compile_approximations;
    assert_eq!(events.len(), 3);
    assert_eq!(
        (events[0].builtin.as_str(), events[0].span, events[0].count),
        ("A", first, 2)
    );
    assert_eq!(
        (events[1].builtin.as_str(), events[1].span, events[1].count),
        ("B", first, 2)
    );
    assert_eq!(
        (events[2].builtin.as_str(), events[2].span, events[2].count),
        ("A", second, 1)
    );
}

#[test]
fn root_hotkey_aliases_are_excluded_from_sources_and_identity() {
    let source = |path: &str, text: &str, layer| ProgramSource {
        path: path.into(),
        text: text.into(),
        layer,
    };
    let bundle = ProgramBundle {
        sources: vec![
            source("hotkey.erb", "@ALIAS_ONLY\nRETURN\n", 0),
            source("MAIN.ERB", "@SYSTEM_TITLE\nRETURN\n", 0),
            source("HOTKEY.ERB", "@HOTKEY(KEY)\nRETURN -1\n", 0),
            source("nested/HOTKEY.ERB", "@NESTED\nRETURN\n", 0),
            source("HOTKEY.ERB", "@EXTENSION\nRETURN\n", 1),
        ],
        ..ProgramBundle::default()
    };
    let mut changed = bundle.clone();
    changed.sources[0].text = "@DIFFERENT_ALIAS\nRETURN\n".into();
    assert_eq!(
        super::program_bundle_id(&bundle),
        super::program_bundle_id(&changed)
    );
    let program = compile_bundle(bundle).expect("compile hotkey aliases");
    assert!(program.hotkey.is_some());
    assert!(program.function_id("ALIAS_ONLY").is_none());
    assert!(program.function_id("NESTED").is_some());
    assert!(program.function_id("EXTENSION").is_some());
}

#[test]
fn dynamic_verifier_checks_required_and_reference_arguments() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "MAIN.ERB".into(),
            text: "#DIM GLOBAL G\n#DIM CONST C = 1\n#DIM VALUES, 3\n@SYSTEM_TITLE\nRETURN\n@VALUE(G)\n#FUNCTION\nRETURNF G\n@BYREF(DATA)\n#FUNCTION\n#DIM REF DATA\nRETURNF DATA:0\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }).unwrap();
    let value = program.function_id("VALUE").unwrap();
    let byref = program.function_id("BYREF").unwrap();
    let constant = program
        .variables
        .iter()
        .position(|name| name == "C")
        .unwrap() as u32;
    let values = program
        .variables
        .iter()
        .position(|name| name == "VALUES")
        .unwrap() as u32;
    let call = |function, arguments| {
        smallvec::smallvec![
            crate::ExprOp::Int(0),
            crate::ExprOp::LogicalAnd(Box::new(smallvec::smallvec![crate::ExprOp::Function(
                Box::new(crate::FunctionExpr {
                    function,
                    arguments
                })
            )]))
        ]
    };
    for (name, code) in [
        ("required", call(value, vec![])),
        ("reference required", call(byref, vec![])),
        (
            "reference literal",
            call(
                byref,
                vec![Some(smallvec::smallvec![crate::ExprOp::Int(1)])],
            ),
        ),
        (
            "reference constant",
            call(
                byref,
                vec![Some(smallvec::smallvec![crate::ExprOp::Load(constant)])],
            ),
        ),
    ] {
        assert!(
            crate::has_invalid_expression_type(&program, &code, crate::Span::default(), false),
            "{name}"
        );
    }
    let valid = call(
        byref,
        vec![Some(smallvec::smallvec![crate::ExprOp::Load(values)])],
    );
    assert!(!crate::has_invalid_expression_type(
        &program,
        &valid,
        crate::Span::default(),
        false
    ));
}

#[test]
fn fullwidth_space_setting_preserves_string_forms_and_rejects_expression_syntax() {
    let config = || {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "SystemAllowFullSpace".into(),
            crate::ProjectConfigValue::Int(0),
        );
        config
    };
    let compile = |body: &str| {
        compile_bundle(ProgramBundle {
            project_config: Some(config()),
            sources: vec![ProgramSource {
                path: "ERB/TITLE.ERB".into(),
                text: format!("#DIMS GLOBAL LABEL\n@SYSTEM_TITLE\n{body}\nRETURN\n"),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile bundle")
        .skipped_functions
    };
    assert!(compile("LABEL = raw　text").is_empty());
    assert!(compile("LABEL = \"quoted　text\"").is_empty());
    assert!(compile("RESULT =　1").iter().any(|function| {
        function
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_FULLWIDTH_SPACE")
    }));
    assert!(compile("RESULT　= 1").iter().any(|function| {
        function
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_FULLWIDTH_SPACE")
    }));
    for body in [
        "PRINTFORML a　b",
        "REUSELASTLINE a　b",
        "DRAWLINEFORM a　b",
        "THROW a　b",
        "STRLENFORM a　b",
        "DATAFORM a　b",
        "TINPUTS 1000, a　b, 1, 2",
    ] {
        assert!(compile(body).is_empty(), "{body}");
    }
    assert!(!compile("REUSELASTLINE {1　2}").is_empty());
}

#[test]
fn fullwidth_function_header_error_does_not_isolate_the_previous_function() {
    let mut config = crate::ProjectConfig::default();
    config.runtime_values.insert(
        "SystemAllowFullSpace".into(),
        crate::ProjectConfigValue::Int(0),
    );
    let diagnostics = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/HEADERS.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@CHILD　ARG:0\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect_err("a disallowed fullwidth function header is fatal");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "E_FUNCTION_HEADER");
    assert_eq!(diagnostics[0].span.line, 3);
}

#[test]
fn ignored_structural_arguments_do_not_exclude_startup_functions() {
    let mut config = crate::ProjectConfig::default();
    config.runtime_values.insert(
        "SystemAllowFullSpace".into(),
        crate::ProjectConfigValue::Int(0),
    );
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/STARTUP.ERB".into(),
            text: "@SYSTEM_TITLE\nBEGIN FIRST\nRETURN\n\
                   @EVENTFIRST\nBEGIN SHOP\nRETURN\n\
                   @SHOW_SHOP\nIF 0\nPRINTL unused\nELSE 　\nPRINTL shop\nENDIF 　\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile startup functions");
    assert!(
        program.skipped_functions.is_empty(),
        "{:?}",
        program.skipped_functions
    );
}

#[test]
fn void_style_arguments_warn_without_evaluation() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/STYLE.ERB".into(),
            text: "@SYSTEM_TITLE\nRESETCOLOR SIDE_EFFECT()\nRESETBGCOLOR UNKNOWN()\nFONTBOLD OTHER()\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("ignored arguments remain compatible");
    let ignored = program
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "W_IGNORED_ARGUMENT")
        .count();
    assert_eq!(ignored, 3, "{:?}", program.diagnostics);
    assert!(
        program
            .code
            .iter()
            .all(|instruction| !matches!(instruction, crate::Instruction::Set(_)))
    );
}

#[test]
fn void_wait_arguments_warn_without_evaluation() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/WAIT.ERB".into(),
            text: "@SYSTEM_TITLE\nWAIT TOUCH()\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("ignored WAIT arguments remain compatible");
    assert_eq!(
        program
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "W_IGNORED_ARGUMENT")
            .count(),
        1,
        "{:?}",
        program.diagnostics
    );
    assert!(program.code.iter().any(|instruction| matches!(
        instruction,
        crate::Instruction::Wait {
            any_key: false,
            force: false,
            ..
        }
    )));
    assert!(
        program
            .code
            .iter()
            .all(|instruction| !matches!(instruction, crate::Instruction::Call { .. }))
    );
}

#[test]
fn assembly_moves_boxed_layout_buffers_into_the_program() {
    let mut compiler = super::Compiler::new(CompatibilityProfile::EmuEe);
    let variable = compiler.variables.intern("PRESERVED") as usize;
    let layout = crate::VariableLayout {
        dimensions: vec![2],
        initial_values: vec![smallvec::smallvec![crate::ExprOp::Int(7)]],
        ..crate::VariableLayout::default()
    };
    let dimensions = layout.dimensions.as_ptr();
    let initial_values = layout.initial_values.as_ptr();
    compiler
        .declaration_layouts
        .insert("PRESERVED".into(), Box::new(layout));
    let program = compiler
        .compile(vec![ProgramSource {
            path: "ERB/TITLE.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }])
        .unwrap();
    let layout = &program.variable_layouts[variable];
    assert_eq!(layout.dimensions, [2]);
    assert_eq!(
        layout.initial_values[0].as_slice(),
        &[crate::ExprOp::Int(7)]
    );
    assert_eq!(layout.dimensions.as_ptr(), dimensions);
    assert_eq!(layout.initial_values.as_ptr(), initial_values);
}

#[test]
fn compile_session_resumes_source_files_between_phases() {
    let source = "@SYSTEM_TITLE\nRETURN\n";
    let mut session = CompileSession::new_with_source_descriptors(
        ProgramBundle::default(),
        vec![CompileSourceDescriptor {
            path: "ERB/TITLE.ERB".into(),
            layer: 0,
            bytes: source.len() as u64,
        }],
    )
    .expect("source descriptors");
    let request = session
        .next_source_request()
        .expect("request result")
        .expect("source request");
    assert_eq!(request.index, 0);
    session.supply_source(0, source).expect("frontend source");
    let request = session
        .next_source_request()
        .expect("request result")
        .expect("body source request");
    assert!(request.final_pass);
    session.supply_source(0, source).expect("body source");
    assert!(
        session
            .next_source_request()
            .expect("final request result")
            .is_none()
    );
    let program = session.run(|_| {}).expect("compile supplied source");
    assert_eq!(program.sources, ["ERB/TITLE.ERB"]);
}

#[test]
fn compile_source_paths_match_source_plan_order_and_filtering() {
    let descriptors = [
        CompileSourceDescriptor {
            path: "ERB/z.ERB".into(),
            layer: 0,
            bytes: 1,
        },
        CompileSourceDescriptor {
            path: "ERB/a_t.ERB".into(),
            layer: 0,
            bytes: 1,
        },
        CompileSourceDescriptor {
            path: "ERB/a.ERB".into(),
            layer: 0,
            bytes: 1,
        },
        CompileSourceDescriptor {
            path: "ERB/h.ERH".into(),
            layer: 0,
            bytes: 1,
        },
        CompileSourceDescriptor {
            path: "HOTKEY.ERB".into(),
            layer: 0,
            bytes: 1,
        },
    ];
    assert_eq!(
        super::compile_source_paths(&descriptors, true, true),
        ["ERB/h.ERH", "ERB/a.ERB", "ERB/z.ERB", "HOTKEY.ERB"]
    );
}

#[test]
fn explicit_hotkey_source_matches_compile_provider_metadata() {
    let body = ProgramSource {
        path: "ERB/TITLE.ERB".into(),
        text: "@SYSTEM_TITLE\nRETURN\n".into(),
        layer: 0,
    };
    let hotkey = ProgramSource {
        path: "extensions/HOTKEY.ERB".into(),
        text: "@HOTKEY(KEY)\nRETURN -2\n".into(),
        layer: 4,
    };
    let direct = super::Compiler::new(CompatibilityProfile::EmuEe)
        .with_hotkey_source(Some(hotkey.clone()))
        .compile(vec![body.clone()])
        .expect("compile with explicit hotkey source");
    let streamed = super::Compiler::new(CompatibilityProfile::EmuEe)
        .with_hotkey_source(Some(hotkey.clone()))
        .compile_provider(
            DescriptorProvider {
                sources: vec![CompileSourceDescriptor {
                    path: body.path.clone(),
                    layer: body.layer,
                    bytes: body.text.len() as u64,
                }],
            },
            &mut |_| {},
        )
        .expect("compile provider with explicit hotkey source");
    assert_eq!(direct.program_id, streamed.program_id);
    assert_eq!(direct.sources, ["ERB/TITLE.ERB", "extensions/HOTKEY.ERB"]);
    assert_eq!(direct.source_layers, [0, 4]);
    assert_eq!(direct.source_order, [0, 1]);
    assert_eq!(direct.compile_stats.source_count, 2);
    assert_eq!(
        direct.compile_stats.source_bytes,
        (body.text.len() + hotkey.text.len()) as u64
    );
    let without_hotkey = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile(vec![body])
        .expect("compile without explicit hotkey source");
    assert_ne!(direct.program_id, without_hotkey.program_id);
    assert_eq!(direct.hotkey, streamed.hotkey);
    assert_eq!(direct.code, streamed.code);
}

#[test]
fn explicit_hotkey_source_overrides_provider_hotkey() {
    let program = super::Compiler::new(CompatibilityProfile::EmuEe)
        .with_hotkey_source(Some(ProgramSource {
            path: "extensions/HOTKEY.ERB".into(),
            text: "@HOTKEY(KEY)\nRETURN -2\n".into(),
            layer: 4,
        }))
        .compile(vec![
            ProgramSource {
                path: "ERB/TITLE.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "HOTKEY.ERB".into(),
                text: "@HOTKEY(KEY)\nRETURN -1\n".into(),
                layer: 0,
            },
        ])
        .expect("explicit hotkey source must override provider hotkey");
    assert_eq!(program.sources, ["ERB/TITLE.ERB", "extensions/HOTKEY.ERB"]);
    assert_eq!(program.source_layers, [0, 4]);
    assert_eq!(program.source_order, [0, 1]);
    assert!(
        program
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "W_HOTKEY_SOURCE_OVERRIDE")
    );
    assert!(matches!(
        program
            .hotkey
            .as_ref()
            .and_then(|hotkey| hotkey.code.first()),
        Some(crate::HotkeyInstruction::Return {
            expression: crate::HotkeyExpression::Number { value: -2 },
            ..
        })
    ));
}

#[test]
fn explicit_hotkey_source_compiles_without_ordinary_sources() {
    let hotkey = ProgramSource {
        path: "extensions/HOTKEY.ERB".into(),
        text: "@HOTKEY(KEY)\nRETURN -1\n".into(),
        layer: 0,
    };
    let program = super::Compiler::new(CompatibilityProfile::EmuEe)
        .with_hotkey_source(Some(hotkey.clone()))
        .compile(Vec::new())
        .expect("explicit hotkey source must compile without ordinary sources");
    assert_eq!(program.sources, ["extensions/HOTKEY.ERB"]);
    assert_eq!(program.source_order, [0]);
    assert_eq!(program.compile_stats.source_count, 1);
    assert_eq!(program.compile_stats.source_bytes, hotkey.text.len() as u64);
    assert!(program.hotkey.is_some());
}

#[test]
fn compile_session_rejects_functions_added_between_passes() {
    let mut session = CompileSession::new_with_source_descriptors(
        ProgramBundle::default(),
        vec![CompileSourceDescriptor {
            path: "ERB/TITLE.ERB".into(),
            layer: 0,
            bytes: "@SYSTEM_TITLE\nRETURN\n".len() as u64,
        }],
    )
    .expect("source descriptors");
    let request = session
        .next_source_request()
        .expect("request result")
        .expect("frontend source request");
    assert!(!request.final_pass);
    session
        .supply_source(0, "@SYSTEM_TITLE\nRETURN\n")
        .expect("frontend source");
    let request = session
        .next_source_request()
        .expect("request result")
        .expect("body source request");
    assert!(request.final_pass);
    let error = session
        .supply_source(0, "@SYSTEM_TITLE\nRETURN\n@ADDED\nRETURN\n")
        .expect_err("body-only source changes must be rejected");
    assert_eq!(error.len(), 1);
    assert_eq!(error[0].code, "E_SOURCE_CHANGED");
}

#[test]
fn compile_session_rejects_unexpected_source_index() {
    let mut session = CompileSession::new_with_source_descriptors(
        ProgramBundle::default(),
        vec![CompileSourceDescriptor {
            path: "ERB/TITLE.ERB".into(),
            layer: 0,
            bytes: 1,
        }],
    )
    .expect("source descriptors");
    let error = session
        .supply_source(4, "x")
        .expect_err("unexpected source index");
    assert_eq!(error[0].code, "E_SOURCE_STATE");
}

#[test]
fn compile_session_rejects_wrong_pending_header_without_advancing() {
    let mut session = CompileSession::new_with_source_descriptors(
        ProgramBundle::default(),
        vec![
            CompileSourceDescriptor {
                path: "ERB/FIRST.ERB".into(),
                layer: 0,
                bytes: 1,
            },
            CompileSourceDescriptor {
                path: "ERB/SECOND.ERB".into(),
                layer: 0,
                bytes: 1,
            },
        ],
    )
    .expect("source descriptors");
    let request = session
        .next_source_request()
        .expect("request result")
        .expect("first source request");
    assert_eq!(request.index, 0);
    let error = session
        .supply_source(1, "wrong source")
        .expect_err("wrong pending source index");
    assert_eq!(error[0].code, "E_SOURCE_STATE");
    let request = session
        .next_source_request()
        .expect("request result")
        .expect("pending source request");
    assert_eq!(request.index, 0);
}

#[test]
fn compile_session_rejects_source_budget_before_allocation() {
    let result = CompileSession::new_with_source_descriptors(
        ProgramBundle::default(),
        vec![CompileSourceDescriptor {
            path: "ERB/HUGE.ERB".into(),
            layer: 0,
            bytes: crate::MAX_COMPILE_SOURCE_BYTES + 1,
        }],
    );
    let error = match result {
        Ok(_) => panic!("source budget must be checked at construction"),
        Err(error) => error,
    };
    assert_eq!(error[0].code, "E_SOURCE_SIZE");
}

#[test]
fn resumable_compile_matches_synchronous_compile() {
    let sources = vec![
        ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL SUB\nRETURN\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "ERB/SUB.ERB".into(),
            text: "@SUB\nPRINTL \"ok\"\nRETURN\n".into(),
            layer: 0,
        },
    ];
    let expected = compile_bundle(ProgramBundle {
        sources: sources.clone(),
        ..ProgramBundle::default()
    })
    .expect("synchronous compile");
    let descriptors = sources
        .iter()
        .map(|source| CompileSourceDescriptor {
            path: source.path.clone(),
            layer: source.layer,
            bytes: source.text.len() as u64,
        })
        .collect::<Vec<_>>();
    let mut session =
        CompileSession::new_with_source_descriptors(ProgramBundle::default(), descriptors)
            .expect("resumable compile");
    let mut progress = Vec::new();
    while let Some(request) = session
        .next_source_request()
        .expect("source request result")
    {
        progress.extend(session.drain_progress());
        let source = &sources[request.index];
        session
            .supply_source(request.index, &source.text)
            .expect("source supply");
        progress.extend(session.drain_progress());
    }
    let actual = session.run(|_| {}).expect("resumable compile result");
    assert!(
        progress
            .iter()
            .any(|event| { event.phase == crate::CompilePhase::Bodies && event.completed == 2 })
    );
    assert!(
        progress
            .iter()
            .any(|event| event.phase == crate::CompilePhase::Verify
                && event.completed == event.total)
    );
    assert_eq!(actual, expected);
}

#[test]
fn resumable_compile_matches_hotkey_and_header_ordering() {
    let sources = vec![
        ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL SUB\nPRINTVL VALUE\nRETURN\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "ERB/GLOBAL.ERH".into(),
            text: "#DEFINE VALUE 4\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "ERB/SUB.ERB".into(),
            text: "@SUB\nRETURN\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "HOTKEY.ERB".into(),
            text: "@HOTKEY(KEY)\nRETURN -1\n".into(),
            layer: 0,
        },
    ];
    let expected = compile_bundle(ProgramBundle {
        sources: sources.clone(),
        ..ProgramBundle::default()
    })
    .expect("synchronous compile");
    let descriptors = sources
        .iter()
        .map(|source| CompileSourceDescriptor {
            path: source.path.clone(),
            layer: source.layer,
            bytes: source.text.len() as u64,
        })
        .collect::<Vec<_>>();
    let mut session =
        CompileSession::new_with_source_descriptors(ProgramBundle::default(), descriptors)
            .expect("resumable compile");
    while let Some(request) = session
        .next_source_request()
        .expect("source request result")
    {
        let source = sources.get(request.index).expect("requested source");
        session
            .supply_source(request.index, &source.text)
            .expect("source supply");
    }
    let actual = session.run(|_| {}).expect("resumable compile result");
    assert_eq!(actual.program_id, expected.program_id);
    assert_eq!(actual.hotkey, expected.hotkey);
    assert_eq!(actual.code, expected.code);
    assert_eq!(actual.functions, expected.functions);
    assert_eq!(
        actual.compile_stats.instruction_count as usize,
        actual.code.len() + actual.hotkey.as_ref().unwrap().code.len()
    );
}

#[test]
fn body_header_macro_replay_preserves_source_order() {
    let first = |tail: &str| ProgramSource {
        path: "ERB/FIRST.ERH".into(),
        text: format!("#DIM CONST HEADER_VALUE = 2\n#DIM BEFORE, HEADER_VALUE\n{tail}\n"),
        layer: 0,
    };
    let title = || ProgramSource {
        path: "ERB/TITLE.ERB".into(),
        text: "@SYSTEM_TITLE\nRETURN\n".into(),
        layer: 0,
    };

    for sources in [
        vec![
            first("#DEFINE HEADER_VALUE 0"),
            ProgramSource {
                path: "ERB/SECOND.ERH".into(),
                text: "#DEFINE ANOTHER_VALUE 0\n".into(),
                layer: 0,
            },
            title(),
        ],
        vec![
            first(""),
            ProgramSource {
                path: "ERB/SECOND.ERH".into(),
                text: "#DEFINE HEADER_VALUE 0\n".into(),
                layer: 0,
            },
            title(),
        ],
    ] {
        let program = compile_bundle(ProgramBundle {
            sources,
            ..ProgramBundle::default()
        })
        .expect("later header macros must not change earlier declarations");
        let before = program
            .variables
            .iter()
            .position(|name| name == "BEFORE")
            .expect("BEFORE variable");
        assert_eq!(program.variable_layouts[before].dimensions, [2]);
    }
}

struct DescriptorProvider {
    sources: Vec<CompileSourceDescriptor>,
}

impl CompileSourceProvider for DescriptorProvider {
    fn sources(&self) -> &[CompileSourceDescriptor] {
        &self.sources
    }

    fn read(&mut self, _index: usize) -> Result<String, String> {
        Ok("@SYSTEM_TITLE\nRETURN\n".into())
    }
}

struct ChangingProvider {
    descriptors: Vec<CompileSourceDescriptor>,
    reads: Vec<Vec<String>>,
    final_sources: Vec<String>,
    read_counts: Vec<usize>,
}

impl CompileSourceProvider for ChangingProvider {
    fn sources(&self) -> &[CompileSourceDescriptor] {
        &self.descriptors
    }

    fn read(&mut self, index: usize) -> Result<String, String> {
        let count = *self
            .read_counts
            .get(index)
            .ok_or_else(|| format!("source index {index} is out of range"))?;
        let values = self
            .reads
            .get(index)
            .ok_or_else(|| format!("source index {index} is out of range"))?;
        let value = values
            .get(count)
            .or_else(|| values.last())
            .ok_or_else(|| format!("source index {index} has no reads"))?
            .clone();
        self.read_counts[index] += 1;
        Ok(value)
    }

    fn read_final(&mut self, index: usize) -> Result<String, String> {
        self.final_sources
            .get(index)
            .cloned()
            .ok_or_else(|| format!("source index {index} is out of range"))
    }
}

fn header_changing_provider(second_header: &str) -> ChangingProvider {
    let first_header = "#DEFINE VALUE 1\n".to_owned();
    let title = "@SYSTEM_TITLE\nPRINTVL VALUE\nRETURN\n".to_owned();
    let initial = [first_header.clone(), title.clone()];
    let descriptors = initial
        .iter()
        .enumerate()
        .map(|(index, text)| CompileSourceDescriptor {
            path: if index == 0 {
                "ERB/MACRO.ERH".into()
            } else {
                "ERB/TITLE.ERB".into()
            },
            layer: 0,
            bytes: if index == 0 {
                first_header.len() as u64
            } else {
                text.len() as u64
            },
        })
        .collect();
    ChangingProvider {
        descriptors,
        reads: vec![
            vec![first_header, second_header.into()],
            vec![title.clone()],
        ],
        final_sources: vec![second_header.into(), title],
        read_counts: vec![0, 0],
    }
}

fn changing_provider(final_macro: &str) -> ChangingProvider {
    let initial: Vec<String> = vec![
        "#DEFINE VALUE 1\n".into(),
        "@SYSTEM_TITLE\nPRINTVL VALUE\nRETURN\n".into(),
    ];
    let final_sources: Vec<String> = vec![
        final_macro.into(),
        "@SYSTEM_TITLE\nPRINTVL VALUE\nRETURN\n".into(),
    ];
    let descriptors = initial
        .iter()
        .enumerate()
        .map(|(index, text)| CompileSourceDescriptor {
            path: if index == 0 {
                "ERB/MACRO.ERH".into()
            } else {
                "ERB/TITLE.ERB".into()
            },
            layer: 0,
            bytes: text.len() as u64,
        })
        .collect();
    ChangingProvider {
        descriptors,
        reads: initial.into_iter().map(|source| vec![source]).collect(),
        final_sources,
        read_counts: vec![0, 0],
    }
}

fn print_value(program: &crate::Program) -> Option<i64> {
    program
        .code
        .iter()
        .find_map(|instruction| match instruction {
            crate::Instruction::PrintValues { values, .. } => values.first().and_then(|value| {
                value
                    .as_slice()
                    .iter()
                    .find_map(|operation| match operation {
                        crate::ExprOp::Int(value) => Some(*value),
                        _ => None,
                    })
            }),
            _ => None,
        })
}

#[test]
fn compile_provider_requires_stable_source_text_between_passes() {
    let stable = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile_provider(changing_provider("#DEFINE VALUE 1\n"), &mut |_| {})
        .expect("unchanged source snapshot");
    assert_eq!(print_value(&stable), Some(1));

    let diagnostics = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile_provider(changing_provider("#DEFINE VALUE 2\n"), &mut |_| {})
        .expect_err("changed final source must not reuse the first-pass macro table");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "E_SOURCE_CHANGED");
    assert!(diagnostics[0].message.contains("ERB/MACRO.ERH"));
}

#[test]
fn compile_provider_requires_stable_header_snapshot_before_hir() {
    let stable = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile_provider(header_changing_provider("#DEFINE VALUE 1\n"), &mut |_| {})
        .expect("unchanged header snapshot");
    assert_eq!(print_value(&stable), Some(1));

    let diagnostics = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile_provider(header_changing_provider("#DEFINE VALUE 2\n"), &mut |_| {})
        .expect_err("changed header must not be accepted during HIR");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "E_SOURCE_CHANGED");
    assert!(diagnostics[0].message.contains("ERB/MACRO.ERH"));
}

#[test]
fn compile_provider_rejects_source_text_that_breaks_descriptor_length() {
    let provider = DescriptorProvider {
        sources: vec![CompileSourceDescriptor {
            path: "ERB/TITLE.ERB".into(),
            layer: 0,
            bytes: 1,
        }],
    };
    let diagnostics = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile_provider(provider, &mut |_| {})
        .expect_err("descriptor length must match supplied source text");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "E_SOURCE_SIZE");
}

#[test]
fn instruction_capacity_tracks_source_size_without_power_of_two_growth() {
    assert_eq!(super::estimated_instruction_capacity(0), 0);
    assert_eq!(super::estimated_instruction_capacity(44), 1);
    assert_eq!(super::estimated_instruction_capacity(45), 2);
    assert_eq!(
        super::estimated_instruction_capacity(u64::MAX),
        super::MAX_INITIAL_INSTRUCTION_CAPACITY
    );
    #[cfg(target_pointer_width = "64")]
    {
        assert_eq!(std::mem::size_of::<crate::ExprCode>(), 24);
        assert_eq!(std::mem::size_of::<crate::Instruction>(), 48);
    }
}

#[test]
fn rejects_overflowing_descriptor_byte_totals() {
    let provider = DescriptorProvider {
        sources: vec![
            CompileSourceDescriptor {
                path: "A.ERB".into(),
                layer: 0,
                bytes: u64::MAX,
            },
            CompileSourceDescriptor {
                path: "B.ERB".into(),
                layer: 0,
                bytes: 1,
            },
        ],
    };
    let errors = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile_provider(provider, &mut |_| {})
        .expect_err("descriptor byte totals must not overflow");

    assert_eq!(errors[0].code, "E_SOURCE_SIZE");
}

#[test]
fn compiles_a_small_program() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nSET X = 2\nPRINTVL X + 3\nINPUT\nRETURN\n".into(),
            layer: 0,
        }],
    })
    .unwrap();
    assert_eq!(program.functions.len(), 1);
    assert_eq!(
        &program.variables[..6],
        ["RESULT", "RESULTS", "ARG", "ARGS", "LOCAL", "LOCALS"]
    );
    for variable in ["CHARANUM", "X", "MONEYLABEL", "DRAWLINESTR"] {
        assert!(program.variables.iter().any(|name| name == variable));
    }
    assert_eq!(
        program
            .code
            .iter()
            .filter(|instruction| !matches!(instruction, crate::Instruction::TrackBuiltin { .. }))
            .count(),
        5
    );
}

#[test]
fn stores_expression_statement_results_by_value_type() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/RESULTS.ERB".into(),
            text: "@SYSTEM_TITLE\nMAP_GET \"map\", \"key\"\nMAP_SIZE \"map\"\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("expression statements compile");

    let targets: Vec<_> = program
        .code
        .iter()
        .filter_map(|instruction| match instruction.untracked() {
            crate::Instruction::Set(value) => {
                Some(program.variables[value.target.variable as usize].as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(targets, ["RESULTS", "RESULT"]);
}

#[test]
fn compiles_the_highest_precedence_ordinary_function() {
    let program = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile(vec![
            ProgramSource {
                path: "extensions/high/OVERRIDE.ERB".into(),
                text: "@OVERRIDE\nPRINTL high\nRETURN\n".into(),
                layer: 2,
            },
            ProgramSource {
                path: "extensions/low/OVERRIDE.ERB".into(),
                text: "@OVERRIDE\nPRINTL low\nRETURN\n".into(),
                layer: 1,
            },
            ProgramSource {
                path: "ERB/BASE.ERB".into(),
                text: "@SYSTEM_TITLE\nCALL OVERRIDE\nRETURN\n@OVERRIDE\nPRINTL base\nRETURN\n"
                    .into(),
                layer: 0,
            },
        ])
        .expect("extension-precedence sources compile");

    let override_id = program.function_id("OVERRIDE").expect("override function");
    assert_eq!(program.function(override_id).unwrap().source, 2);
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::Call { function, .. } if *function == override_id
    )));
}

#[test]
fn keeps_nested_assignment_delimiters_and_case_literals_intact() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/NESTED_DELIMITERS.ERB".into(),
            text: "#DIM VALUES, 3\n#DIMS TEXT\n@SYSTEM_TITLE\nADD VALUES:1, 1\nADD VALUES:(POWER(1, 1)), 5\nSET VALUES:0 = 1\nSET VALUES:(STRFIND(\"=\", \"=\")) = 6\nTEXT = \"A TO B\"\nSELECTCASE TEXT\nCASE \"A TO B\"\nPRINTL match\nENDSELECT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile nested assignment delimiters and CASE literal");

    assert!(program.skipped_functions.is_empty());
    assert_eq!(
        program
            .code
            .iter()
            .filter(|instruction| matches!(instruction, crate::Instruction::Update(value) if value.operation == crate::BinaryOp::Add))
            .count(),
        0
    );
    assert_eq!(
        program
            .code
            .iter()
            .filter(|instruction| matches!(instruction, crate::Instruction::Add(_)))
            .count(),
        2
    );
    let dispatch = program
        .code
        .iter()
        .find_map(|instruction| match instruction {
            crate::Instruction::SelectDispatch(value) => Some(value),
            _ => None,
        })
        .expect("SELECTCASE dispatch");
    assert_eq!(
        dispatch
            .strings
            .iter()
            .map(|case| program.strings[case.value as usize].as_str())
            .collect::<Vec<_>>(),
        ["A TO B"]
    );
}

#[test]
fn keeps_translation_sensitive_indexed_updates_runtime_evaluated() {
    let mut translations = crate::TranslationTables::default();
    translations
        .tables
        .insert("ALL".into(), vec![("foo".into(), "bar".into())]);
    let program = super::Compiler::new(CompatibilityProfile::EmuEe)
        .with_translations(translations)
        .compile(vec![ProgramSource {
            path: "ERB/TRANSLATION_UPDATE.ERB".into(),
            text: "#DIM VALUES, 1\n@SYSTEM_TITLE\nVALUES:0 += STRLENS(\"foo\")\nVALUES:0 -= STRLENSU(\"foo\")\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("compile translation-sensitive indexed updates");

    let updates = program
        .code
        .iter()
        .filter_map(|instruction| match instruction {
            crate::Instruction::Update(value)
                if value.operation == crate::BinaryOp::Add
                    || value.operation == crate::BinaryOp::Sub =>
            {
                Some(value)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(updates.len(), 2);
    assert!(updates.iter().all(|update| {
        let mut builtins = Vec::new();
        crate::visit_builtin_calls(&update.value, &mut |builtin| builtins.push(builtin));
        builtins.iter().any(|builtin| {
            matches!(
                *builtin,
                crate::builtin_id::STRLENS | crate::builtin_id::STRLENSU
            )
        })
    }));
    assert!(
        !program
            .code
            .iter()
            .any(|instruction| matches!(instruction, crate::Instruction::Add(_)))
    );
}

#[test]
fn indexes_literal_selectcase_values_and_keeps_dynamic_cases_linear() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SELECT.ERB".into(),
            text: "@SYSTEM_TITLE\nSELECTCASE X\nCASE 2, 1\nPRINTL number\nCASEELSE\nPRINTL other\nENDSELECT\nCALL STRINGS\nCALL DYNAMIC\nRETURN\n@STRINGS\nSELECTCASE ARGS\nCASE \"beta\", \"alpha\"\nRETURN\nENDSELECT\n@DYNAMIC\nSELECTCASE X\nCASE 1 TO 3\nRETURN\nENDSELECT\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile SELECTCASE dispatch tables");

    let dispatches = program
        .code
        .iter()
        .filter_map(|instruction| match instruction {
            crate::Instruction::SelectDispatch(dispatch) => Some(dispatch.as_ref()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(dispatches.len(), 3);
    assert_eq!(
        dispatches[0]
            .integers
            .iter()
            .map(|case| case.value)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(dispatches[0].strings.len(), 0);
    assert_eq!(dispatches[1].integers.len(), 0);
    assert_eq!(
        dispatches[1]
            .strings
            .iter()
            .map(|case| program.strings[case.value as usize].as_str())
            .collect::<Vec<_>>(),
        ["alpha", "beta"]
    );
    assert!(dispatches[2].integers.is_empty());
    assert!(dispatches[2].strings.is_empty());
    for instruction in program.code.iter() {
        match instruction {
            crate::Instruction::ValidateCase { values, .. } => {
                assert_eq!(values.capacity(), values.len());
            }
            crate::Instruction::JumpIfFalse { condition, .. } => {
                assert_eq!(condition.capacity(), condition.len().max(1));
            }
            _ => {}
        }
    }
}

#[test]
fn case_conditions_short_circuit_dynamic_entries() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SELECT.ERB".into(),
            text: "@SYSTEM_TITLE\nSELECTCASE X\nCASE MATCH(), MATCH()\nPRINTL list\nCASE 1 TO LIMIT()\nPRINTL range\nENDSELECT\nRETURN\n@MATCH\n#FUNCTION\nRETURNF 1\n@LIMIT\n#FUNCTION\nRETURNF 3\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile dynamic SELECTCASE conditions");

    let conditions = program
        .code
        .iter()
        .filter_map(|instruction| match instruction {
            crate::Instruction::JumpIfFalse { condition, .. } => Some(condition),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(conditions.iter().any(|condition| {
        condition
            .iter()
            .any(|op| matches!(op, crate::ExprOp::LogicalOr(_)))
    }));
    assert!(conditions.iter().any(|condition| {
        condition
            .iter()
            .any(|op| matches!(op, crate::ExprOp::LogicalAnd(_)))
    }));
}

#[test]
fn selectcase_temporary_uses_the_selected_expression_type() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SELECT.ERB".into(),
            text: "@SYSTEM_TITLE\nSELECTCASE \"value\"\nCASE \"value\"\nPRINTL matched\nENDSELECT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile string SELECTCASE");
    let variable = program
        .variables
        .iter()
        .position(|name| name.starts_with("__BRERA_SELECT_"))
        .expect("SELECTCASE temporary variable");
    assert_eq!(
        program.variable_layouts[variable].value_type,
        ValueType::String
    );
}

#[test]
fn selectcase_infers_string_builtin_and_function_results() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SELECT.ERB".into(),
            text: "@SYSTEM_TITLE\nSELECTCASE SUBSTRING(\"value\", 0, 1)\nCASE \"v\"\nENDSELECT\nSELECTCASE ARGS:0\nCASE \"value\"\nENDSELECT\nSELECTCASE TEXT_VALUE()\nCASE \"value\"\nENDSELECT\nRETURN\n@TEXT_VALUE\n#FUNCTIONS\nRETURNF \"value\"\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile typed SELECTCASE expressions");
    let temporary_types = program
        .variables
        .iter()
        .enumerate()
        .filter(|(_, name)| name.starts_with("__BRERA_SELECT_"))
        .map(|(variable, _)| program.variable_layouts[variable].value_type)
        .collect::<Vec<_>>();
    assert_eq!(
        temporary_types,
        [ValueType::String, ValueType::String, ValueType::String]
    );
}

#[test]
fn rejects_case_branches_after_caseelse() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SELECT.ERB".into(),
            text: "@SYSTEM_TITLE\nSELECTCASE 0\nCASEELSE\nPRINTL else\nCASE 1\nPRINTL one\nENDSELECT\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid SELECTCASE branch is isolated");
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "SYSTEM_TITLE"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_CASE_AFTER_ELSE")
    }));
}

#[test]
fn lazy_loading_keeps_the_earlier_base_source_companion() {
    let config = crate::ProjectConfig {
        east_asian_language: crate::EastAsianLanguage::Korean,
        use_lazy_loading: true,
        ..crate::ProjectConfig::default()
    };
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![
            ProgramSource {
                path: "ERB/FEATURE.ERB".into(),
                text: "@FEATURE\nPRINTL base\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/FEATURE_t.ERB".into(),
                text: "@FEATURE\nPRINTL localized\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/SYSTEM.ERB".into(),
                text: "@SYSTEM_TITLE\nCALL FEATURE\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .expect("shadowed source companion");
    let function = program
        .function(program.function_id("FEATURE").unwrap())
        .unwrap();
    assert_eq!(program.sources[function.source as usize], "ERB/FEATURE.ERB");
    assert!(program.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "W_SHADOWED_SOURCE_COMPANION"
            && diagnostic.message.contains("ERB/FEATURE_t.ERB")
    }));
}

#[test]
fn lazy_bundle_id_excludes_shadowed_source_companions() {
    let bundle = ProgramBundle {
        project_config: Some(crate::ProjectConfig {
            use_lazy_loading: true,
            ..crate::ProjectConfig::default()
        }),
        sources: vec![
            ProgramSource {
                path: "ERB/FEATURE.ERB".into(),
                text: "@FEATURE\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/FEATURE_t.ERB".into(),
                text: "@FEATURE\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/SYSTEM.ERB".into(),
                text: "@SYSTEM_TITLE\nCALL FEATURE\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    };
    let id = super::program_bundle_id(&bundle);
    let program = compile_bundle(bundle).expect("compile lazy bundle");
    assert_eq!(program.program_id, id);
}

#[test]
fn lazy_bundle_id_matches_when_hotkey_has_a_shadowed_companion() {
    let bundle = ProgramBundle {
        project_config: Some(crate::ProjectConfig {
            use_lazy_loading: true,
            ..crate::ProjectConfig::default()
        }),
        sources: vec![
            ProgramSource {
                path: "HOTKEY_t.ERB".into(),
                text: "this localized companion must not compile\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/SYSTEM.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "HOTKEY.ERB".into(),
                text: "@HOTKEY(KEY)\nRETURN -1\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    };
    let id = super::program_bundle_id(&bundle);
    let program = compile_bundle(bundle).expect("compile lazy hotkey bundle");
    assert_eq!(program.program_id, id);
    assert!(program.hotkey.is_some());
    assert_eq!(program.sources, ["ERB/SYSTEM.ERB", "HOTKEY.ERB"]);
}

#[test]
fn korean_localized_headers_extend_their_base_pair() {
    let config = crate::ProjectConfig {
        east_asian_language: crate::EastAsianLanguage::Korean,
        use_lazy_loading: true,
        ..crate::ProjectConfig::default()
    };
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![
            ProgramSource {
                path: "ERB/DIM.ERH".into(),
                text: "#DIM CONST BASE_SIZE = 2\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/DIM_t.ERH".into(),
                text: "#DIM VALUES, BASE_SIZE\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/SYSTEM.ERB".into(),
                text: "@SYSTEM_TITLE\nVALUES:1 = 7\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .expect("localized headers remain additive");
    let values = program
        .variables
        .iter()
        .position(|name| name == "VALUES")
        .expect("VALUES layout");
    assert_eq!(program.variable_layouts[values].dimensions, vec![2]);
}

#[test]
fn lazy_loading_preserves_emuee_duplicate_selection() {
    let config = crate::ProjectConfig {
        use_lazy_loading: true,
        ..crate::ProjectConfig::default()
    };
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![
            ProgramSource {
                path: "ERB/A.ERB".into(),
                text: "@FEATURE\nPRINTL base\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/B.ERB".into(),
                text: "@FEATURE\nPRINTL localized\nRETURN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/SYSTEM.ERB".into(),
                text: "@SYSTEM_TITLE\nCALL FEATURE\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .expect("lazy duplicate selection");
    let function_id = program.function_id("FEATURE").unwrap();
    let function = program.function(function_id).unwrap();
    assert_eq!(program.sources[function.source as usize], "ERB/A.ERB");
    assert_eq!(program.dispatch_chains[function_id as usize], [function_id]);
}

#[test]
fn expression_form_strings_obey_triple_symbol_setting() {
    let mut config = crate::ProjectConfig::default();
    config.runtime_values.insert(
        "SystemIgnoreTripleSymbol".into(),
        crate::ProjectConfigValue::Int(1),
    );
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/FORM.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTSL @\"***\"\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("expression form string");
    let title = program
        .function(program.entry.expect("entry"))
        .expect("title");
    assert!(
        program
            .code
            .iter_range(title.entry as usize..title.end as usize)
            .any(|instruction| matches!(
                instruction,
                crate::Instruction::Print { value, .. }
                    if value.iter().any(|operation| matches!(
                        operation,
                        crate::ExprOp::String(id) if program.strings[*id as usize] == "***"
                    ))
            ))
    );
}

#[test]
fn ejaculate_check_is_an_ordinary_saved_array() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nEJAC:1 = 1\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let variable = program
        .variables
        .iter()
        .position(|name| name == "EJAC")
        .unwrap();
    let layout = &program.variable_layouts[variable];
    assert!(layout.save_data);
    assert!(!layout.character);
}

#[test]
fn compiles_form_defaults_for_string_input_commands() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/INPUT.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIMS DEFAULT\nDEFAULT = choice\nINPUTS %DEFAULT%\nTINPUTS 1000, value:%DEFAULT%, 1, timeout\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("formatted string input defaults");
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::Input { string: true, .. }
    )));
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::TimedInput { string: true, .. }
    )));
}

#[test]
fn assigns_persistent_function_local_layouts() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "#DIM CONST EXTRA = 2\n@SYSTEM_TITLE\n#LOCALSIZE 3 + EXTRA\n#LOCALSSIZE 7\nLOCAL:4 = 1\nLOCALS:6 = \"ok\"\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("function local sizes");
    let function = &program.functions[0];
    assert_eq!(&function.local_names[..2], ["LOCAL", "LOCALS"]);
    let local = function.local_variables[0] as usize;
    let locals = function.local_variables[1] as usize;
    assert_eq!(program.variable_layouts[local].dimensions, [5]);
    assert_eq!(program.variable_layouts[locals].dimensions, [7]);
    assert_eq!(
        program.variable_layouts[locals].value_type,
        crate::ValueType::String
    );
}

#[test]
fn resolves_forward_local_varsize_dimensions() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM A, VARSIZE(\"B\")\n#DIM CONST N = 3\n#DIM B, N\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("forward local dimensions");
    let function = &program.functions[0];
    let a = function.local_variables[4] as usize;
    let b = function.local_variables[6] as usize;
    assert_eq!(program.variable_layouts[a].dimensions, [3]);
    assert_eq!(program.variable_layouts[b].dimensions, [3]);
}

#[test]
fn resolves_local_varsize_from_constant_name() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIMS CONST NAME = \"B\"\n#DIM A, VARSIZE(NAME)\n#DIM CONST N = 3\n#DIM B, N\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("constant-name local dimensions");
    let function = &program.functions[0];
    let a = function.local_variables[function
        .local_names
        .iter()
        .position(|name| name == "A")
        .expect("A local")] as usize;
    let b = function.local_variables[function
        .local_names
        .iter()
        .position(|name| name == "B")
        .expect("B local")] as usize;
    assert_eq!(program.variable_layouts[a].dimensions, [3]);
    assert_eq!(program.variable_layouts[b].dimensions, [3]);
}

#[test]
fn resolves_local_varsize_literal_with_ignore_case() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM A, VARSIZE(\"b\")\n#DIM CONST N = 3\n#DIM B, N\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("case-insensitive literal local dimensions");
    let function = &program.functions[0];
    let a = function.local_variables[function
        .local_names
        .iter()
        .position(|name| name == "A")
        .expect("A local")] as usize;
    assert_eq!(program.variable_layouts[a].dimensions, [3]);
}

#[test]
fn rejects_composite_builtin_initializer_types() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIMS S = \"1\"\n#DIM X = ABS(S + \"\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("initializer diagnostics are attached to skipped functions");
    assert!(program.skipped_functions.iter().any(|function| {
        function
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_BUILTIN_TYPE")
    }));
}

#[test]
fn rejects_invalid_binary_builtin_initializer_types() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM X = ABS(1 + \"\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("initializer diagnostics are attached to skipped functions");
    assert!(program.skipped_functions.iter().any(|function| {
        function
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_BUILTIN_TYPE")
    }));
}

#[test]
fn rejects_mismatched_ternary_builtin_initializer_types() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM X = STRLENS(1 ? 1 # \"\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("initializer diagnostics are attached to skipped functions");
    assert!(program.skipped_functions.iter().any(|function| {
        function
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_BUILTIN_TYPE")
    }));
}

#[test]
fn verifies_mutable_local_initializer_expressions() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM BAD = 1 + \"\"\n#DIM NESTED = 1 ? (1 + \"\") # 2\n#DIMS VALUES = \"a\"\n#DIMS TEXT = \"1\"\n#DIMS JOINED = STRJOIN(VALUES, ABS(TEXT + \"\"))\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("initializer diagnostics are attached to skipped functions");
    let diagnostics = &program.skipped_functions[0].diagnostics;
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "E_VERIFY_BINARY_TYPE")
            .count(),
        2,
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_BUILTIN_TYPE")
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_STRJOIN_TYPE")
    );
}

#[test]
fn updates_dynamic_varsize_name_dependencies() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERH/SIZE.ERH".into(),
            text: "#DIM X, VARSIZE(\"Y\")\n#DIM Y, 2\n#DIM V1, 1\n#DIM A, VARSIZE(\"V\" + TOSTR(VARSIZE(\"X\")))\n#DIM Q, VARSIZE(\"X\") + 1\n#DIM V2, VARSIZE(\"Q\")\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTVL VARSIZE(\"A\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("dynamic VARSIZE name dependencies");
    let a = program
        .variables
        .iter()
        .position(|name| name == "A")
        .expect("A variable");
    assert_eq!(program.variable_layouts[a].dimensions, [3]);
}

#[test]
fn rejects_nonconvergent_varsize_dimensions() {
    let diagnostics = compile_bundle(ProgramBundle {
        sources: vec![
            ProgramSource {
                path: "ERH/SIZE.ERH".into(),
                text: "#DIM C, VARSIZE(\"D\")\n#DIM D, 3\n#DIM A, VARSIZE(\"B\") + 1\n#DIM B, VARSIZE(\"A\") + 1\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .expect_err("cyclic VARSIZE dimensions");
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "E_DECLARATION_DIMENSION")
            .count(),
        2
    );
}

#[test]
fn bounds_function_local_size_directives() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#LOCALSIZE 1000001\n#LOCALSSIZE 1000001\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("out-of-range local sizes fall back to defaults");
    let function = &program.functions[0];
    let local = function.local_variables[0] as usize;
    let locals = function.local_variables[1] as usize;
    assert_eq!(program.variable_layouts[local].dimensions, [1_000]);
    assert_eq!(program.variable_layouts[locals].dimensions, [100]);
    assert_eq!(
        program
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "W_DIRECTIVE_SIZE_RANGE")
            .count(),
        2
    );
}

#[test]
fn parser_size_warnings_are_reported_once() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#LOCALSIZE 1\n#LOCALSIZE 2\n#LOCALSSIZE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("parser warnings do not make compilation fail");

    let duplicate = program
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "W_DIRECTIVE_SIZE_DUPLICATE")
        .collect::<Vec<_>>();
    assert_eq!(duplicate.len(), 1, "{duplicate:?}");
    assert_eq!(duplicate[0].span.line, 3);
    assert_eq!(
        duplicate[0].message,
        "#LOCALSIZE replaces an earlier declaration"
    );

    let missing = program
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "W_DIRECTIVE_SIZE")
        .collect::<Vec<_>>();
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_eq!(missing[0].span.line, 4);
    assert_eq!(
        missing[0].message,
        "#LOCALSSIZE requires a constant integer expression"
    );
}

#[test]
fn uses_the_last_duplicate_scalar_constant_initializer() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/CONST.ERB".into(),
            text:
                "#DIM CONST VALUE = 1\n#DIM CONST VALUE = 2\n@SYSTEM_TITLE\nPRINTVL VALUE\nRETURN\n"
                    .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("later duplicate constant replaces the earlier declaration");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "VALUE")
        .expect("VALUE variable");
    assert!(matches!(
        program.variable_layouts[variable]
            .initial_values
            .first()
            .map(smallvec::SmallVec::as_slice),
        Some([crate::ExprOp::Int(2)])
    ));
}

#[test]
fn uses_the_last_nonconstant_declaration_after_a_constant() {
    for (declaration, dimensions, expected) in [
        ("#DIM VALUE = 2", vec![1], vec![2]),
        ("#DIM VALUE, 2 = 2, 3", vec![2], vec![2, 3]),
        ("#DIM VALUE", vec![1], vec![]),
    ] {
        let program = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/CONST.ERB".into(),
                text: format!("#DIM CONST VALUE = 1\n{declaration}\n@SYSTEM_TITLE\nRETURN\n"),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("later declaration replaces the constant");
        let variable = program
            .variables
            .iter()
            .position(|name| name == "VALUE")
            .unwrap();
        let layout = &program.variable_layouts[variable];
        assert!(!layout.constant);
        assert_eq!(layout.dimensions, dimensions);
        let values = layout
            .initial_values
            .iter()
            .map(|code| match code.as_slice() {
                [crate::ExprOp::Int(value)] => *value,
                other => panic!("unexpected initializer {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(values, expected);
    }
}

#[test]
fn folds_long_constant_array_element_chains_in_either_order() {
    let length = 1_500;
    for reverse in [false, true] {
        let mut values = Vec::with_capacity(length);
        for index in 0..length {
            let next = if reverse {
                (index + 1 < length).then_some(index + 1)
            } else {
                index.checked_sub(1)
            };
            values.push(next.map_or_else(|| "1".into(), |next| format!("ARR:{next}+1")));
        }
        let program = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/ARRAY.ERB".into(),
                text: format!(
                    "#DIM CONST ARR, {length} = {}\n@SYSTEM_TITLE\nRETURN\n",
                    values.join(",")
                ),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("acyclic constant array chain");
        let variable = program
            .variables
            .iter()
            .position(|name| name == "ARR")
            .unwrap();
        let values = &program.variable_layouts[variable].initial_values;
        for (index, code) in values.iter().enumerate() {
            let expected = if reverse { length - index } else { index + 1 };
            assert_eq!(code.as_slice(), [crate::ExprOp::Int(expected as i64)]);
        }
    }
}

#[test]
fn folds_long_local_constant_array_element_chains() {
    let length = 1_500;
    let mut values = vec!["1".to_owned()];
    values.extend((1..length).map(|index| format!("ARR:{}+1", index - 1)));
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/ARRAY.ERB".into(),
            text: format!(
                "@SYSTEM_TITLE\n#DIM CONST ARR, {length} = {}\nRETURN\n",
                values.join(",")
            ),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("local constant array chain");
    assert!(program.skipped_functions.is_empty());
    let function = &program.functions[0];
    let index = function
        .local_names
        .iter()
        .position(|name| name == "ARR")
        .unwrap();
    let variable = function.local_variables[index] as usize;
    let values = &program.variable_layouts[variable].initial_values;
    assert_eq!(values.len(), length);
    assert_eq!(
        values[length - 1].as_slice(),
        [crate::ExprOp::Int(length as i64)]
    );
}

#[test]
fn reports_local_constant_array_errors_once() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/ARRAY.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM CONST ARR, 2 = 1, ARR:4\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("local declaration errors remain isolated");
    let function = program
        .skipped_functions
        .iter()
        .find(|item| item.name == "SYSTEM_TITLE")
        .unwrap();
    assert_eq!(
        function
            .diagnostics
            .iter()
            .filter(|item| item.code == "E_DIM_INITIALIZER_EVALUATION")
            .count(),
        1
    );
}

#[test]
fn constant_array_folding_preserves_lazy_and_invalid_index_behavior() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/ARRAY.ERB".into(),
            text:
                "#DIM CONST ARR, 4 = 0 && ARR:1, ARR:0+1, ARR:3+1, ARR:1+1\n@SYSTEM_TITLE\nRETURN\n"
                    .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("lazy nonmonotonic constant array dependencies");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "ARR")
        .unwrap();
    let values = &program.variable_layouts[variable].initial_values;
    for (code, expected) in values.iter().zip([0, 1, 3, 2]) {
        assert_eq!(code.as_slice(), [crate::ExprOp::Int(expected)]);
    }
    for expression in ["ARR:4", "ARR:-1"] {
        let diagnostics = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/ARRAY.ERB".into(),
                text: format!("#DIM CONST ARR, 2 = 1,{expression}\n@SYSTEM_TITLE\nRETURN\n"),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect_err("invalid constant index");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_DIM_INITIALIZER_EVALUATION"),
            "{expression}: {diagnostics:?}"
        );
    }
}

#[test]
fn diagnoses_indexed_constant_cycles_without_changing_scalar_cycles() {
    let cyclic = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/ARRAY.ERB".into(),
            text: "#DIM CONST ARR, 2 = ARR:1+1, ARR:0+1\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect_err("indexed constant cycle");
    assert!(cyclic.iter().any(|diagnostic| {
        diagnostic.code == "E_DIM_INITIALIZER_EVALUATION"
            && diagnostic.message.contains("cyclic constant dependency")
    }));

    compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SCALAR.ERB".into(),
            text: "#DIM CONST X = Y\n#DIM CONST Y = X\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("existing unresolved scalar cycle fallback");
}

#[test]
fn resolves_dimensions_through_constants_that_query_other_dimensions() {
    let declarations = "#DIM CONST N = VARSIZE(\"B\")\n#DIM CONST M = VARSIZE(\"C\")\n#DIM CONST P = VARSIZE(\"D\")\n#DIM A, N\n#DIM B, M\n#DIM C, P\n#DIM D, 7\n";
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SIZE.ERB".into(),
            text: format!("{declarations}@SYSTEM_TITLE\nRETURN\n"),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("indirect dimensions");
    for name in ["A", "B", "C", "D"] {
        let variable = program
            .variables
            .iter()
            .position(|value| value == name)
            .unwrap();
        assert_eq!(program.variable_layouts[variable].dimensions, [7], "{name}");
    }

    let diagnostics = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/CYCLE.ERB".into(),
            text: "#DIM CONST N = VARSIZE(\"A\") + 1\n#DIM A, N\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect_err("nonconvergent indirect dimension cycle");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_DECLARATION_DIMENSION")
    );
}

#[test]
fn resolves_long_varsize_constant_chains_for_multiple_dimensions() {
    let length = 1_200;
    let mut source = String::new();
    for index in 0..length - 1 {
        source.push_str(&format!("#DIM CONST C{index} = C{}\n", index + 1));
    }
    source.push_str(&format!("#DIM CONST C{} = VARSIZE(\"B\")\n", length - 1));
    source.push_str("#DIM FIRST, C0\n#DIM SECOND, C0\n#DIM B, 7\n@SYSTEM_TITLE\nRETURN\n");
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LONG.ERB".into(),
            text: source,
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("long contextual constant chain");
    for name in ["FIRST", "SECOND"] {
        let variable = program
            .variables
            .iter()
            .position(|value| value == name)
            .unwrap();
        assert_eq!(program.variable_layouts[variable].dimensions, [7], "{name}");
    }
}

#[test]
fn resolves_local_dimensions_through_constant_varsize() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM CONST N = VARSIZE(\"B\")\n#DIM A, N\n#DIM B, 7\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("indirect local dimension");
    let function = &program.functions[0];
    for name in ["A", "B"] {
        let index = function
            .local_names
            .iter()
            .position(|value| value == name)
            .unwrap();
        let variable = function.local_variables[index] as usize;
        assert_eq!(program.variable_layouts[variable].dimensions, [7], "{name}");
    }
}

#[test]
fn resolves_constant_expressions_in_declaration_dimensions() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![
            ProgramSource {
                path: "ERB/SIZE.ERH".into(),
                text: "#DIM CONST SIZE = 4,\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/LOCAL.ERB".into(),
                text: "@SYSTEM_TITLE\n#DIM VALUES, SIZE\n#DIMS LABELS, SIZE + 1\nVALUES:3 = 1\nLABELS:4 = ok\nRETURN\n"
                    .into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .expect("constant declaration dimensions");
    let function = &program.functions[0];
    for (name, size) in [("VALUES", 4), ("LABELS", 5)] {
        let index = function
            .local_names
            .iter()
            .position(|value| value == name)
            .unwrap();
        let variable = function.local_variables[index] as usize;
        assert_eq!(program.variable_layouts[variable].dimensions, [size]);
    }
}

#[test]
fn rejects_nonconstant_declaration_dimensions_after_linking() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/BAD.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM VALUES, MISSING\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid function declaration is isolated");
    assert!(
        program.skipped_functions[0]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_DECLARATION_DIMENSION")
    );
}

#[test]
fn records_exact_builtin_usage_after_lowering() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/USAGE.ERB".into(),
            text: "#DIM A, 2\n@SYSTEM_TITLE\nA:0 = 1\nPRINTFORMK value\nPRINTVL GETNUM(ABL, \"Obedience\")\nPRINTVL FINDELEMENT(A, 1)\nPRINTDATA\nDATA item\nENDDATA\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    for name in [
        "SET",
        "PRINTFORMK",
        "PRINTVL",
        "GETNUM",
        "FINDELEMENT",
        "PRINTDATA",
        "DATA",
        "ENDDATA",
        "RETURN",
    ] {
        let id = crate::builtin(name).unwrap().id;
        assert!(program.builtin_usage.contains(&id), "missing {name}");
    }
    assert_eq!(
        program.builtin_usage,
        program
            .builtin_usage
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    );
}

#[test]
fn records_command_builtin_sites_and_drops_isolated_function_sites() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SITES.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTVL STRLENS(\"ok\")\nCALL CHILD\nRETURN\n@BROKEN\nPRINTL hidden\nNOT_A_COMMAND\n@CHILD\nINPUT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let names = program
        .builtin_sites
        .iter()
        .map(|(pc, builtin)| {
            assert!((*pc as usize) < program.code.len());
            crate::BUILTINS[*builtin as usize].name
        })
        .collect::<Vec<_>>();
    for name in ["PRINTVL", "CALL", "RETURN", "INPUT"] {
        assert!(names.contains(&name), "{name}");
    }
    assert!(!names.contains(&"PRINTL"));
    assert!(
        program
            .builtin_sites
            .windows(2)
            .all(|sites| sites[0].0 < sites[1].0)
    );
}

#[test]
fn only_system_title_is_a_compiled_entry_point() {
    let start_only = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/START.ERB".into(),
            text: "@START\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert_eq!(start_only.entry, None);

    let system_title = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TITLE.ERB".into(),
            text: "@START\nRETURN\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert_eq!(
        system_title
            .function(system_title.entry.expect("SYSTEM_TITLE entry"))
            .map(|function| function.name.as_str()),
        Some("SYSTEM_TITLE")
    );
}

#[test]
fn enforces_function_return_kinds() {
    for (source, code) in [
        ("@PROC\nRETURNF 1\n", "E_RETURNF_KIND"),
        ("@FUNC\n#FUNCTION\nRETURN\n", "E_RETURN_KIND"),
        ("@FUNC\n#FUNCTION\nRETURNFORM text\n", "E_RETURNFORM_KIND"),
    ] {
        let program = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/RETURN.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("invalid return function is isolated");
        assert!(
            program.skipped_functions.iter().any(|function| function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code)),
            "{:?}",
            program.skipped_functions
        );
    }
}

#[test]
fn accepts_empty_expression_function_returns() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/RETURN.ERB".into(),
            text:
                "@SYSTEM_TITLE\nRETURN\n@NUMBER\n#FUNCTION\nRETURNF\n@TEXT\n#FUNCTIONS\nRETURNF\n"
                    .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("nullable RETURNF");
    assert!(program.diagnostics.is_empty());
}

#[test]
fn accepts_omitted_builtin_value_arguments() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/OMITTED.ERB".into(),
            text: "@SYSTEM_TITLE\nARGS = SUBSTRINGU(\"abc\", , 2)\nRESULT = GROUPMATCH(1, 1,)\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("omitted builtin values");
    assert!(program.diagnostics.is_empty());
}

#[test]
fn accepts_optional_tail_in_string_expression_assignment() {
    compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/SUBSTRING.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIMS KEY_POST\n#DIMS PARAM_NAME\n#DIM I_P\nKEY_POST '= SUBSTRING( PARAM_NAME, I_P+1)\t; one split\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("optional SUBSTRING tail");
}

#[test]
fn system_ignore_string_set_only_rejects_plain_string_assignments() {
    let mut config = crate::ProjectConfig::default();
    config.runtime_values.insert(
        "SystemIgnoreStringSet".into(),
        crate::ProjectConfigValue::Int(1),
    );
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config.clone()),
        sources: vec![ProgramSource {
            path: "string-set.erb".into(),
            text: "#DIMS TEXT\n@SYSTEM_TITLE\nTEXT = plain form\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid assignment is isolated to its function");
    assert_eq!(
        program.skipped_functions[0].diagnostics[0].code,
        "E_STRING_SET_DISABLED"
    );

    compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "string-set-expression.erb".into(),
            text: "#DIMS TEXT\n@SYSTEM_TITLE\nTEXT '= \"value\"\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("string expression assignment remains available");
}

#[test]
fn ignore_case_controls_variable_binding_and_local_duplicate_checks() {
    let compile_with_case = |ignore_case, text: &str| {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "IgnoreCase".into(),
            crate::ProjectConfigValue::Int(i64::from(ignore_case)),
        );
        compile_bundle(ProgramBundle {
            project_config: Some(config),
            sources: vec![ProgramSource {
                path: "ERB/IGNORE_CASE.ERB".into(),
                text: text.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
    };

    let case_sensitive = compile_with_case(
        false,
        "#DIM Foo\n#DIM foo\n#DIM rand\n@SYSTEM_TITLE\nFoo = 1\nfoo = 2\nRETURN\n",
    )
    .expect("case-sensitive declarations");
    let foo = case_sensitive
        .variables
        .iter()
        .position(|name| name == "Foo")
        .expect("Foo");
    let lower_foo = case_sensitive
        .variables
        .iter()
        .position(|name| name == "foo")
        .expect("foo");
    assert_ne!(foo, lower_foo);
    let lower_rand = case_sensitive
        .variables
        .iter()
        .position(|name| name == "rand")
        .expect("lowercase custom variable");
    assert_eq!(
        case_sensitive.variable_layouts[lower_rand].computed,
        crate::ComputedVariable::None
    );

    let case_insensitive = compile_with_case(
        true,
        "#DIM Foo\n#DIM foo\n@SYSTEM_TITLE\nFoo = 1\nfoo = 2\nRETURN\n",
    )
    .expect("case-insensitive declarations");
    assert_eq!(
        case_insensitive
            .variables
            .iter()
            .filter(|name| *name == "FOO")
            .count(),
        1
    );

    let case_sensitive_locals =
        compile_with_case(false, "@SYSTEM_TITLE\n#DIM Value\n#DIM value\nRETURN\n")
            .expect("case-sensitive locals");
    assert!(case_sensitive_locals.skipped_functions.is_empty());

    let case_insensitive_locals =
        compile_with_case(true, "@SYSTEM_TITLE\n#DIM Value\n#DIM value\nRETURN\n")
            .expect("invalid function is isolated");
    assert!(
        case_insensitive_locals.skipped_functions[0]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_LOCAL_DUPLICATE")
    );

    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(0));
    let host_variable = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/INITIAL_VARIABLE.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTV StartVar\nRETURN\n".into(),
            layer: 0,
        }],
        initial_variables: vec![crate::BundleVariable {
            name: "StartVar".into(),
            indices: Vec::new(),
            value: Some(crate::InitialValue::Int(3)),
            dimensions: None,
            forbidden: false,
        }],
        ..ProgramBundle::default()
    })
    .expect("case-sensitive initial variable");
    assert!(
        host_variable
            .variables
            .iter()
            .any(|name| name == "StartVar")
    );
}

#[test]
fn static_calls_use_configured_function_case_rules() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(0));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/FUNCTION_CASE.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL Foo\nCALL foo\nRETURN\n@Foo\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("case-sensitive static calls");
    let id = program.function_id("Foo").expect("Foo function");
    assert!(program.code.iter().any(|instruction| matches!(
        instruction,
        crate::Instruction::Call { function, .. } if *function == id
    )));
    assert!(program.code.iter().any(|instruction| matches!(
        instruction,
        crate::Instruction::DynamicCall(call)
            if matches!(call.name.as_slice(), [crate::ExprOp::String(name)]
                if program.strings[*name as usize] == "foo")
    )));
}

#[test]
fn unicode_identifier_case_does_not_expand_sharp_s() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/UNICODE_CASE.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL Straße\nCALL STRASSE\nRETURN\n@Straße\nRETURN\n@STRASSE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("unicode identifier case");
    let sharp_s = program
        .functions
        .iter()
        .find(|function| function.source_name == "Straße")
        .map(|function| function.id)
        .expect("Straße function");
    let strasse = program
        .functions
        .iter()
        .find(|function| function.source_name == "STRASSE")
        .map(|function| function.id)
        .expect("STRASSE function");
    assert_ne!(sharp_s, strasse);
    assert_eq!(program.function_id("straße"), Some(sharp_s));
    assert_eq!(program.function_id("strasse"), Some(strasse));
}

#[test]
fn statement_command_lookup_obeys_ignore_case() {
    let compile = |ignore_case| {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "IgnoreCase".into(),
            crate::ProjectConfigValue::Int(i64::from(ignore_case)),
        );
        compile_bundle(ProgramBundle {
            project_config: Some(config),
            sources: vec![ProgramSource {
                path: "ERB/COMMAND_CASE.ERB".into(),
                text: "@SYSTEM_TITLE\nprintl text\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("command casing is isolated to its function")
    };

    let case_sensitive = compile(false);
    assert!(
        case_sensitive.skipped_functions[0]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_COMMAND_CASE")
    );
    let case_insensitive = compile(true);
    assert!(case_insensitive.skipped_functions.is_empty());
}

#[test]
fn reports_deprecated_builtins_from_registry_metadata() {
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nX = MOUSESKIP()\nY = 1 + MOUSESKIP()\nMOUSESKIP\nZ = MESSKIP()\nRETURN\n"
                    .into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("deprecated calls remain executable");
    assert_eq!(program.diagnostics.len(), 3);
    for diagnostic in &program.diagnostics {
        assert_eq!(diagnostic.severity, crate::Severity::Warning);
        assert_eq!(diagnostic.code, "W_BUILTIN_DEPRECATED");
        assert!(diagnostic.message.contains("use MESSKIP instead"));
    }
}

#[test]
fn resolves_expression_functions_in_command_targets() {
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: Vec::new(),
            extended_data: crate::ExtendedDataConfig::default(),
            translations: crate::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "#DIM A, 10\n@SYSTEM_TITLE\nA:INDEX() = 1\nSWAP A:INDEX(), A:INDEX()\nARRAYREMOVE A:INDEX(), 0, 1\nSETBIT A:INDEX(), 1\nRETURN\n@INDEX()\n#FUNCTION\nRETURNF 0\n"
                    .into(),
                layer: 0,
            }],
        })
        .unwrap();
    assert!(
        program
            .code
            .iter()
            .any(|instruction| matches!(instruction.untracked(), crate::Instruction::Swap(_)))
    );
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::ArrayRemove { .. }
    )));
    assert!(
        program
            .code
            .iter()
            .any(|instruction| matches!(instruction.untracked(), crate::Instruction::BitUpdate(_)))
    );
}

#[test]
fn lowers_if_else_and_sif() {
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: Vec::new(),
            extended_data: crate::ExtendedDataConfig::default(),
            translations: crate::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nIF 0\nPRINTL no\nELSEIF 0\nPRINTL no\nELSE\nPRINTL yes\nENDIF\nSIF 0\nPRINTL no\nPRINTL done\n".into(),
                layer: 0,
            }],
        })
        .unwrap();
    assert!(program.code.iter().all(|instruction| match instruction {
        crate::Instruction::Jump { target, .. }
        | crate::Instruction::JumpIfFalse { target, .. } => *target != u32::MAX,
        _ => true,
    }));
}

#[test]
fn rejects_unknown_commands_and_lowers_unsupported_commands_to_faults() {
    let result = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nTOTALLY_UNKNOWN\n".into(),
            layer: 0,
        }],
    });
    let program = result.expect("unknown command function is isolated");
    let diagnostics = &program.skipped_functions[0].diagnostics;
    assert_eq!(diagnostics[0].code, "E_UNKNOWN_COMMAND");
    assert_eq!(diagnostics[0].message, "unknown command TOTALLY_UNKNOWN");
    assert_eq!(diagnostics[0].span.line, 2);
    assert_eq!(diagnostics[0].span.column, 1);

    let unsupported = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nCALLSHARP Example()\n".into(),
            layer: 0,
        }],
    })
    .expect("unsupported builtin compiles to a source fault");
    assert!(unsupported.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::Fault(value)
            if value.code == "E_BUILTIN_UNSUPPORTED"
                && value.message == "CALLSHARP is unavailable in the browser runtime"
                && value.span.line == 2
    )));
}

#[test]
fn recovers_emuee_error_lines_and_optional_sif_noops() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "recovery.erb".into(),
            text: "@SYSTEM_TITLE\n------------------------------------------------\nSIF 1\nTRYCALL MISSING\nPRINTL done\nRETURN\n"
                .into(),
            layer: 0,
        }])
        .expect("recover warning-only EmuEE lines");
    assert!(program.code.iter().all(|instruction| match instruction {
        crate::Instruction::Jump { target, .. }
        | crate::Instruction::JumpIfFalse { target, .. } => *target != u32::MAX,
        _ => true,
    }));
}

#[test]
fn isolates_functions_with_invalid_print_lines() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/RECOVERY.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTFORML broken %VALUE\nPRINTFORML %MISSING(1)%\nPRINTL done\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid print function is isolated");
    assert!(program.function_id("SYSTEM_TITLE").is_none());
    assert_eq!(program.skipped_functions.len(), 1);
    assert_eq!(program.skipped_functions[0].diagnostics.len(), 1);
    assert!(program.code.iter().all(|instruction| !matches!(
        instruction,
        crate::Instruction::Fault(value) if value.code == "E_SOURCE_LINE"
    )));
}

#[test]
fn compatibility_error_lines_keep_recoverable_print_forms_callable() {
    let mut project_config = crate::ProjectConfig::default();
    project_config
        .runtime_values
        .insert("CompatiErrorLine".into(), crate::ProjectConfigValue::Int(1));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(project_config),
        sources: vec![ProgramSource {
            path: "ERB/RECOVERY.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTFORML broken %VALUE\nPRINTL done\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compatible error line remains callable");
    let function = program
        .function(program.function_id("SYSTEM_TITLE").unwrap())
        .unwrap();
    assert!(function.callable);
    assert!(program.code.iter().any(|instruction| matches!(
        instruction,
        crate::Instruction::Fault(value) if value.code == "E_FORM_UNCLOSED"
    )));
}

#[test]
fn compatibility_error_lines_keep_unknown_commands_callable() {
    let mut project_config = crate::ProjectConfig::default();
    project_config
        .runtime_values
        .insert("CompatiErrorLine".into(), crate::ProjectConfigValue::Int(1));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(project_config),
        sources: vec![ProgramSource {
            path: "ERB/RECOVERY.ERB".into(),
            text: "@SYSTEM_TITLE\nTOTALLY_UNKNOWN\nPRINTL done\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compatible error line remains callable");
    let function = program
        .function(program.function_id("SYSTEM_TITLE").unwrap())
        .unwrap();
    assert!(function.callable);
    assert!(program.code.iter().any(|instruction| matches!(
        instruction,
        crate::Instruction::Fault(value) if value.code == "E_UNKNOWN_COMMAND"
    )));
}

#[test]
fn compatibility_error_lines_keep_out_of_loop_continue_callable() {
    let mut project_config = crate::ProjectConfig::default();
    project_config
        .runtime_values
        .insert("CompatiErrorLine".into(), crate::ProjectConfigValue::Int(1));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(project_config),
        sources: vec![ProgramSource {
            path: "ERB/RECOVERY.ERB".into(),
            text: "@SYSTEM_TITLE\nCONTINUE\nPRINTL done\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compatible control-flow error remains callable");
    let function = program
        .function(program.function_id("SYSTEM_TITLE").unwrap())
        .unwrap();
    assert!(function.callable);
    assert!(program.code.iter().any(|instruction| matches!(
        instruction,
        crate::Instruction::Fault(value) if value.code == "E_CONTINUE"
    )));
}

#[test]
fn patches_sif_around_disabled_debug_prints() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/DEBUG.ERB".into(),
            text: "@SYSTEM_TITLE\nSIF 1\nDEBUGPRINTL hidden\nPRINTL done\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("disabled debug print SIF");
    assert!(crate::verify_program(&program).is_empty());
}

#[test]
fn verifies_character_sort_and_scalar_cmatch_ranks() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/CHARA.ERB".into(),
            text: "@SYSTEM_TITLE\nSORTCHARA CFLAG:0\nSORTCHARA CFLAG:0:0\nPRINTVL CMATCH(CALLNAME, \"name\")\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("character rank semantics");
    assert!(crate::verify_program(&program).is_empty());
}

#[test]
fn sort_order_options_obey_ignore_case() {
    let compile = |ignore_case, array_order: &str, character_order: &str| {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "IgnoreCase".into(),
            crate::ProjectConfigValue::Int(i64::from(ignore_case)),
        );
        compile_bundle(ProgramBundle {
            project_config: Some(config),
            sources: vec![ProgramSource {
                path: "ERB/SORT_CASE.ERB".into(),
                text: format!(
                    "#DIM VALUES, 2\n@SYSTEM_TITLE\nARRAYSORT VALUES, {array_order}\nSORTCHARA CFLAG:0, {character_order}\nRETURN\n"
                ),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("sort option casing is isolated to diagnostics")
    };

    let strict_lower = compile(false, "back", "back");
    let strict_diagnostics = strict_lower
        .skipped_functions
        .iter()
        .flat_map(|function| &function.diagnostics)
        .map(|diagnostic| diagnostic.code.as_str())
        .collect::<Vec<_>>();
    assert!(strict_diagnostics.contains(&"E_ARRAYSORT_ORDER"));
    assert!(strict_diagnostics.contains(&"E_SORTCHARA_ORDER"));

    assert!(compile(false, "BACK", "BACK").skipped_functions.is_empty());
    assert!(compile(true, "back", "back").skipped_functions.is_empty());
}

#[test]
fn keeps_a_function_end_anchor_after_explicit_branch_returns() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/ANCHOR.ERB".into(),
            text: "@SYSTEM_TITLE\nIF 1\nRETURN\nELSE\nRETURN\nENDIF\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("function end anchor");
    let function = program.function(program.entry.expect("entry")).unwrap();
    assert!(matches!(
        program.code.get(function.end as usize - 1),
        Some(crate::Instruction::Return { .. })
    ));
    assert!(crate::verify_program(&program).is_empty());
}

#[test]
fn lowers_counted_and_conditional_loops() {
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            debug_mode: false,
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: Vec::new(),
            extended_data: crate::ExtendedDataConfig::default(),
            translations: crate::TranslationTables::default(),
            renames: Vec::new(),
            project_config: None,
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nFOR I, 0, 3\nSIF I == 1\nCONTINUE\nPRINTVL I\nNEXT\nREPEAT 2\nPRINTVL COUNT\nREND\nWHILE 0\nBREAK\nWEND\nDO\nADD I, 1\nLOOP I < 5\n".into(),
                layer: 0,
            }],
        })
        .unwrap();
    assert!(program.code.iter().all(|instruction| match instruction {
        crate::Instruction::Jump { target, .. }
        | crate::Instruction::JumpIfFalse { target, .. } => *target != u32::MAX,
        crate::Instruction::JumpIfLoopEnd(value) => value.target != u32::MAX,
        _ => true,
    }));
}

#[test]
fn accepts_an_omitted_for_step_after_a_trailing_comma() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nFOR I, 0, 3,\nPRINTVL I\nNEXT\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("omitted FOR step");
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
}

#[test]
fn accepts_an_omitted_for_start_as_zero() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nFOR I, , 3\nPRINTVL I\nNEXT\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("omitted FOR start");
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    let function = program
        .function(program.entry.expect("entry"))
        .expect("entry function");
    assert!(program
        .code
        .iter_range(function.entry as usize..function.end as usize)
        .any(|instruction| matches!(instruction, crate::Instruction::Set(value) if value.value.as_slice() == [crate::ExprOp::Int(0)])));
}

#[test]
fn resolves_forward_global_constants_in_declaration_dimensions() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "A.ERH".into(),
                text: "#DIM VALUES, MAX_VALUES\n#DIM CONST DERIVED = MAX_VALUES + 1\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "Z.ERH".into(),
                text: "#DIM CONST MAX_VALUES = 8\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "SYSTEM.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    })
    .expect("global constants are resolved before declaration dimensions");
    let values = program
        .variable_layouts
        .get(
            program
                .variables
                .iter()
                .position(|name| name == "VALUES")
                .unwrap(),
        )
        .unwrap();
    assert_eq!(values.dimensions, [8]);
}

#[test]
fn inlines_forward_constants_in_formatted_initializers() {
    let program = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile(vec![
            ProgramSource {
                path: "A.ERH".into(),
                text: "#DIMS CONST COPY = @\"%INNER,0%\"\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "M.ERH".into(),
                text: "#DIMS CONST INNER = @\"%HIGH,0%\"\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "Z.ERH".into(),
                text: "#DIMS CONST HIGH = \"xyz\"\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "SYSTEM.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
        ])
        .expect("formatted constant initializer");
    let copy = program
        .variables
        .iter()
        .position(|name| name == "COPY")
        .expect("COPY variable");
    assert!(
        program.variable_layouts[copy].initial_values[0]
            .iter()
            .any(|operation| matches!(
                operation,
                crate::ExprOp::Format(expression)
                    if expression.value.iter().all(|operation| !matches!(
                        operation,
                        crate::ExprOp::Load(_) | crate::ExprOp::LoadIndexed(_)
                    ))
            ))
    );
}

#[test]
fn printv_comma_literals_use_implicit_translation() {
    let mut translations = crate::TranslationTables::default();
    translations
        .tables
        .insert("ALL".into(), vec![("word".into(), "translated".into())]);
    let program = super::Compiler::new(CompatibilityProfile::EmuEe)
        .with_translations(translations)
        .compile(vec![ProgramSource {
            path: "SYSTEM.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTVL 'word\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("translated PRINTV literal");
    let value = program
        .code
        .iter()
        .find_map(|instruction| match instruction {
            crate::Instruction::PrintValues { values, .. } => values.first(),
            _ => None,
        });
    assert!(value.is_some_and(|value| matches!(
        value.as_slice(),
        [crate::ExprOp::LiteralString(id)] if program.strings[*id as usize] == "word"
    )));
}

#[test]
fn folds_getnum_in_constant_initializers() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![crate::IndexName {
            variable: "ITEM".into(),
            dimension: 0,
            name: "Sake".into(),
            index: 17,
            source: "CSV/Item.csv".into(),
        }],
        sources: vec![ProgramSource {
            path: "SYSTEM.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM CONST ITEMS = GETNUM(ITEM, \"Sake\")\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("GETNUM over project index names is a constant expression");
    assert!(!program.code.is_empty());
}

#[test]
fn resolves_forward_and_backward_local_labels() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nGOTO FORWARD\n$BACK\nRETURN\n$FORWARD\nGOTO BACK\n".into(),
            layer: 0,
        }],
    })
    .unwrap();
    assert!(program.code.iter().all(|instruction| match instruction {
        crate::Instruction::Jump { target, .. } => *target != u32::MAX,
        _ => true,
    }));
}

#[test]
fn local_label_binding_obeys_ignore_case() {
    let compile = |ignore_case, target: &str| {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "IgnoreCase".into(),
            crate::ProjectConfigValue::Int(i64::from(ignore_case)),
        );
        compile_bundle(ProgramBundle {
            project_config: Some(config),
            sources: vec![ProgramSource {
                path: "ERB/CASE_LABEL.ERB".into(),
                text: format!("@SYSTEM_TITLE\nGOTO {target}\n$MiXeD\nRETURN\n"),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("local label compile")
    };

    let sensitive_match = compile(false, "MiXeD");
    assert_eq!(sensitive_match.functions[0].labels[0].name, "MiXeD");
    assert!(
        sensitive_match
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code != "E_GOTO_UNKNOWN")
    );

    let sensitive_mismatch = compile(false, "mixed");
    assert!(
        sensitive_mismatch
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_GOTO_UNKNOWN")
    );

    let insensitive_match = compile(true, "mixed");
    assert_eq!(insensitive_match.functions[0].labels[0].name, "MIXED");
    assert!(
        insensitive_match
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code != "E_GOTO_UNKNOWN")
    );
}

#[test]
fn isolates_missing_local_labels() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nGOTO MISSING\n".into(),
            layer: 0,
        }],
    })
    .expect("missing label is isolated");
    assert!(
        program
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_GOTO_UNKNOWN")
    );
    assert!(matches!(
        program
            .code
            .iter()
            .find(|instruction| !matches!(instruction, crate::Instruction::TrackBuiltin { .. }))
            .expect("fault instruction"),
        crate::Instruction::Fault(value)
            if value.code == "E_SOURCE_LINE" && value.span.line == 2
    ));
}

#[test]
fn validates_statement_and_expression_function_calls() {
    let valid = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text:
                "@SYSTEM_TITLE\nCALLF VALUE, 2\nRETURN\n@VALUE, ARG:0\n#FUNCTION\nRETURNF ARG:0\n"
                    .into(),
            layer: 0,
        }],
    });
    assert!(valid.is_ok(), "{valid:?}");

    let invalid = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL VALUE\nRETURN\n@VALUE\n#FUNCTION\nRETURNF 1\n".into(),
            layer: 0,
        }],
    })
    .expect("invalid caller is isolated");
    assert!(
        invalid.skipped_functions[0]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_CALL_TARGET_KIND")
    );
}

#[test]
fn rejects_extra_arguments_for_parameterless_functions() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/ARITY.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL EMPTY(1)\nRETURN\n@EMPTY\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid caller is isolated");
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "SYSTEM_TITLE"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_VERIFY_CALL_ARG_COUNT")
    }));
}

#[test]
fn requires_full_indices_for_ordinary_multidimensional_access() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/RANK.ERB".into(),
            text: "#DIM MATRIX, 2, 2\n@SYSTEM_TITLE\nPRINTVL MATRIX:0\nPRINTVL MATRIX:0++\nMATRIX = 1\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid function is isolated");
    let diagnostics = program
        .skipped_functions
        .iter()
        .find(|function| function.name == "SYSTEM_TITLE")
        .expect("system title diagnostics")
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "E_VERIFY_VARIABLE_INDEX")
        .count();
    assert_eq!(diagnostics, 3);
}

#[test]
fn preserves_whole_array_reference_arguments() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/REFERENCE.ERB".into(),
            text: "#DIM MATRIX, 2, 2\n@SYSTEM_TITLE\nCALL CONSUME(MATRIX)\nRETURN\n@CONSUME, DATA\n#DIM REF DATA, 0, 0\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("whole-array reference should compile");
    assert!(program.skipped_functions.is_empty(), "{program:?}");
}

#[test]
fn requires_full_indices_for_two_dimensional_character_data() {
    let partial = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/CHAR-RANK.ERB".into(),
            text: "#DIM CHARADATA DATA, 2, 2\n@SYSTEM_TITLE\nPRINTVL DATA:0:0\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid character access is isolated");
    assert!(partial.skipped_functions.iter().any(|function| {
        function.name == "SYSTEM_TITLE"
            && function.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "E_VARIABLE_INDEX_OMITTED"
                    || diagnostic.code == "E_VERIFY_VARIABLE_INDEX"
            })
    }));

    let full = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/CHAR-RANK.ERB".into(),
            text: "#DIM CHARADATA DATA, 2, 2\n@SYSTEM_TITLE\nPRINTVL DATA:0:0:0\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("full character access should compile");
    assert!(full.skipped_functions.is_empty(), "{full:?}");
}

#[test]
fn separates_regular_calls_from_event_dispatch() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL EVENTSHOP\nRETURN\n@EVENTSHOP\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid event call is isolated");
    assert!(program.skipped_functions.iter().any(|function| {
        function
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_CALL_EVENT")
    }));

    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nCALLEVENT EVENTHELPER\nRETURN\n@EVENTHELPER\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("non-event target is checked at execution");
    assert!(program.skipped_functions.is_empty());
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(), crate::Instruction::Fault(fault) if fault.code == "E_CALLEVENT_TARGET"
    )));
}

#[test]
fn rejects_callevent_inside_event_functions_during_compilation() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "ERB/EVENT.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nCALLEVENT EVENTSECOND\nRETURN\n@EVENTSECOND\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("event function errors are isolated");
    let event = program
        .skipped_functions
        .iter()
        .find(|function| function.name == "EVENTFIRST")
        .expect("event handler should be skipped");
    assert!(
        event
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_CALLEVENT_NESTED")
    );
}

#[test]
fn resolves_begin_phases_to_system_functions() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nBEGIN FIRST\n@EVENTFIRST\nBEGIN SHOP\n@SHOW_SHOP\nRETURN\n"
                .into(),
            layer: 0,
        }],
    })
    .unwrap();
    assert_eq!(
        program
            .code
            .iter()
            .filter(|instruction| matches!(
                instruction.untracked(),
                crate::Instruction::Begin { .. }
            ))
            .count(),
        2
    );
}

#[test]
fn resolves_begin_title_to_the_engine_default_title() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/OLD.ERB".into(),
            text: "@EVENTFIRST\nBEGIN TITLE\nFORCE_BEGIN TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("engine default title");
    let force_flags = program
        .code
        .iter()
        .filter_map(|instruction| match instruction.untracked() {
            crate::Instruction::DefaultTitle { force, .. } => Some(*force),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(force_flags, [false, true]);
}

#[test]
fn applies_custom_global_variable_layouts() {
    let program = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        gamebase_version_defined: false,
        debug_mode: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: crate::ExtendedDataConfig::default(),
        translations: crate::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![
            ProgramSource {
                path: "ERB/CUSTOM.ERH".into(),
                text: "#DIM SAVEDATA CUSTOM_VALUE, 3\n#DIMS CHARADATA NAMES, 4\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@SYSTEM_TITLE\nCUSTOM_VALUE:1 = 7\nNAMES:0:2 = \"ok\"\n".into(),
                layer: 0,
            },
        ],
    })
    .unwrap();
    let custom = program
        .variables
        .iter()
        .position(|name| name == "CUSTOM_VALUE")
        .unwrap();
    assert_eq!(program.variable_layouts[custom].dimensions, [3]);
    assert!(program.variable_layouts[custom].save_data);
    let names = program
        .variables
        .iter()
        .position(|name| name == "NAMES")
        .unwrap();
    assert_eq!(
        program.variable_layouts[names].value_type,
        crate::ValueType::String
    );
    assert!(program.variable_layouts[names].character);
}

#[test]
fn text_saves_reject_unrepresentable_global_declarations() {
    for (source, code) in [
        ("#DIMS SAVEDATA LABELS, 2, 2\n", "E_TEXT_SAVE_STRING_RANK"),
        (
            "#DIM CHARADATA SAVEDATA SCORE, 2\n",
            "E_TEXT_SAVE_CHARACTER_DATA",
        ),
    ] {
        let diagnostics = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERH/SAVE.ERH".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap_err();
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == code)
            .unwrap();
        assert_eq!(diagnostic.span.line, 1);
        assert_eq!(diagnostic.span.column, 1);
    }
}

#[test]
fn binary_saves_allow_extended_layouts_and_private_save_attributes_fault() {
    let binary = compile_bundle(ProgramBundle {
        project_config: Some(crate::ProjectConfig {
            system_save_in_binary: true,
            ..crate::ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "ERH/SAVE.ERH".into(),
            text: "#DIMS SAVEDATA LABELS, 2, 2\n\
                       #DIM CHARADATA SAVEDATA SCORE, 2\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert_eq!(
        binary.variable_layouts[binary
            .variables
            .iter()
            .position(|name| name == "LABELS")
            .unwrap()]
        .dimensions,
        [2, 2]
    );

    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIMS CHARADATA SAVEDATA LABELS, 2, 2\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("private save declaration function is isolated");
    let errors = &program.skipped_functions[0].diagnostics;
    assert_eq!(errors[0].code, "E_DECLARATION_ATTRIBUTE_SCOPE");
    assert_eq!(errors[0].span.line, 2);
}

#[test]
fn lowers_dynamic_local_initializers_at_the_declaration_site() {
    let program = compile_bundle(crate::ProgramBundle {
        sources: vec![crate::ProgramSource {
            path: "dynamic.erb".into(),
            text: "@SYSTEM_TITLE\nVARI VALUE = 42\nVARS MESSAGE = \"ok\"\nRETURN\n".into(),
            layer: 0,
        }],
        ..crate::ProgramBundle::default()
    })
    .unwrap();
    let mut code = program
        .code
        .iter()
        .filter(|instruction| !matches!(instruction, crate::Instruction::TrackBuiltin { .. }));
    assert!(matches!(
        code.next().expect("integer declaration"),
        crate::Instruction::DeclareDynamic {
            value: Some(value),
            ..
        } if value.as_slice() == [crate::ExprOp::Int(42)]
    ));
    assert!(matches!(
        code.next().expect("string declaration"),
        crate::Instruction::DeclareDynamic {
            value: Some(value),
            ..
        } if matches!(value.as_slice(), [crate::ExprOp::String(_)])
    ));
}

#[test]
fn resolves_expression_functions_in_dynamic_local_initializers() {
    let program = compile_bundle(crate::ProgramBundle {
        sources: vec![crate::ProgramSource {
            path: "dynamic-call.erb".into(),
            text:
                "@SYSTEM_TITLE\nVARI VALUE = COMPUTE()\nRETURN\n@COMPUTE\n#FUNCTION\nRETURNF 42\n"
                    .into(),
            layer: 0,
        }],
        ..crate::ProgramBundle::default()
    })
    .unwrap();
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::DeclareDynamic {
            value: Some(value),
            ..
        } if matches!(value.as_slice(), [crate::ExprOp::Function { .. }])
    )));
}

#[test]
fn accepts_mutable_local_declaration_initializer_dependencies() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "locals.erb".into(),
            text: "@SYSTEM_TITLE\n#DIM FIRST = SECOND\n#DIM SECOND = 7\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("runtime local initializer");
    let first = program
        .variables
        .iter()
        .position(|name| name.ends_with("_FIRST"))
        .expect("FIRST local");
    assert!(matches!(
        program.variable_layouts[first].initial_values[0].as_slice(),
        [crate::ExprOp::Load(_)]
    ));
}

#[test]
fn resolves_named_indices_before_compiling_global_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_index_names(vec![crate::IndexName {
            variable: "SOURCE".into(),
            dimension: 0,
            name: "NAMED".into(),
            index: 2,
            source: "SOURCE.csv".into(),
        }])
        .compile(vec![crate::ProgramSource {
            path: "globals.erh".into(),
            text: "#DIM CONST SOURCE, 3 = 10, 20, 30\n#DIM TARGET = SOURCE:NAMED\n".into(),
            layer: 0,
        }])
        .expect("compile");
    let target = program
        .variables
        .iter()
        .position(|name| name == "TARGET")
        .expect("target variable");
    assert_eq!(
        program.variable_layouts[target].initial_values[0].as_slice(),
        [crate::ExprOp::Int(30)]
    );
}

#[test]
fn inlines_forward_indexed_constants() {
    let program = super::Compiler::new(CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "globals.erh".into(),
            text: "#DIM CONST TARGET = SOURCE:1\n#DIM CONST SOURCE, 3 = 10, 20, 30\n".into(),
            layer: 0,
        }])
        .expect("forward indexed constant");
    let target = program
        .variables
        .iter()
        .position(|name| name == "TARGET")
        .expect("target variable");
    assert_eq!(
        program.variable_layouts[target].initial_values[0].as_slice(),
        [crate::ExprOp::Int(20)]
    );
}

#[test]
fn named_index_keys_remain_exact_under_ignore_case() {
    let compile = |ignore_case, index_names, index_name: &str| {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "IgnoreCase".into(),
            crate::ProjectConfigValue::Int(i64::from(ignore_case)),
        );
        super::Compiler::new(crate::CompatibilityProfile::EmuEe)
            .with_project_config(config)
            .with_index_names(index_names)
            .compile(vec![crate::ProgramSource {
                path: "named-index.erh".into(),
                text: format!(
                    "#DIM CONST SOURCE, 3 = 10, 20, 30\n#DIM CONST TARGET = SOURCE:{index_name}\n"
                ),
                layer: 0,
            }])
    };
    let mixed = vec![crate::IndexName {
        variable: "SOURCE".into(),
        dimension: 0,
        name: "MiXeD".into(),
        index: 2,
        source: "SOURCE.csv".into(),
    }];

    for ignore_case in [false, true] {
        let exact = compile(ignore_case, mixed.clone(), "MiXeD").expect("exact CSV key");
        let target = exact
            .variables
            .iter()
            .position(|name| name == "TARGET")
            .expect("TARGET");
        assert_eq!(
            exact.variable_layouts[target].initial_values[0].as_slice(),
            [crate::ExprOp::Int(30)]
        );
        assert!(compile(ignore_case, mixed.clone(), "mixed").is_err());
    }

    let case_distinct = vec![
        crate::IndexName {
            variable: "SOURCE".into(),
            dimension: 0,
            name: "a".into(),
            index: 0,
            source: "SOURCE.csv".into(),
        },
        crate::IndexName {
            variable: "SOURCE".into(),
            dimension: 0,
            name: "A".into(),
            index: 1,
            source: "SOURCE.csv".into(),
        },
    ];
    for ignore_case in [false, true] {
        for (name, expected) in [("a", 10), ("A", 20)] {
            let program =
                compile(ignore_case, case_distinct.clone(), name).expect("case-distinct CSV keys");
            let target = program
                .variables
                .iter()
                .position(|name| name == "TARGET")
                .expect("TARGET");
            assert_eq!(
                program.variable_layouts[target].initial_values[0].as_slice(),
                [crate::ExprOp::Int(expected)]
            );
        }
    }
}

#[test]
fn folds_tr_name_from_project_index_names_and_translation_tables() {
    let mut translations = crate::TranslationTables::default();
    translations
        .tables
        .insert("Abl".into(), vec![("Mind".into(), "Spirit".into())]);
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_translations(translations)
        .with_index_names(vec![
            crate::IndexName {
                variable: "ABL".into(),
                dimension: 0,
                name: "Mind".into(),
                index: 5,
                source: "ABL.csv".into(),
            },
            crate::IndexName {
                variable: "ABL".into(),
                dimension: 0,
                name: "Alpha".into(),
                index: 5,
                source: "ABL.ERD".into(),
            },
            crate::IndexName {
                variable: "ABL".into(),
                dimension: 0,
                name: "Body".into(),
                index: 7,
                source: "ABL.csv".into(),
            },
        ])
        .compile(vec![ProgramSource {
            path: "translation.erh".into(),
            text: "#DIMS CONST BY_NAME = TR_NAME(\"ABL\", \"Mind\")\n#DIMS CONST BY_INDEX = TR_NAME(\"ABL\", 5)\n#DIMS CONST FALLBACK = TR_NAME(\"ABL\", 7)\n".into(),
            layer: 0,
        }])
        .expect("constant TR_NAME values");

    for (name, expected) in [
        ("BY_NAME", "Spirit"),
        ("BY_INDEX", "Spirit"),
        ("FALLBACK", "Body"),
    ] {
        let variable = program
            .variables
            .iter()
            .position(|candidate| candidate == name)
            .expect("translation variable");
        let [crate::ExprOp::String(value)] =
            program.variable_layouts[variable].initial_values[0].as_slice()
        else {
            panic!("TR_NAME initializer was not folded");
        };
        assert_eq!(program.strings[*value as usize], expected);
    }
}

#[test]
fn preserves_distinct_getnumb_dictionary_provenance() {
    let entry = |variable: &str, dimension, name: &str, index, source: &str| crate::IndexName {
        variable: variable.into(),
        dimension,
        name: name.into(),
        index,
        source: source.into(),
    };
    let bundle = ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        index_names: vec![
            entry("ABL", 0, "Shared", 7, "ABL.erd"),
            entry("ABL", 0, "Shared", 3, "ABL.csv"),
            entry("Foo", 0, "Shared", 4, "Foo.csv"),
            entry("Foo", 0, "WrongFile", 5, "Foo@1.erd"),
            entry("Matrix", 1, "Shared", 2, "Matrix@2.erd"),
            entry("CDFLAG", 0, "Shared", 1, "CDFLAG1.csv"),
            entry("CDFLAG", 1, "Shared", 2, "CDFLAG2.csv"),
            entry("RESULT", 0, "NotBuiltin", 8, "RESULT.csv"),
        ],
        sources: vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "#DIM Foo, 10\n#DIM Matrix, 4, 4\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    };
    let program = compile_bundle(bundle.clone()).unwrap();
    let provenance = &program.index_name_provenance;
    let id = |name: &str| {
        program
            .variables
            .iter()
            .position(|value| value == name)
            .unwrap() as u32
    };
    let primary = |variable: &str, dimension, name: &str| {
        provenance
            .primary
            .iter()
            .find(|entry| {
                entry.variable == id(variable) && entry.dimension == dimension && entry.name == name
            })
            .map(|entry| entry.index)
    };
    assert_eq!(primary("ABL", 1, "Shared"), Some(3));
    assert_eq!(primary("CDFLAG", 1, "Shared"), Some(1));
    assert_eq!(primary("CDFLAG", 2, "Shared"), Some(2));
    assert_eq!(primary("CDFLAGNAME1", 0, "Shared"), Some(1));
    assert_eq!(primary("CDFLAGNAME2", 0, "Shared"), Some(2));
    assert_eq!(primary("RESULT", 0, "NotBuiltin"), None);
    assert!(
        program
            .index_names
            .iter()
            .any(|entry| entry.variable == id("ABL") && entry.name == "Shared" && entry.index == 7)
    );
    assert_eq!(
        provenance
            .erd
            .iter()
            .map(|dictionary| dictionary.name.as_str())
            .collect::<Vec<_>>(),
        ["Foo", "Matrix@2"]
    );
    assert_eq!(
        provenance.erd[0]
            .entries
            .iter()
            .map(|entry| (&*entry.name, entry.index))
            .collect::<Vec<_>>(),
        [("Shared", 4)]
    );
    assert_eq!(provenance.erd[1].entries[0].index, 2);

    let mut changed = bundle;
    changed.index_names[0].source = "ABL.csv".into();
    let changed = compile_bundle(changed).unwrap();
    assert_ne!(program.program_id, changed.program_id);
    assert_ne!(program.index_name_provenance, changed.index_name_provenance);
    assert!(crate::verify_program(&program).is_empty());
    let mut malformed = program.clone();
    malformed.index_name_provenance.erd.reverse();
    assert!(
        crate::verify_program(&malformed)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_INDEX_NAME_PROVENANCE")
    );
}

#[test]
fn erd_file_matching_remains_case_insensitive_for_case_sensitive_variables() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(0));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        index_names: vec![
            crate::IndexName {
                variable: "FOO".into(),
                dimension: 0,
                name: "Shared".into(),
                index: 1,
                source: "ERB/FOO.csv".into(),
            },
            crate::IndexName {
                variable: "FOO".into(),
                dimension: 0,
                name: "Far".into(),
                index: 3,
                source: "ERB/FOO.csv".into(),
            },
            crate::IndexName {
                variable: " FOO".into(),
                dimension: 0,
                name: "Whitespace".into(),
                index: 0,
                source: "ERB/ FOO.csv".into(),
            },
        ],
        sources: vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "#DIM Foo, 2\n#DIM FOO, 5\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    let dictionaries = &program.index_name_provenance.erd;
    assert_eq!(
        dictionaries
            .iter()
            .map(|value| value.name.as_str())
            .collect::<Vec<_>>(),
        ["FOO", "Foo"]
    );
    assert_eq!(
        dictionaries[0]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Far", "Shared"]
    );
    assert_eq!(
        dictionaries[1]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Shared"]
    );
}

#[test]
fn keeps_the_first_duplicate_named_index_like_emuee() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_index_names(vec![
            crate::IndexName {
                variable: "SOURCE".into(),
                dimension: 0,
                name: "NAMED".into(),
                index: 2,
                source: "SOURCE.csv".into(),
            },
            crate::IndexName {
                variable: "SOURCE".into(),
                dimension: 0,
                name: "NAMED".into(),
                index: 7,
                source: "SOURCE.csv".into(),
            },
        ])
        .compile(vec![crate::ProgramSource {
            path: "named.erb".into(),
            text: "@SYSTEM_TITLE\nPRINTVL SOURCE:NAMED\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("duplicate names are not fatal");
    assert!(program.index_names.iter().any(|entry| {
        program.variables[entry.variable as usize] == "SOURCE"
            && entry.name == "NAMED"
            && entry.index == 2
    }));
}

#[test]
fn accepts_csv_names_beyond_the_target_layout_like_emuee() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_index_names(vec![crate::IndexName {
            variable: "CUP".into(),
            dimension: 0,
            name: "LATE".into(),
            index: 100,
            source: "palam.csv".into(),
        }])
        .compile(vec![crate::ProgramSource {
            path: "named.erb".into(),
            text: "@SYSTEM_TITLE\nPRINTVL CUP:0:LATE\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("CSV names are resolved independently of runtime bounds");
    assert!(program.index_names.iter().any(|entry| {
        program.variables[entry.variable as usize] == "CUP"
            && entry.name == "LATE"
            && entry.index == 100
    }));
}

#[test]
fn ignores_erd_files_without_a_matching_declaration_like_emuee() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_index_names(vec![crate::IndexName {
            variable: "ORPHAN".into(),
            dimension: 0,
            name: "ENTRY".into(),
            index: 0,
            source: "ERB/ORPHAN.ERD".into(),
        }])
        .compile(vec![crate::ProgramSource {
            path: "title.erb".into(),
            text: "@SYSTEM_TITLE\nPRINTL ready\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("orphan ERD files are not loaded by EmuEE");

    assert!(program.index_names.is_empty());
}

#[test]
fn rejects_user_functions_in_header_local_declaration_initializers() {
    for storage in ["", "DYNAMIC "] {
        let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "function-initializer.erb".into(),
            text: format!("@SYSTEM_TITLE\n#DIM {storage}VALUE = COMPUTE()\nRETURN\n@COMPUTE()\n#FUNCTION\nRETURNF 7\n"),
            layer: 0,
        }])
        .expect("invalid initializer function is isolated");
        assert!(
            program.skipped_functions[0]
                .diagnostics
                .iter()
                .any(|diagnostic| {
                    diagnostic.code == "E_DIM_INITIALIZER_RUNTIME" && diagnostic.span.line == 2
                })
        );
    }
}

#[test]
fn accepts_non_suspending_runtime_builtins_in_local_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "random-initializer.erb".into(),
            text: "@SYSTEM_TITLE\n#DIM VALUE = RAND(10)\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("runtime builtin initializer");
    let value = program
        .variables
        .iter()
        .position(|name| name.ends_with("_VALUE"))
        .expect("VALUE local");
    assert!(matches!(
        program.variable_layouts[value].initial_values[0].as_slice(),
        [crate::ExprOp::Builtin { .. }]
    ));
}

#[test]
fn rejects_nested_suspending_builtins_in_local_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "nested-initializer.erb".into(),
            text: "@SYSTEM_TITLE\n#DIM VALUE = 1 + ENUMFILES(\".\")\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("invalid initializer is isolated");
    assert!(
        program.skipped_functions[0]
            .diagnostics
            .iter()
            .any(|diagnostic| {
                diagnostic.code == "E_DIM_INITIALIZER_RUNTIME"
                    && diagnostic.message.contains("suspending builtin")
            })
    );
}

#[test]
fn accepts_getlinestr_in_dynamic_local_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "dynamic-line.erb".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@PROBE\n#DIM DYNAMIC WIDTH = STRLENSU(GETLINESTR(\"─\"))\nRETURN\n"
                .into(),
            layer: 0,
        }])
        .expect("dynamic GETLINESTR initializer");
    let probe = program
        .functions
        .iter()
        .find(|function| function.name == "PROBE")
        .expect("PROBE function");
    assert!(probe.callable);
    let width = probe
        .local_variables
        .iter()
        .find(|variable| program.variables[**variable as usize].ends_with("_WIDTH"))
        .expect("WIDTH local");
    assert!(
        program.variable_layouts[*width as usize].initial_values[0]
            .iter()
            .any(|operation| matches!(operation, crate::ExprOp::Builtin(_)))
    );

    let static_program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "static-line.erb".into(),
            text:
                "@SYSTEM_TITLE\nRETURN\n@PROBE\n#DIM WIDTH = STRLENSU(GETLINESTR(\"─\"))\nRETURN\n"
                    .into(),
            layer: 0,
        }])
        .expect("static initializer is isolated");
    assert!(static_program.skipped_functions.iter().any(|function| {
        function.name == "PROBE"
            && function.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "E_DIM_INITIALIZER_RUNTIME"
                    && diagnostic.message.contains("suspending builtin")
            })
    }));
}

#[test]
fn accepts_verified_constant_builtins_in_declaration_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "constant-initializer.erb".into(),
            text: "#DIM CONST VALUE = ABS(-7)\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("verified constant builtin initializer");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "VALUE")
        .expect("VALUE variable");
    assert_eq!(
        program.variable_layouts[variable].initial_values[0].as_slice(),
        [crate::ExprOp::Int(7)]
    );
}

#[test]
fn folds_unicode_and_project_colors_in_declaration_initializers() {
    let config = crate::ProjectConfig {
        foreground_color: 0x123456,
        ..crate::ProjectConfig::default()
    };
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_project_config(config)
        .compile(vec![crate::ProgramSource {
            path: "constant-context.erh".into(),
            text: "#DIMS CONST SUIT = UNICODE(0x2660)\n#DIM COLOR = GETDEFCOLOR()\n".into(),
            layer: 0,
        }])
        .expect("context-aware constant initializers");
    let suit = program
        .variables
        .iter()
        .position(|candidate| candidate == "SUIT")
        .expect("SUIT variable");
    let [crate::ExprOp::String(suit)] = program.variable_layouts[suit].initial_values[0].as_slice()
    else {
        panic!("string initializer");
    };
    assert_eq!(program.strings[*suit as usize], "♠");
    let color = program
        .variables
        .iter()
        .position(|candidate| candidate == "COLOR")
        .expect("COLOR variable");
    assert_eq!(
        program.variable_layouts[color].initial_values[0].as_slice(),
        [crate::ExprOp::Int(0x123456)]
    );
}

#[test]
fn folds_translation_enabled_constant_forms() {
    let translations = crate::TranslationTables {
        tables: [
            ("Abl".into(), vec![("unused".into(), "translated".into())]),
            ("ALL".into(), vec![("♠".into(), "translated-suit".into())]),
        ]
        .into_iter()
        .collect(),
        ..crate::TranslationTables::default()
    };
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_translations(translations)
        .compile(vec![crate::ProgramSource {
            path: "constant-form.erh".into(),
            text: "#DIMS CONST SUIT = @\"%UNICODE(0x2660)%\"\n".into(),
            layer: 0,
        }])
        .expect("translation-enabled constant form");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "SUIT")
        .expect("SUIT variable");
    let [crate::ExprOp::String(value)] =
        program.variable_layouts[variable].initial_values[0].as_slice()
    else {
        panic!("constant form was not folded");
    };
    assert_eq!(program.strings[*value as usize], "♠");
}

#[test]
fn preserves_raw_utf16_constant_results_and_dependencies() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "raw-utf16-constant.erh".into(),
            text:
                "#DIMS CONST COPY = HIGH\n#DIMS CONST NESTED = CHARATU(HIGH, 0)\n#DIMS CONST HIGH = UNICODE(0xd800)\n#DIM CONST MATCH = HIGH == UNICODE(0xd800)\n"
                    .into(),
            layer: 0,
        }])
        .expect("raw UTF-16 constant initializer");
    let high = program
        .variables
        .iter()
        .position(|name| name == "HIGH")
        .expect("HIGH variable");
    assert!(matches!(
        program.variable_layouts[high].initial_values[0].as_slice(),
        [crate::ExprOp::Builtin(_)]
    ));
    let copy = program
        .variables
        .iter()
        .position(|name| name == "COPY")
        .expect("COPY variable");
    assert!(matches!(
        program.variable_layouts[copy].initial_values[0].as_slice(),
        [crate::ExprOp::Builtin(_)]
    ));
    let nested = program
        .variables
        .iter()
        .position(|name| name == "NESTED")
        .expect("NESTED variable");
    assert!(matches!(
        program.variable_layouts[nested].initial_values[0].as_slice(),
        [crate::ExprOp::Builtin(expression)]
            if matches!(expression.arguments.first().map(|value| value.as_slice()), Some([crate::ExprOp::Builtin(_)]))
    ));
    let matched = program
        .variables
        .iter()
        .position(|name| name == "MATCH")
        .expect("MATCH variable");
    assert_eq!(
        program.variable_layouts[matched].initial_values[0].as_slice(),
        [crate::ExprOp::Int(1)]
    );
}

#[test]
fn folds_encoded_string_lengths_in_declaration_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "string-length.erh".into(),
            text: "#DIM CONST LENGTH = STRLENS(\"A漢\")\n".into(),
            layer: 0,
        }])
        .expect("encoded string length initializer");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "LENGTH")
        .expect("LENGTH variable");
    assert_eq!(
        program.variable_layouts[variable].initial_values[0].as_slice(),
        [crate::ExprOp::Int(3)]
    );
}

#[test]
fn folds_context_builtins_with_constant_arguments() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "constant-context-arguments.erh".into(),
            text: "#DIM CONST FORWARD_LENGTH = STRLENS(FORWARD_TEXT)\n#DIM CONST FORWARD_LENGTHU = STRLENSU(FORWARD_TEXT)\n#DIMS CONST FORWARD_TEXT = \"A漢\"\n#DIMS CONST TEXT = \"A漢\"\n#DIM CONST LENGTH = STRLENS(TEXT)\n#DIM CONST LENGTHU = STRLENSU(TEXT)\n#DIM CONST JOINED = STRLENS(\"A\" + \"B\")\n#DIM ITEMS, 12\n#DIMS CONST NAME = \"ITEMS\"\n#DIM CONST SIZE = VARSIZE(NAME)\n".into(),
            layer: 0,
        }])
        .expect("constant context builtin arguments");
    for (name, expected) in [
        ("FORWARD_LENGTH", 3),
        ("FORWARD_LENGTHU", 2),
        ("LENGTH", 3),
        ("LENGTHU", 2),
        ("JOINED", 2),
        ("SIZE", 12),
    ] {
        let variable = program
            .variables
            .iter()
            .position(|candidate| candidate == name)
            .expect("constant variable");
        assert_eq!(
            program.variable_layouts[variable].initial_values[0].as_slice(),
            [crate::ExprOp::Int(expected)]
        );
    }
}

#[test]
fn accepts_nested_verified_methods_in_declaration_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "nested-constant-initializer.erb".into(),
            text: "#DIM CONST VALUE = MAX(ABS(-7), POWER(2, 3))\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("nested verified method initializer");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "VALUE")
        .expect("VALUE variable");
    assert_eq!(
        program.variable_layouts[variable].initial_values[0].as_slice(),
        [crate::ExprOp::Int(8)]
    );
}

#[test]
fn reports_constant_builtin_evaluation_errors() {
    let diagnostics = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "invalid-constant-method.erh".into(),
            text: "#DIM CONST VALUE = SQRT(-1)\n".into(),
            layer: 0,
        }])
        .expect_err("invalid constant method");
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "E_DIM_INITIALIZER_EVALUATION"
            && diagnostic.message.contains("non-negative")
    }));
}

#[test]
fn folds_varsize_with_declaration_context() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "varsize-initializer.erh".into(),
            text: "#DIM ITEMS, 12\n#DIM CONST SIZE = VARSIZE(\"ITEMS\")\n".into(),
            layer: 0,
        }])
        .expect("constant VARSIZE initializer");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "SIZE")
        .expect("SIZE variable");
    assert_eq!(
        program.variable_layouts[variable].initial_values[0].as_slice(),
        [crate::ExprOp::Int(12)]
    );
}

#[test]
fn folds_literal_and_prior_constant_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "folded-initializer.erh".into(),
            text: "#DIM CONST BASE = 20 + 1\n#DIM CONST DOUBLE = BASE * 2\n".into(),
            layer: 0,
        }])
        .expect("fold constant initializers");
    for (name, expected) in [("BASE", 21), ("DOUBLE", 42)] {
        let variable = program
            .variables
            .iter()
            .position(|candidate| candidate == name)
            .expect("constant variable");
        assert_eq!(program.variable_layouts[variable].initial_values.len(), 1);
        assert_eq!(
            program.variable_layouts[variable].initial_values[0].as_slice(),
            [crate::ExprOp::Int(expected)]
        );
    }
}

#[test]
fn folds_long_forward_constant_chains() {
    let count = 1_500;
    let mut text = String::new();
    for index in 0..count {
        text.push_str(&format!("#DIM CONST V{index} = V{} + 1\n", index + 1));
    }
    text.push_str(&format!("#DIM CONST V{count} = 1\n"));
    text.push_str("#DIM ARRAY, V0\n#DIM CONST SIZE = VARSIZE(\"ARRAY\")\n");
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "forward-chain.erh".into(),
            text,
            layer: 0,
        }])
        .expect("fold forward constant chain");
    for (name, expected) in [
        ("V0", 1_501),
        ("V500", 1_001),
        ("V1500", 1),
        ("SIZE", 1_501),
    ] {
        let variable = program
            .variables
            .iter()
            .position(|value| value == name)
            .unwrap();
        assert_eq!(
            program.variable_layouts[variable].initial_values[0].as_slice(),
            [crate::ExprOp::Int(expected)]
        );
    }
    let array = program
        .variables
        .iter()
        .position(|value| value == "ARRAY")
        .unwrap();
    assert_eq!(program.variable_layouts[array].dimensions, [1_501]);
}

#[test]
fn folds_short_circuited_constant_cycles() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "lazy-constant-cycle.erh".into(),
            text: "#DIM CONST A = 0 && B\n#DIM CONST B = A + 1\n#DIM CONST SAFE = 0 && (1 / 0)\n#DIMS CONST ONE = TWO + \"!\"\n#DIMS CONST TWO = \"x\"\n".into(),
            layer: 0,
        }])
        .expect("fold short-circuited constants");
    for (name, expected) in [("A", 0), ("B", 1), ("SAFE", 0)] {
        let variable = program
            .variables
            .iter()
            .position(|value| value == name)
            .unwrap();
        assert_eq!(
            program.variable_layouts[variable].initial_values[0].as_slice(),
            [crate::ExprOp::Int(expected)]
        );
    }
    let variable = program
        .variables
        .iter()
        .position(|value| value == "ONE")
        .unwrap();
    let [crate::ExprOp::String(value)] =
        program.variable_layouts[variable].initial_values[0].as_slice()
    else {
        panic!("constant string was not folded");
    };
    assert_eq!(program.strings[*value as usize], "x!");
}

#[test]
fn rejects_unterminated_global_string_initializers() {
    for initializer in ["\"abc", "\"abc\\"] {
        let diagnostics = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
            .compile(vec![crate::ProgramSource {
                path: "unterminated-initializer.erh".into(),
                text: format!("#DIMS TEXT = {initializer}\n"),
                layer: 0,
            }])
            .expect_err("unterminated string initializer");
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "E_EXPR_STRING" && diagnostic.span.line == 1
            })
        );
    }
}

#[test]
fn diagnoses_constant_initializer_evaluation_errors() {
    let diagnostics = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "invalid-fold.erh".into(),
            text: "#DIM CONST VALUE = 1 / 0\n".into(),
            layer: 0,
        }])
        .expect_err("constant division by zero");
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "E_DIM_INITIALIZER_EVALUATION"
            && diagnostic.span.line == 1
            && diagnostic.message.contains("divides by zero")
    }));
}

#[test]
fn diagnoses_constant_signed_division_and_remainder_overflow() {
    let diagnostics = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "division-overflow.erh".into(),
            text: "#DIM CONST QUOTIENT = -9223372036854775808 / -1\n#DIM CONST REMAINDER = -9223372036854775808 % -1\n".into(),
            layer: 0,
        }])
        .expect_err("constant signed arithmetic overflow");
    for message in [
        "signed integer division overflow",
        "signed integer remainder overflow",
    ] {
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "E_DIM_INITIALIZER_EVALUATION"
                && diagnostic.message.contains(message)
        }));
    }
}

#[test]
fn rejects_reference_layout_in_varsize_initializer() {
    let diagnostics = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "reference-size.erh".into(),
            text: "#DIM REF SOURCE, 0\n#DIM CONST SIZE = VARSIZE(\"SOURCE\")\n".into(),
            layer: 0,
        }])
        .expect_err("reference VARSIZE initializer");
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "E_DIM_INITIALIZER_CONSTANT" && diagnostic.span.line == 2
    }));
}

#[test]
fn bundle_id_matches_the_compiled_program() {
    let bundle = crate::ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        project_config: Some(crate::ProjectConfig {
            money_label: "credits".into(),
            ..crate::ProjectConfig::default()
        }),
        sources: vec![ProgramSource {
            path: "identity.erb".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        initial_variables: vec![crate::BundleVariable {
            name: "VALUE".into(),
            indices: Vec::new(),
            value: Some(crate::InitialValue::Int(7)),
            dimensions: None,
            forbidden: false,
        }],
        ..crate::ProgramBundle::default()
    };
    let expected = super::program_bundle_id(&bundle);
    let program = crate::compile_bundle(bundle).expect("compile");
    assert_eq!(program.program_id, expected);
}

#[test]
fn bundle_id_distinguishes_optional_values_and_character_numbers() {
    let source = ProgramSource {
        path: "identity.erb".into(),
        text: "@SYSTEM_TITLE\nRETURN\n".into(),
        layer: 0,
    };
    let no_value = ProgramBundle {
        sources: vec![source.clone()],
        initial_variables: vec![crate::BundleVariable {
            name: "MONEYLABEL".into(),
            indices: Vec::new(),
            value: None,
            dimensions: None,
            forbidden: false,
        }],
        character_templates: vec![crate::CharacterTemplate {
            no: 1,
            csv_no: 10,
            special: false,
            values: Vec::new(),
        }],
        ..ProgramBundle::default()
    };
    let mut empty_value = no_value.clone();
    empty_value.initial_variables[0].value = Some(crate::InitialValue::String(String::new()));
    assert_ne!(
        super::program_bundle_id(&no_value),
        super::program_bundle_id(&empty_value)
    );

    let mut different_template = no_value.clone();
    different_template.character_templates[0].no = 2;
    assert_ne!(
        super::program_bundle_id(&no_value),
        super::program_bundle_id(&different_template)
    );

    let mut explicit_scalar = no_value.clone();
    explicit_scalar.initial_variables[0].dimensions = Some(Vec::new());
    assert_ne!(
        super::program_bundle_id(&explicit_scalar),
        super::program_bundle_id(&no_value)
    );
}

#[test]
fn semantic_config_flags_change_the_program_id() {
    let bundle = crate::ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "identity.erb".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..crate::ProgramBundle::default()
    };
    let baseline = super::program_bundle_id(&bundle);
    let mut changed = bundle.clone();
    changed.project_config = Some(crate::ProjectConfig {
        varsize_erd: true,
        ..crate::ProjectConfig::default()
    });
    assert_ne!(baseline, super::program_bundle_id(&changed));
    changed.project_config = Some(crate::ProjectConfig {
        sp_characters: true,
        ..crate::ProjectConfig::default()
    });
    assert_ne!(baseline, super::program_bundle_id(&changed));
    changed.project_config = Some(crate::ProjectConfig {
        font_name: "Brera Mono".into(),
        foreground_color: 0x010203,
        ..crate::ProjectConfig::default()
    });
    assert_ne!(baseline, super::program_bundle_id(&changed));
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("WindowY".into(), crate::ProjectConfigValue::Int(720));
    changed.project_config = Some(config);
    assert_ne!(baseline, super::program_bundle_id(&changed));
    changed.project_config = bundle.project_config.clone();
    changed.gamebase_version_defined = true;
    assert_ne!(baseline, super::program_bundle_id(&changed));
}

#[test]
fn filename_sort_setting_controls_source_order_and_bundle_identity() {
    let sources = vec![
        ProgramSource {
            path: "ERB/Z.ERB".into(),
            text: "@Z\nRETURN\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "ERB/A.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        },
    ];
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("SortWithFilename".into(), crate::ProjectConfigValue::Int(1));
    let sorted = ProgramBundle {
        project_config: Some(config.clone()),
        sources: sources.clone(),
        ..ProgramBundle::default()
    };
    let mut reversed = sorted.clone();
    reversed.sources.reverse();
    assert_eq!(
        super::program_bundle_id(&sorted),
        super::program_bundle_id(&reversed)
    );
    let program = crate::compile_bundle(sorted).expect("compile sorted sources");
    assert_eq!(program.sources, ["ERB/A.ERB", "ERB/Z.ERB"]);
    assert_eq!(program.source_order, vec![1, 0]);

    config
        .runtime_values
        .insert("SortWithFilename".into(), crate::ProjectConfigValue::Int(0));
    let unsorted = ProgramBundle {
        project_config: Some(config),
        sources,
        ..ProgramBundle::default()
    };
    let mut reordered = unsorted.clone();
    reordered.sources.reverse();
    assert_ne!(
        super::program_bundle_id(&unsorted),
        super::program_bundle_id(&reordered)
    );
    let program = crate::compile_bundle(unsorted).expect("compile source enumeration");
    assert_eq!(program.sources, ["ERB/Z.ERB", "ERB/A.ERB"]);
    assert_eq!(program.source_order, vec![0, 1]);
}

#[test]
fn event_dispatch_follows_source_plan_filename_policy() {
    let sources = vec![
        ProgramSource {
            path: "ERB/z/EV.ERB".into(),
            text: "@EVENTFIRST\nPRINTL Z\nRETURN\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "ERB/A/EV.ERB".into(),
            text: "@EVENTFIRST\nPRINTL A\nRETURN\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "ERB/m/PRI.ERB".into(),
            text: "@EVENTFIRST\n#PRI\nPRINTL P\nRETURN\n".into(),
            layer: 0,
        },
        ProgramSource {
            path: "ERB/n/LATER.ERB".into(),
            text: "@EVENTFIRST\n#LATER\nPRINTL L\nRETURN\n".into(),
            layer: 0,
        },
    ];
    let event_sources = |program: &crate::Program| {
        program.dispatch_chains[program.function_id("EVENTFIRST").unwrap() as usize]
            .iter()
            .map(|id| {
                program
                    .function(*id)
                    .map(|function| program.sources[function.source as usize].clone())
            })
            .collect::<Vec<_>>()
    };

    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("SortWithFilename".into(), crate::ProjectConfigValue::Int(0));
    let unsorted = compile_bundle(ProgramBundle {
        project_config: Some(config.clone()),
        sources: sources.clone(),
        ..ProgramBundle::default()
    })
    .expect("compile source enumeration");
    assert_eq!(
        event_sources(&unsorted),
        vec![
            Some("ERB/m/PRI.ERB".to_owned()),
            None,
            Some("ERB/z/EV.ERB".to_owned()),
            Some("ERB/A/EV.ERB".to_owned()),
            None,
            Some("ERB/n/LATER.ERB".to_owned())
        ]
    );

    config
        .runtime_values
        .insert("SortWithFilename".into(), crate::ProjectConfigValue::Int(1));
    let sorted = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources,
        ..ProgramBundle::default()
    })
    .expect("compile sorted sources");
    assert_eq!(
        event_sources(&sorted),
        vec![
            Some("ERB/m/PRI.ERB".to_owned()),
            None,
            Some("ERB/A/EV.ERB".to_owned()),
            Some("ERB/z/EV.ERB".to_owned()),
            None,
            Some("ERB/n/LATER.ERB".to_owned())
        ]
    );
}

#[test]
fn compiles_empty_string_assignments_and_spaced_local_indices() {
    super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "assignment.erb".into(),
            text: "#DIMS TEXT\n@SYSTEM_TITLE\nTEXT =\nLOCALS:0 =\nLOCAL : 901 = 1000\nRETURN\n"
                .into(),
            layer: 0,
        }])
        .expect("compile EmuEE assignment forms");
}

#[test]
fn compiles_legacy_comma_string_assignment_and_indexed_datatable_target() {
    super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "legacy-targets.erb".into(),
            text: "#DIMS XML, 2\n@SYSTEM_TITLE\nLOCALS:98 ,= %CALLNAME:(CFLAG:69:TARGET_NAME)%\nDT_TOXML @\"db\", XML:0\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("compile legacy string and indexed DataTable targets");
}

#[test]
fn accepts_brace_delimited_if_continuation() {
    super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "braced-if.erb".into(),
            text: "@SYSTEM_TITLE\n{\nIF 1\n && 1\n }\nPRINTL yes\nENDIF\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("compile brace-delimited IF continuation");
}

#[test]
fn compiles_form_ternaries_as_function_arguments() {
    super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "form-argument.erb".into(),
            text:
                "@TARGET, ARGS\nRETURN\n@SYSTEM_TITLE\nCALL TARGET, \\@(1) ? yes, comma # no, comma\\@\nRETURN\n"
                    .into(),
            layer: 0,
        }])
        .expect("compile form ternary argument");
}

#[test]
fn uses_standard_string_variable_types_for_raw_and_empty_assignments() {
    super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "standard-strings.erb".into(),
            text: "@SYSTEM_TITLE\nRESULTS:0 = 'quoted words' remain literal\nNICKNAME =\nSTR:0 = raw form\nSTR:1 = \"quoted\" remains literal\nSTR:2 = \"quoted literal\"\nSTR:3 '= SUBSTRINGU(\"abc\", 1)\nRETURN\n"
                .into(),
            layer: 0,
        }])
        .expect("compile standard string assignments");
}

#[test]
fn compiles_nested_text_forms_and_dynamic_call_arguments() {
    super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![
            crate::ProgramSource {
                path: "macros.erh".into(),
                text: "#DEFINE FORMAT_NAME RENDER_TEXT(CALLNAME:TARGET,\"suffix\")\n".into(),
                layer: 0,
            },
            crate::ProgramSource {
                path: "nested-forms.erb".into(),
                text: "#DIMS _FUNCNAME\n#DIMS _DIC_PAIRS, 2\n#DIM _CNT\n#DIM _DIC_INDEX_OPEN\n\
                   @TEXTR(ARGS)\n#FUNCTIONS\nRETURNF ARGS\n\
                   @RENDER_TEXT(ARGS, ARGS:1)\n#FUNCTIONS\nRETURNF ARGS\n\
                   @OUTPUT_TEXT(ARGS, ARGS:1)\nRETURN\n\
                   @SYSTEM_TITLE\n\
                   {\nPRINTFORML (@%TEXTR(\"alpha/%FORMAT_NAME% beta/gamma/delta\")%)\n}\n\
                   CALL OUTPUT_TEXT,@\"%TEXTR(\"first, %FORMAT_NAME% second./third text.\")%\",\"L\"\n\
                   CALLFORM %_FUNCNAME%, SUBSTRINGU(_DIC_PAIRS:_CNT, 0, _DIC_INDEX_OPEN), SUBSTRINGU(_DIC_PAIRS:_CNT, _DIC_INDEX_OPEN + 1, STRLENSU(_DIC_PAIRS:_CNT) - (_DIC_INDEX_OPEN + 1) -1)\n\
                   RETURN\n"
                    .into(),
                layer: 0,
            },
        ])
        .expect("nested form calls");
}

#[test]
fn compiles_single_quoted_nested_form_boundaries() {
    super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "single-quoted-form.erb".into(),
            text: "@SYSTEM_TITLE\nPRINTFORML %@'a\\%b'%\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("single-quoted nested form");
}

#[test]
fn compiles_multiline_data_table_rows_with_a_continuation_comma() {
    super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "multiline-data-table.erb".into(),
            text: "@SYSTEM_TITLE\n{\nDT_ROW_ADD \"tips\",\n \"name\", \"value\",\n}\nRETURN\n"
                .into(),
            layer: 0,
        }])
        .expect("compile multiline DataTable row");
}

#[test]
fn distinguishes_data_table_pair_separators_from_null_values() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/DT_TRAILING.ERB".into(),
            text: "@SYSTEM_TITLE\nRESULT = DT_ROW_ADD(\"db\", \"name\", \"value\",)\nRESULT = DT_ROW_ADD(\"db\", \"nullable\",)\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile DataTable trailing separator and null value");

    assert!(
        program.skipped_functions.is_empty(),
        "skipped: {:?}",
        program.skipped_functions
    );
    assert_eq!(program.compile_approximations.len(), 1);
    assert_eq!(program.compile_approximations[0].builtin, "DT_ROW_ADD");
    assert_eq!(
        program.compile_approximations[0].reason,
        "translator-trailing-expression-separator"
    );
}

#[test]
fn accepts_translator_trailing_separators_in_assignments_and_array_commands() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TRAILING_COMMANDS.ERB".into(),
            text: "#DIM VALUES, 4\n@SYSTEM_TITLE\nVALUES:0 = 127,\nARRAYREMOVE VALUES, 0, 1,\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile translated trailing command separators");
    assert!(program.skipped_functions.is_empty());
    assert_eq!(
        program
            .compile_approximations
            .iter()
            .filter(|event| event.reason == "translator-trailing-expression-separator")
            .count(),
        2,
    );
}

#[test]
fn accepts_parenthesized_variable_targets() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/PAREN_TARGET.ERB".into(),
            text: "#DIM VALUE\n@SYSTEM_TITLE\nFOR (VALUE), 0, 1\nTIMES (VALUE), 2\nNEXT\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile parenthesized variable targets");
    assert!(program.skipped_functions.is_empty());
    assert_eq!(
        program
            .compile_approximations
            .iter()
            .filter(|event| event.reason == "translator-parenthesized-variable-target")
            .count(),
        2,
    );
}

#[test]
fn accepts_times_whitespace_separator_with_dynamic_index() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TIMES_SEPARATOR.ERB".into(),
            text: "#DIM VALUES, 2\n#DIM INDEX\n@SYSTEM_TITLE\nTIMES VALUES,INDEX 1.25\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile whitespace-separated TIMES factor");
    assert!(program.skipped_functions.is_empty());
    assert!(
        program
            .compile_approximations
            .iter()
            .any(|event| { event.reason == "translator-times-whitespace-separator" })
    );
}

#[test]
fn compiles_nested_local_array_index_in_character_variable() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_index_names(vec![crate::IndexName {
            variable: "TALENT".into(),
            dimension: 0,
            name: "DEAD_FLAG".into(),
            index: 3,
            source: "Talent.csv".into(),
        }, crate::IndexName {
            variable: "TALENT".into(),
            dimension: 0,
            name: "GROUP_ID".into(),
            index: 167,
            source: "Talent.csv".into(),
        }])
        .compile(vec![crate::ProgramSource {
            path: "nested-index.erb".into(),
            text: "@SYSTEM_TITLE\n#DIM GROUP_ID, 10, 3\n#DIM COUNT\nFOR LOCAL, 0, COUNT\nIF GROUP_ID:LOCAL:0 == MASTER||TALENT:(GROUP_ID:LOCAL:0):DEAD_FLAG\nCONTINUE\nENDIF\nNEXT\nRETURN\n"
                .into(),
            layer: 0,
        }])
        .expect("nested local array index");
    assert!(program.skipped_functions.is_empty());
}

#[test]
fn isolates_parser_and_compiler_errors_by_function() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/ISOLATION.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL BROKEN\nRETURN\n@PARSE_BROKEN\n#NOTREAL value\n@BROKEN\nNOT_A_COMMAND\n@WORKS\nPRINTL ok\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid functions must not reject the project");

    assert_eq!(
        program.skipped_functions.len(),
        2,
        "skipped: {:?}",
        program
            .skipped_functions
            .iter()
            .map(|function| (&function.name, &function.diagnostics))
            .collect::<Vec<_>>()
    );
    assert!(
        program
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity == crate::Severity::Warning)
    );
    assert!(
        program
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "W_FUNCTION_SKIPPED")
    );
    assert!(program.function_id("PARSE_BROKEN").is_none());
    assert!(program.function_id("BROKEN").is_none());
    assert!(program.function_id("WORKS").is_some());
    let broken = program
        .functions
        .iter()
        .find(|function| function.name == "BROKEN")
        .expect("compiler-invalid function keeps a stable slot");
    assert!(!broken.callable);
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::Call { function, .. } if *function == broken.id
    )));
}

#[test]
fn function_skip_warning_is_not_repeated_by_the_body_pass() {
    let mut config = crate::ProjectConfig::default();
    config.runtime_values.insert(
        "SystemAllowFullSpace".into(),
        crate::ProjectConfigValue::Int(0),
    );
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/ISOLATION.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL BROKEN\nRETURN\n@BROKEN\nRESULT　= 1\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("function-local parser errors remain isolated");
    assert_eq!(program.skipped_functions.len(), 1);
    assert_eq!(
        program
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "W_FUNCTION_SKIPPED")
            .count(),
        1,
        "{:?}",
        program.diagnostics
    );
    assert!(
        program.skipped_functions[0]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_FULLWIDTH_SPACE")
    );
}

#[test]
fn compatibility_error_line_recovers_fullwidth_body_without_relaxing_declarations() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("CompatiErrorLine".into(), crate::ProjectConfigValue::Int(1));
    config.runtime_values.insert(
        "SystemAllowFullSpace".into(),
        crate::ProjectConfigValue::Int(0),
    );
    let body = compile_bundle(ProgramBundle {
        project_config: Some(config.clone()),
        sources: vec![ProgramSource {
            path: "ERB/BODY.ERB".into(),
            text: "#DIM VALUE\n@SYSTEM_TITLE\nSIF 0\nVALUE = 1　2\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("full-width executable lines are recoverable");
    let function = body
        .function(body.function_id("SYSTEM_TITLE").unwrap())
        .unwrap();
    assert!(function.callable);
    assert!(body.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::Fault(value) if value.code == "E_FULLWIDTH_SPACE"
    )));

    let declaration = compile_bundle(ProgramBundle {
        project_config: Some(config.clone()),
        sources: vec![ProgramSource {
            path: "ERB/DECL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM BAD　2\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("invalid local declarations remain isolated");
    assert!(declaration.function_id("SYSTEM_TITLE").is_none());
    assert!(
        declaration
            .skipped_functions
            .iter()
            .flat_map(|function| &function.diagnostics)
            .any(|diagnostic| diagnostic.code == "E_FULLWIDTH_SPACE")
    );

    let label = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/LABEL.ERB".into(),
            text: "@SYSTEM_TITLE\n$BAD　LABEL\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("full-width labels remain isolated");
    assert!(label.function_id("SYSTEM_TITLE").is_none());
    assert!(
        label
            .skipped_functions
            .iter()
            .flat_map(|function| &function.diagnostics)
            .any(|diagnostic| diagnostic.code == "E_FULLWIDTH_SPACE")
    );
}

#[test]
fn keeps_global_parser_errors_fatal() {
    let errors = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/GLOBAL.ERB".into(),
            text: "#FUNCTION\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect_err("global parser errors remain fatal");
    assert!(
        errors
            .iter()
            .any(|diagnostic| diagnostic.code == "E_DIRECTIVE_SCOPE")
    );
}

#[test]
fn excludes_invalid_event_handlers_from_dispatch_chains() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/EVENT.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nPRINTL good\nRETURN\n@EVENTFIRST\n#LATER\nNOT_A_COMMAND\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("one invalid event handler must be isolated");
    let event = program
        .function_id("EVENTFIRST")
        .expect("valid event handler");
    assert_eq!(program.dispatch_chains[event as usize], [event]);
}

#[test]
fn callevent_redirects_an_invalid_representative_to_a_valid_handler() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/EVENT.ERB".into(),
            text: "@SYSTEM_TITLE\nCALLEVENT EVENTFIRST\nRETURN\n@EVENTFIRST\nNOT_A_COMMAND\n@EVENTFIRST\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("valid event handler remains callable");
    let event = program
        .function_id("EVENTFIRST")
        .expect("valid event handler");
    assert_eq!(program.dispatch_chains[event as usize], [event]);
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::CallEvent { function, .. } if *function == event
    )));
}

#[test]
fn callevent_uses_non_expanding_case_mapping() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(1));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/EVENT.ERB".into(),
            text: "@SYSTEM_TITLE\nCALLEVENT EVENTF\u{131}RST\nRETURN\n@EVENTFIRST\nPRINTL reached\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("dotless event name");
    assert!(!program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::CallEvent { .. }
    )));
}

#[test]
fn begin_redirects_an_invalid_representative_to_a_valid_handler() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/EVENT.ERB".into(),
            text: "@SYSTEM_TITLE\nBEGIN FIRST\nRETURN\n@EVENTFIRST\nNOT_A_COMMAND\n@EVENTFIRST\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("valid event handler remains callable");
    let event = program
        .function_id("EVENTFIRST")
        .expect("valid event handler");
    assert_eq!(program.dispatch_chains[event as usize], [event]);
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::Begin { function, .. } if *function == event
    )));
}

#[test]
fn verifier_isolation_redirects_event_callers_to_a_valid_handler() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/EVENT.ERB".into(),
            text: "@SYSTEM_TITLE\nCALLEVENT EVENTFIRST\nRETURN\n@EVENTFIRST\nCALL TARGET(1)\nRETURN\n@EVENTFIRST\nRETURN\n@TARGET(DATA)\n#DIM REF DATA\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("verifier excludes only the invalid event handler");
    let event = program
        .function_id("EVENTFIRST")
        .expect("valid event handler");
    assert_eq!(program.dispatch_chains[event as usize], [event]);
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "EVENTFIRST"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_VERIFY_CALL_REF_VARIABLE")
    }));
    assert!(program.code.iter().any(|instruction| matches!(
        instruction.untracked(),
        crate::Instruction::CallEvent { function, .. } if *function == event
    )));
}

#[test]
fn isolates_verifier_errors_by_function() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/VERIFY_ISOLATION.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTL ready\nRETURN\n@BROKEN\nCALL TARGET(1)\nRETURN\n@TARGET(DATA)\n#DIM REF DATA\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("verifier errors must only exclude their function");

    let broken = program
        .functions
        .iter()
        .find(|function| function.name == "BROKEN")
        .expect("broken function retains its symbol slot");
    assert!(!broken.callable);
    assert!(program.function_id("SYSTEM_TITLE").is_some());
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "BROKEN"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_VERIFY_CALL_REF_VARIABLE")
    }));
    assert!(crate::verify_program(&program).is_empty());
}

#[test]
fn accepts_compatibility_expression_rules() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/COMPAT.ERB".into(),
            text: "@SYSTEM_TITLE\nVALUE = 9\nSIF 1,\nTIMES VALUE, 2 + 1 / 2\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compatibility syntax");
    assert_eq!(program.compile_approximations.len(), 2);
    assert!(
        program
            .compile_approximations
            .iter()
            .any(|event| { event.reason == "translator-trailing-expression-separator" })
    );
    assert!(
        program
            .compile_approximations
            .iter()
            .any(|event| { event.reason == "patched-runtime-dynamic-times-ratio" })
    );
}

#[test]
fn parses_unresolved_rename_inside_nested_builtin_index() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/RENAME_INDEX.ERB".into(),
            text: "@SYSTEM_TITLE\nSIF !RAND:(1 + (2 * CHECK([[OLD(NAME)]])))\nRETURN\n@CHECK(VALUE)\n#FUNCTION\nRETURNF VALUE\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("nested rename expression");
    assert!(program.function_id("SYSTEM_TITLE").is_some());
    assert!(program.skipped_functions.is_empty());
}

#[test]
fn compile_session_reports_monotonic_body_release() {
    let bundle = ProgramBundle {
        sources: vec![
            ProgramSource {
                path: "ERH/GLOBAL.ERH".into(),
                text: "#DIM VALUE\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/TITLE.ERB".into(),
                text: "@SYSTEM_TITLE\nRETURN\n".into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    };
    let mut progress = Vec::new();
    let program = crate::CompileSession::new(bundle)
        .run(|event| progress.push(event))
        .expect("compile session");
    let bodies = progress
        .iter()
        .filter(|event| event.phase == crate::CompilePhase::Bodies)
        .collect::<Vec<_>>();
    assert_eq!(bodies.len(), 2);
    assert!(bodies.windows(2).all(|pair| {
        pair[0].retained_source_bytes >= pair[1].retained_source_bytes
            && pair[0].completed < pair[1].completed
    }));
    assert_eq!(bodies.last().unwrap().retained_source_bytes, 0);
    assert_eq!(program.compile_stats.source_count, 2);
    assert_eq!(program.compile_stats.callable_functions, 1);
}

#[test]
fn compile_provider_progress_reports_sources_retained_by_provider() {
    let main = "@SYSTEM_TITLE\nRETURN\n";
    let shadow = "; omitted companion\n";
    let config = crate::ProjectConfig {
        use_lazy_loading: true,
        ..Default::default()
    };
    let bundle = ProgramBundle {
        project_config: Some(config),
        sources: vec![
            ProgramSource {
                path: "MAIN.ERB".into(),
                text: main.into(),
                layer: 0,
            },
            ProgramSource {
                path: "MAIN_T.ERB".into(),
                text: shadow.into(),
                layer: 0,
            },
        ],
        ..ProgramBundle::default()
    };
    let mut events = Vec::new();
    crate::CompileSession::new(bundle)
        .run(|event| events.push(event))
        .unwrap();
    assert_eq!(
        events.first().unwrap().retained_source_bytes,
        (main.len() + shadow.len()) as u64
    );
    let last_body = events
        .iter()
        .rfind(|event| event.phase == crate::CompilePhase::Bodies)
        .unwrap();
    assert_eq!(last_body.retained_source_bytes, shadow.len() as u64);
}

#[test]
fn streamed_compile_progress_tracks_remaining_source_bytes() {
    let texts = ["@SYSTEM_TITLE\nRETURN\n", "@B\nRETURN\n", "@C\nRETURN\n"];
    let descriptors = texts
        .iter()
        .enumerate()
        .map(|(index, text)| CompileSourceDescriptor {
            path: format!("{index}.ERB"),
            layer: 0,
            bytes: text.len() as u64,
        })
        .collect();
    let mut session =
        CompileSession::new_with_source_descriptors(ProgramBundle::default(), descriptors).unwrap();
    let mut events = Vec::new();
    loop {
        let request = session.next_source_request().unwrap();
        events.extend(session.drain_progress());
        let Some(request) = request else { break };
        session
            .supply_source(request.index, texts[request.index])
            .unwrap();
    }
    session.run(|event| events.push(event)).unwrap();
    let retained = events
        .iter()
        .filter(|event| event.phase == crate::CompilePhase::Bodies)
        .map(|event| event.retained_source_bytes)
        .collect::<Vec<_>>();
    assert_eq!(
        retained,
        [
            (texts[1].len() + texts[2].len()) as u64,
            texts[2].len() as u64,
            0
        ]
    );
}

#[test]
fn implicit_parameter_defaults_follow_emuera_target_eligibility() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(0));
    config.runtime_values.insert(
        "CompatiFuncArgOptional".into(),
        crate::ProjectConfigValue::Int(0),
    );
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/PARAMETERS.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL BUILTINS\nCALL PRIVATE\nCALL PRIVATE_INIT\nCALL EXPLICIT\nCALL EXPLICIT_EMPTY\nRETURN\n\
                   @BUILTINS, ARG:0, ARGS:0\nRETURN\n\
                   @PRIVATE, VALUE, LABEL\n#DIM VALUE\n#DIMS LABEL\nRETURN\n\
                   @PRIVATE_INIT, VALUE\n#DIM VALUE = 9\nRETURN\n\
                   @EXPLICIT, ARG:0 = 7, ARGS:0 = \"ready\"\nRETURN\n\
                   @EXPLICIT_EMPTY, ARG:0 =, ARGS:0 =\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("eligible omitted arguments compile when compatibility is disabled");
    assert!(program.skipped_functions.is_empty());

    let parameter = |function: &str, index: usize| {
        let id = program.function_id(function).expect("function");
        &program.functions[id as usize].parameters[index]
    };
    assert!(matches!(
        parameter("BUILTINS", 0).default.as_deref(),
        Some([crate::ExprOp::Int(0)])
    ));
    let Some([crate::ExprOp::String(empty)]) = parameter("BUILTINS", 1).default.as_deref() else {
        panic!("ARGS should have an empty-string default")
    };
    assert_eq!(program.strings[*empty as usize], "");
    assert!(matches!(
        parameter("PRIVATE", 0).default.as_deref(),
        Some([crate::ExprOp::Int(0)])
    ));
    let Some([crate::ExprOp::String(empty)]) = parameter("PRIVATE", 1).default.as_deref() else {
        panic!("private string parameter should default to an empty string")
    };
    assert_eq!(program.strings[*empty as usize], "");
    let initialized_parameter = parameter("PRIVATE_INIT", 0);
    assert!(matches!(
        initialized_parameter.default.as_deref(),
        Some([crate::ExprOp::Int(0)])
    ));
    assert!(matches!(
        program.variable_layouts[initialized_parameter.target.variable as usize]
            .initial_values
            .as_slice(),
        [value] if matches!(value.as_slice(), [crate::ExprOp::Int(9)])
    ));
    assert!(matches!(
        parameter("EXPLICIT", 0).default.as_deref(),
        Some([crate::ExprOp::Int(7)])
    ));
    let Some([crate::ExprOp::String(ready)]) = parameter("EXPLICIT", 1).default.as_deref() else {
        panic!("explicit string default should be preserved")
    };
    assert_eq!(program.strings[*ready as usize], "ready");
    assert!(matches!(
        parameter("EXPLICIT_EMPTY", 0).default.as_deref(),
        Some([crate::ExprOp::Int(0)])
    ));
    let Some([crate::ExprOp::String(empty)]) = parameter("EXPLICIT_EMPTY", 1).default.as_deref()
    else {
        panic!("empty ARGS default should be an empty string")
    };
    assert_eq!(program.strings[*empty as usize], "");
}

#[test]
fn parameter_defaults_resolve_string_function_returns() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/PARAMETER_FUNCTION.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL ENTRY\nRETURN\n@ENTRY, ARGS:0 = GET_TEXT()\nRETURN\n@GET_TEXT\n#FUNCTIONS\nRETURNF \"ready\"\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("string function default compiles");
    assert!(program.skipped_functions.is_empty());
    let entry = program.function_id("ENTRY").expect("entry");
    let parameter = &program.functions[entry as usize].parameters[0];
    assert!(matches!(
        parameter.default.as_deref(),
        Some([crate::ExprOp::Function(function)]) if function.function == program.function_id("GET_TEXT").unwrap()
    ));
}

#[test]
fn implicit_defaults_do_not_make_global_or_reference_parameters_optional() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/PARAMETER_ELIGIBILITY.ERB".into(),
            text: "#DIM GLOBAL VALUE\n@SYSTEM_TITLE\nCALL REFERENCE\nCALL GLOBAL\nCALL SCRATCH\nRETURN\n\
                   @REFERENCE, SOURCE\n#DIM REF SOURCE\nRETURN\n\
                   @GLOBAL, VALUE\nRETURN\n@SCRATCH, LOCAL, LOCALS\nRETURN\n"
                .into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("ineligible omissions isolate the caller");
    let caller = program
        .skipped_functions
        .iter()
        .find(|function| function.name == "SYSTEM_TITLE")
        .expect("omitted arguments should be reported");
    assert!(
        caller
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.code == "E_VERIFY_CALL_REF_REQUIRED" })
    );
    assert!(
        caller
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.code == "E_VERIFY_CALL_ARG_OMITTED" })
    );
    for name in ["REFERENCE", "GLOBAL", "SCRATCH"] {
        let id = program.function_id(name).expect("function");
        assert!(
            program.functions[id as usize]
                .parameters
                .iter()
                .all(|parameter| parameter.default.is_none())
        );
    }
}

#[test]
fn case_sensitive_lowercase_arg_is_not_the_builtin_argument_array() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(0));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource {
            path: "ERB/PARAMETER_CASE.ERB".into(),
            text: "@SYSTEM_TITLE\nCALL LOWER\nRETURN\n@LOWER, arg\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("unknown lowercase argument remains strict");
    assert!(program.skipped_functions.iter().any(|function| {
        function.name == "SYSTEM_TITLE"
            && function
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_VERIFY_CALL_ARG_OMITTED")
    }));
    let lower = program.function_id("LOWER").expect("function");
    assert!(
        program.functions[lower as usize].parameters[0]
            .default
            .is_none()
    );
}

#[test]
fn omitted_integer_commands_use_reference_zero_defaults() {
    for command in [
        "PRINT_ABL",
        "PRINT_TALENT",
        "PRINT_MARK",
        "PRINT_EXP",
        "PRINT_PALAM",
        "CUPCHECK",
        "LOADDATA",
        "REDRAW",
        "CALLTRAIN",
        "DOTRAIN",
        "RESET_STAIN",
        "FORCEKANA",
        "SKIPDISP",
        "CLEARLINE",
    ] {
        let program = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "TEST.ERB".into(),
                text: format!("@SYSTEM_TITLE\n{command}\nRETURN\n"),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile omitted integer fixture");
        assert!(
            program.skipped_functions.is_empty(),
            "{command}: {:?}",
            program.skipped_functions
        );
        assert!(
            program
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "W_ARGUMENT_DEFAULT"),
            "{command}"
        );
    }
}

#[test]
fn return_interior_holes_are_not_silently_compacted() {
    for flag in [0, 1] {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "CompatiErrorLine".into(),
            crate::ProjectConfigValue::Int(flag),
        );
        let compile = |argument: &str| {
            compile_bundle(ProgramBundle {
                project_config: Some(config.clone()),
                sources: vec![ProgramSource {
                    path: "TEST.ERB".into(),
                    text: format!("@SYSTEM_TITLE\nSIF 0\nRETURN {argument}\nRETURN\n"),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile return fixture")
        };
        let invalid = compile("1,,3");
        if flag == 0 {
            assert_eq!(
                invalid.skipped_functions[0].diagnostics[0].code,
                "E_RETURN_ARGS"
            );
        } else {
            assert!(invalid.skipped_functions.is_empty());
            assert!(invalid.code.iter().any(|instruction| matches!(instruction.untracked(), crate::Instruction::Fault(fault) if fault.code == "E_RETURN_ARGS")));
        }
        for valid in ["1,3", "1,", ""] {
            assert!(compile(valid).skipped_functions.is_empty(), "{valid:?}");
        }
    }
}

#[test]
fn fullwidth_control_lines_preserve_recoverable_structure() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("CompatiErrorLine".into(), crate::ProjectConfigValue::Int(1));
    config.runtime_values.insert(
        "SystemAllowFullSpace".into(),
        crate::ProjectConfigValue::Int(0),
    );
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource { path: "TEST.ERB".into(), text: "@SYSTEM_TITLE\nSIF 0\nIF　1\nPRINTL skipped\nENDIF\nSELECTCASE 1\nCASE　1\nPRINTL bad\nCASE 1\nPRINTL good\nENDSELECT\nRETURN\n".into(), layer: 0 }],
        ..ProgramBundle::default()
    }).expect("fullwidth control fixture");
    assert!(
        program.skipped_functions.is_empty(),
        "{:?}",
        program.skipped_functions
    );
    assert!(program.code.iter().any(|instruction| matches!(instruction.untracked(), crate::Instruction::Fault(fault) if fault.code == "E_FULLWIDTH_SPACE")));
    let dispatch = program
        .code
        .iter()
        .find_map(|instruction| match instruction.untracked() {
            crate::Instruction::SelectDispatch(value) => Some(value),
            _ => None,
        })
        .unwrap();
    assert!(
        dispatch.integers.is_empty(),
        "invalid CASE cannot enter static dispatch"
    );
}

#[test]
fn compatibility_case_type_mismatch_keeps_valid_fallback() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("CompatiErrorLine".into(), crate::ProjectConfigValue::Int(1));
    let program = compile_bundle(ProgramBundle {
        project_config: Some(config),
        sources: vec![ProgramSource { path: "TEST.ERB".into(), text: "@SYSTEM_TITLE\nSELECTCASE 0\nCASE \"bad\"\nPRINTL bad\nCASEELSE\nPRINTL good\nENDSELECT\nRETURN\n".into(), layer: 0 }],
        ..ProgramBundle::default()
    }).expect("case mismatch fixture");
    assert!(
        program.skipped_functions.is_empty(),
        "{:?}",
        program.skipped_functions
    );
    assert!(
        program
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "W_COMPAT_ERROR_LINE")
    );
}

#[test]
fn translation_sensitive_constant_lengths_preserve_argument_context() {
    let cases = [
        (r#"STRLENSU(@"a%"foo"%z")"#, 8, false),
        (r#"STRLENSU("foo" + "x")"#, 7, false),
        (r#"STRLENSU("foo")"#, 6, false),
        (r#"STRLENSU(S)"#, 6, false),
        (r#"STRLENSU(@"a%"foo"%z")"#, 3, true),
        (r#"STRLENSU(@"a%"foo3LV"%z")"#, 11, false),
        (r#"STRLENSU(@"a%"foo３LV"%z")"#, 11, false),
    ];
    for (expression, expected, chained) in cases {
        let mut all = vec![("foo".into(), "foobar".into())];
        if chained {
            all.push(("foobar".into(), "Q".into()));
        }
        let translations = crate::TranslationTables {
            tables: [
                ("Abl".into(), vec![("unused".into(), "x".into())]),
                ("ALL".into(), all),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let source = format!(
            "#DIMS CONST S = \"foo\"\n#DIM CONST C = {expression}\n#DIM ITEMS, C\n@SYSTEM_TITLE\nRETURN\n"
        );
        let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
            .with_translations(translations)
            .compile(vec![crate::ProgramSource {
                path: "context.erb".into(),
                text: source,
                layer: 0,
            }])
            .unwrap_or_else(|errors| panic!("{expression}: {errors:?}"));
        let index = program
            .variables
            .iter()
            .position(|name| name == "ITEMS")
            .unwrap();
        assert_eq!(
            program.variable_layouts[index].dimensions[0], expected,
            "{expression}"
        );
        let index = program
            .variables
            .iter()
            .position(|name| name == "C")
            .unwrap();
        assert!(
            program.variable_layouts[index].initial_values[0]
                .iter()
                .any(|op| matches!(op, crate::ExprOp::Builtin(_))),
            "{expression}"
        );
    }
}

#[test]
fn translation_history_dependent_constant_is_not_guessed() {
    let translations = crate::TranslationTables {
        tables: [
            ("Abl".into(), vec![("foo".into(), "other".into())]),
            ("ALL".into(), vec![("foo".into(), "foobar".into())]),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let initializer = r#"#DIM CONST C = STRLENSU(@"a%"foo3LV"%z")"#;
    let compile = |source: String| {
        super::Compiler::new(crate::CompatibilityProfile::EmuEe)
            .with_translations(translations.clone())
            .compile(vec![crate::ProgramSource {
                path: "context.erb".into(),
                text: source,
                layer: 0,
            }])
    };
    let program = compile(format!("{initializer}\n@SYSTEM_TITLE\nRETURN\n")).unwrap();
    let index = program
        .variables
        .iter()
        .position(|name| name == "C")
        .unwrap();
    assert!(
        program.variable_layouts[index].initial_values[0]
            .iter()
            .any(|op| matches!(op, crate::ExprOp::Builtin(_)))
    );
    let errors = compile(format!(
        "{initializer}\n#DIM ITEMS,C\n@SYSTEM_TITLE\nRETURN\n"
    ))
    .unwrap_err();
    assert!(
        errors
            .iter()
            .any(|error| error.code == "E_DECLARATION_DIMENSION")
    );
}

#[test]
fn materializes_forward_translated_constants_in_source_order() {
    let translations = crate::TranslationTables {
        tables: [("ALL".into(), vec![("foo".into(), "foobar".into())])]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_translations(translations)
        .compile(vec![crate::ProgramSource {
            path: "context.erb".into(),
            text: "#DIM CONST C = STRLENSU(S)\n#DIMS CONST T = \"a\" + \"b\"\n#DIMS CONST S = \"fo\" + \"o\"\n#DIM ITEMS, C\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("forward translated constant");
    let items = program
        .variables
        .iter()
        .position(|name| name == "ITEMS")
        .unwrap();
    assert_eq!(program.variable_layouts[items].dimensions, [6]);
    let c = program
        .variables
        .iter()
        .position(|name| name == "C")
        .unwrap();
    let [crate::ExprOp::Builtin(length)] = program.variable_layouts[c].initial_values[0].as_slice()
    else {
        panic!("translation-sensitive initializer must retain its builtin");
    };
    let [crate::ExprOp::LiteralString(foo)] = length.arguments[0].as_slice() else {
        panic!("forward constant must be materialized as a translated read");
    };
    assert_eq!(program.strings[*foo as usize], "foo");
    let ab = program
        .strings
        .iter()
        .position(|value| value == "ab")
        .unwrap();
    assert!(
        ab < *foo as usize,
        "constant strings must be interned in declaration order"
    );
}

#[test]
fn resolves_forward_translated_array_with_constant_index() {
    let translations = crate::TranslationTables {
        tables: [("ALL".into(), vec![("foo".into(), "foobar".into())])]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .with_translations(translations)
        .compile(vec![crate::ProgramSource {
            path: "context.erb".into(),
            text: "#DIM CONST C = STRLENSU(S:INDEX) + STRLENSU(\"foo\")\n#DIMS CONST S, 2 = \"a\", \"b\"\n#DIM CONST INDEX = 1\n#DIM ITEMS, C\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("forward translated array");
    let variable = program
        .variables
        .iter()
        .position(|name| name == "ITEMS")
        .unwrap();
    assert_eq!(program.variable_layouts[variable].dimensions, [7]);
}

#[test]
fn refolds_materialized_utf16_constants() {
    let mut compiler = super::Compiler::new(crate::CompatibilityProfile::EmuEe);
    let id = compiler.strings.intern("d8000061");
    let code = smallvec::smallvec![crate::ExprOp::Builtin(Box::new(crate::BuiltinExpr {
        builtin: crate::builtin_id::STRLENSU,
        arguments: vec![smallvec::smallvec![crate::ExprOp::Utf16String(id)]],
    }))];
    let value = compiler
        .fold_dimension_initializer(&code, &Default::default())
        .unwrap();
    assert!(matches!(
        value,
        Some(super::declaration::DeclarationValue::Integer(2))
    ));
}

#[test]
fn duplicate_declarations_use_winning_dimensions_for_dependencies() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "duplicate.erb".into(),
            text: "#DIM B, 7\n#DIM A, N\n#DIM B, 2\n#DIM C, VARSIZE(\"A\")\n#DIM CONST N = VARSIZE(\"B\")\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("duplicate declarations compile");
    for name in ["A", "B", "C"] {
        let index = program
            .variables
            .iter()
            .position(|value| value == name)
            .unwrap();
        assert_eq!(program.variable_layouts[index].dimensions, [2], "{name}");
    }
}

#[test]
fn superseded_dimensions_do_not_affect_other_initializers() {
    let program = super::Compiler::new(crate::CompatibilityProfile::EmuEe)
        .compile(vec![crate::ProgramSource {
            path: "duplicate-initializer.erb".into(),
            text: "#DIM B, 7\n#DIM A = VARSIZE(\"B\")\n#DIM B, 2\n@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }])
        .expect("duplicate declarations compile");
    let index = program
        .variables
        .iter()
        .position(|name| name == "A")
        .unwrap();
    assert!(matches!(
        program.variable_layouts[index].initial_values[0].as_slice(),
        [crate::ExprOp::Int(2)]
    ));
}

#[test]
fn resolves_local_varsize_name_after_its_dependencies_change() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: "@SYSTEM_TITLE\n#DIM C, VARSIZE(\"A\")\n#DIM A, VARSIZE(NAME)\n#DIMS CONST NAME = NAMES:(VARSIZE(\"D\")-1)\n#DIMS CONST NAMES, 2 = \"B\", \"E\"\n#DIM B, 3\n#DIM E, 7\n#DIM D, VARSIZE(\"F\")\n#DIM F, VARSIZE(\"G\")\n#DIM G, 2\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }).expect("changing local name");
    let function = &program.functions[0];
    for name in ["A", "C"] {
        let index = function
            .local_names
            .iter()
            .position(|value| value == name)
            .unwrap();
        assert_eq!(
            program.variable_layouts[function.local_variables[index] as usize].dimensions,
            [7],
            "{name}"
        );
    }
}

#[test]
fn resolves_dimensions_using_expression_sized_constant_arrays() {
    let declarations = "#DIM CONST C, VARSIZE(\"B\") = 3, 4\n#DIM B, 2\n#DIM A, C:1\n";
    for local in [false, true] {
        let text = if local {
            format!("@SYSTEM_TITLE\n{declarations}RETURN\n")
        } else {
            format!("{declarations}@SYSTEM_TITLE\nRETURN\n")
        };
        let program = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/SIZE.ERB".into(),
                text,
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("constant array dimensions");
        let variable = if local {
            let function = &program.functions[0];
            function.local_variables[function
                .local_names
                .iter()
                .position(|name| name == "A")
                .unwrap()] as usize
        } else {
            program
                .variables
                .iter()
                .position(|name| name == "A")
                .unwrap()
        };
        assert_eq!(
            program.variable_layouts[variable].dimensions,
            [4],
            "local={local}"
        );
    }
}

#[test]
fn resolves_local_varsize_names_in_constant_initializers() {
    let declarations = "#DIM C, SIZECONST\n#DIM CONST SIZECONST = VARSIZE(NAME)\n#DIMS CONST NAME = NAMES:(VARSIZE(\"D\")-1)\n#DIMS CONST NAMES, 2 = \"B\", \"E\"\n#DIM B, 3\n#DIM E, 7\n#DIM D, VARSIZE(\"F\")\n#DIM F, VARSIZE(\"G\")\n#DIM G, 2\n";
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/LOCAL.ERB".into(),
            text: format!(
                "@SYSTEM_TITLE\n{declarations}RETURN\n@OTHER\n{}RETURN\n",
                declarations.replace("#DIM E, 7", "#DIM E, 11")
            ),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("local constant initializer");
    assert!(
        program.skipped_functions.is_empty(),
        "{:?}",
        program.skipped_functions
    );
    for (function, expected) in program.functions.iter().zip([7, 11]) {
        let index = function
            .local_names
            .iter()
            .position(|name| name == "C")
            .unwrap();
        assert_eq!(
            program.variable_layouts[function.local_variables[index] as usize].dimensions,
            [expected]
        );
    }
}

#[test]
fn compatibility_error_line_recovers_body_type_and_arity_errors() {
    let mut config = crate::ProjectConfig::default();
    config
        .runtime_values
        .insert("CompatiErrorLine".into(), crate::ProjectConfigValue::Int(1));
    for (line, expected) in [
        ("PRINTVL ALLSAMES(1, \"x\")", "E_BUILTIN_TYPE"),
        ("PRINTSL 1", "E_PRINT_TYPE"),
        ("RESULT = \"x\"", "E_VERIFY_ASSIGN_TYPE"),
        ("PRINTVL VARSIZE()", "E_BUILTIN_ARITY"),
        ("PRINTVL !\"x\"", "E_VERIFY_INTEGER_OPERAND_TYPE"),
        ("IF \"x\"\nPRINTL bad\nENDIF", "E_VERIFY_CONDITION_TYPE"),
    ] {
        let program = compile_bundle(ProgramBundle {
            project_config: Some(config.clone()),
            sources: vec![ProgramSource {
                path: "TEST.ERB".into(),
                text: format!("@SYSTEM_TITLE\nSIF 0\n{line}\nPRINTL done\nRETURN\n"),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap_or_else(|errors| panic!("{line}: {errors:?}"));
        assert!(
            program.skipped_functions.is_empty(),
            "{line}: {:?}",
            program.skipped_functions
        );
        assert!(program.code.iter().any(|instruction| matches!(instruction.untracked(), crate::Instruction::Fault(fault) if fault.code == expected)), "{line}: {:?}", program.code);
    }
}

#[test]
fn rejects_string_conditions_and_integer_only_operators() {
    for expression in [
        r#"!"x""#,
        r#"+"x""#,
        r#"~"2""#,
        r#"-"3""#,
        r#""x" && 1"#,
        r#"1 && "x""#,
        r#"0 && "x""#,
        r#"1 || "x""#,
        r#""x" ? 7 # 9"#,
    ] {
        let source = format!("@SYSTEM_TITLE\nPRINTVL {expression}\nRETURN\n");
        let program = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "TEST.ERB".into(),
                text: source,
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap();
        assert_eq!(
            program.skipped_functions.len(),
            1,
            "{expression}: {:?}",
            program.diagnostics
        );
        assert!(
            program.skipped_functions[0]
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_VERIFY_INTEGER_OPERAND_TYPE"),
            "{expression}: {:?}",
            program.skipped_functions
        );
    }
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "TEST.ERB".into(),
            text: "#DIMS S\n@SYSTEM_TITLE\nIF S\nPRINTL bad\nENDIF\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert!(
        program.skipped_functions[0]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_VERIFY_CONDITION_TYPE")
    );
    for expression in [r#"!"x""#, r#"0 && "x""#, r#""x" ? 1 # 2"#] {
        let result = compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "TEST.ERB".into(),
                text: format!("#DIM CONST X = {expression}\n@SYSTEM_TITLE\nRETURN\n"),
                layer: 0,
            }],
            ..ProgramBundle::default()
        });
        assert!(result.is_err(), "constant {expression} accepted");
    }
}

#[test]
fn isolates_crossed_control_blocks() {
    let invalid = [
        "REPEAT 1\nIF 1\nREND\nENDIF",
        "SELECTCASE 1\nCASE 1\nIF 1\nENDSELECT\nENDIF",
        "IF 1\nREPEAT 1\nELSE\nREND\nENDIF",
        "TRYCCALL WORK\nIF 1\nCATCH\nENDIF\nENDCATCH",
        "TRYCGOTO $MISSING\nIF 1\nENDCATCH\nENDIF",
    ];
    for flag in [0, 1] {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "CompatiErrorLine".into(),
            crate::ProjectConfigValue::Int(flag),
        );
        for body in invalid {
            let program = compile_bundle(ProgramBundle {
                project_config: Some(config.clone()),
                sources: vec![ProgramSource {
                    path: "TEST.ERB".into(),
                    text: format!("@SYSTEM_TITLE\n{body}\nRETURN\n@WORK\nRETURN\n"),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .unwrap_or_else(|errors| panic!("{body}: {errors:?}"));
            assert!(
                program
                    .skipped_functions
                    .iter()
                    .any(|function| function.name == "SYSTEM_TITLE"
                        && function
                            .diagnostics
                            .iter()
                            .any(|diagnostic| diagnostic.code == "E_CONTROL_NESTING")),
                "{body}: {:?}",
                program.skipped_functions
            );
        }
    }
}

#[test]
fn warns_for_branches_after_else_without_isolating_the_function() {
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nIF 0\nPRINTL then\nELSE\nPRINTL otherwise\nELSE\nPRINTL unreachable\nELSEIF 1\nPRINTL unreachable\nENDIF\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert!(program.skipped_functions.is_empty());
    assert_eq!(
        program
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "W_CONTROL_BRANCH_ORDER")
            .map(|diagnostic| diagnostic.span.line)
            .collect::<Vec<_>>(),
        [6, 8]
    );
}

#[test]
fn accepts_nested_control_blocks_and_try_lists() {
    let source = "@SYSTEM_TITLE\nTRYCALLLIST\nFUNC WORK\nENDFUNC\nIF 1\nTRYCCALL WORK\nREPEAT 1\nCONTINUE\nREND\nCATCH\nSELECTCASE 0\nCASE 0\nPRINTL ok\nENDSELECT\nENDCATCH\nELSE\nPRINTL other\nENDIF\nRETURN\n@WORK\nRETURN\n";
    let program = compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "TEST.ERB".into(),
            text: source.into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .unwrap();
    assert!(
        program.skipped_functions.is_empty(),
        "{:?}",
        program.skipped_functions
    );
    assert!(crate::verify_program(&program).is_empty());
}

#[test]
fn isolates_many_header_errors_once_across_sources() {
    let sources = (0..2)
        .map(|source| {
            let mut text = String::new();
            for index in 0..128 {
                text.push_str(&format!("@BROKEN_{source}_{index}\n#BAD foo\nRETURN\n"));
            }
            ProgramSource {
                path: format!("ERB/{source}.ERB"),
                text,
                layer: 0,
            }
        })
        .collect();
    let program = compile_bundle(ProgramBundle {
        sources,
        ..ProgramBundle::default()
    })
    .unwrap();
    assert_eq!(program.skipped_functions.len(), 256);
    for (index, function) in program.skipped_functions.iter().enumerate() {
        assert_eq!(
            function.source_name,
            format!("BROKEN_{}_{}", index / 128, index % 128)
        );
        assert_eq!(function.span.line, ((index % 128) * 3 + 1) as u32);
        assert_eq!(function.diagnostics.len(), 1);
    }
}
