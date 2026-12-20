use crate::{
    BinaryOp, ExprCompiler, ExprOp, Interner, NameMap, OPERATORS, ResolvedIndexNames, Span,
};

#[test]
fn control_characters_cannot_be_interned_as_identifiers() {
    let mut variables = Interner::default();
    let mut strings = Interner::default();
    let name = "__BRERA_SELECT_0_0\0";
    let error = ExprCompiler::compile(name, &mut variables, &mut strings, Span::default())
        .expect_err("control characters are not valid in variable names");
    assert_eq!(error.code, "E_EXPR_IDENTIFIER");
    assert!(variables.id(name).is_none());
    assert!(
        ExprCompiler::compile_target(name, &mut variables, &mut strings, Span::default()).is_err()
    );
    assert!(variables.id(name).is_none());
    ExprCompiler::compile(
        "\"hello\0world\"",
        &mut variables,
        &mut strings,
        Span::default(),
    )
    .expect("control characters remain valid in quoted strings");
    assert!(strings.id("hello\0world").is_some());
}

#[test]
fn visits_data_table_schema_output_indices() {
    let code = smallvec::smallvec![ExprOp::DataTableToXml(Box::new(
        crate::DataTableToXmlExpr {
            name: smallvec::smallvec![ExprOp::String(0)],
            schema_output: Some(crate::VariableTarget {
                variable: 0,
                indices: vec![smallvec::smallvec![ExprOp::Function(Box::new(
                    crate::FunctionExpr {
                        function: 7,
                        arguments: vec![Some(smallvec::smallvec![ExprOp::Builtin(Box::new(
                            crate::BuiltinExpr {
                                builtin: crate::builtin("RAND").unwrap().id,
                                arguments: vec![smallvec::smallvec![ExprOp::Int(1)]],
                            }
                        ))])],
                    }
                ))]],
            }),
        }
    ))];
    let mut functions = Vec::new();
    crate::visit_function_calls(&code, &mut |id| functions.push(id));
    assert_eq!(functions, [7]);
    let mut builtins = Vec::new();
    crate::visit_builtin_calls(&code, &mut |id| builtins.push(id));
    assert_eq!(
        builtins,
        [
            crate::builtin("DT_TOXML").unwrap().id,
            crate::builtin("RAND").unwrap().id
        ]
    );
}

#[test]
fn ignores_data_table_xml_output_indices() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code = crate::ExprCompiler::compile(
        "DT_TOXML(\"db\", XML:1)",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("DT_TOXML expression");
    let [ExprOp::DataTableToXml(expression)] = code.as_slice() else {
        panic!("{code:?}");
    };
    assert_eq!(
        expression
            .schema_output
            .as_ref()
            .map(|target| target.indices.len()),
        Some(0)
    );
}

#[test]
fn visits_specialized_dynamic_and_files_builtins() {
    let code = smallvec::smallvec![
        ExprOp::DynamicMethod(Box::new(crate::DynamicMethodExpr {
            string_result: false,
            name: smallvec::smallvec![ExprOp::String(0)],
            fallback: None,
            arguments: vec![Some(smallvec::smallvec![ExprOp::Function(Box::new(
                crate::FunctionExpr {
                    function: 7,
                    arguments: Vec::new(),
                },
            ))])],
        })),
        ExprOp::EnumerateFiles(Box::new(crate::EnumerateFilesExpr {
            directory: smallvec::smallvec![ExprOp::Function(Box::new(crate::FunctionExpr {
                function: 8,
                arguments: Vec::new(),
            }))],
            pattern: None,
            recursive: None,
            output: None,
        })),
    ];
    let mut builtins = Vec::new();
    crate::visit_builtin_calls(&code, &mut |id| builtins.push(id));
    assert_eq!(
        builtins,
        [
            crate::builtin("GETMETH").unwrap().id,
            crate::builtin("ENUMFILES").unwrap().id,
        ]
    );
    let mut functions = Vec::new();
    crate::visit_function_calls(&code, &mut |id| functions.push(id));
    assert_eq!(functions, [7, 8]);
}

#[test]
fn qualified_locals_apply_variable_and_function_case_policies_separately() {
    for (ignore_case, function_ignore_case, expected) in [
        (true, false, "LOCAL@Mixed"),
        (true, true, "LOCAL@MIXED"),
        (false, true, "LOCAL@MIXED"),
        (false, false, "LOCAL@Mixed"),
    ] {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let binding = crate::ExprBindingOptions {
            ignore_case,
            function_ignore_case,
            ..crate::ExprBindingOptions::default()
        };
        ExprCompiler::compile_named_with_options(
            "LOCAL@Mixed:0",
            &mut vars,
            &mut strings,
            None,
            None,
            None,
            None,
            binding,
            Span::default(),
        )
        .unwrap();
        assert_eq!(vars.get(0), Some(expected));
        ExprCompiler::compile_named_with_options(
            "LOCAL@MIXED:0",
            &mut vars,
            &mut strings,
            None,
            None,
            None,
            None,
            binding,
            Span::default(),
        )
        .unwrap();
        assert_eq!(vars.len(), if function_ignore_case { 1 } else { 2 });
    }
}

#[test]
fn fullwidth_space_follows_runtime_whitespace_setting() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let binding = crate::ExprBindingOptions {
        allow_full_space: false,
        ..crate::ExprBindingOptions::default()
    };
    assert!(
        ExprCompiler::compile_named_with_options(
            "1　+ 2",
            &mut vars,
            &mut strings,
            None,
            None,
            None,
            None,
            binding,
            Span::default(),
        )
        .is_err()
    );
    assert!(
        ExprCompiler::compile_named_with_options(
            "1\u{00a0}+ 2",
            &mut vars,
            &mut strings,
            None,
            None,
            None,
            None,
            crate::ExprBindingOptions::default(),
            Span::default(),
        )
        .is_err()
    );
    ExprCompiler::compile_named_with_options(
        "\"a　b\"",
        &mut vars,
        &mut strings,
        None,
        None,
        None,
        None,
        binding,
        Span::default(),
    )
    .expect("fullwidth space inside a string remains literal");
}

#[test]
fn decodes_emuera_expression_string_escapes() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code = ExprCompiler::compile(
        r#""a\s b\S c\r d\n e\t f\\ g\" h\'""#,
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("expression string escapes");
    let [ExprOp::String(id)] = code.as_slice() else {
        panic!("{code:?}");
    };
    assert_eq!(strings.get(*id), Some("a  b　 cr d\n e\t f\\ g\" h'"));
}

#[test]
fn every_registered_operator_has_an_execution_mapping() {
    for spec in OPERATORS {
        if matches!(spec.token, "++" | "--") {
            continue;
        }
        assert_eq!(
            super::binary(spec.token).map(|value| value.0),
            Some(spec.precedence)
        );
    }
}

#[test]
fn compiles_precedence() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code =
        ExprCompiler::compile("1 + 2 * 3", &mut vars, &mut strings, Span::default()).unwrap();
    assert_eq!(
        code.as_slice(),
        [
            ExprOp::Int(1),
            ExprOp::Int(2),
            ExprOp::Int(3),
            ExprOp::Binary(BinaryOp::Mul),
            ExprOp::Binary(BinaryOp::Add),
        ]
    );
}

#[test]
fn compiles_division_with_right_first_operation() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code = ExprCompiler::compile("LEFT / RIGHT", &mut vars, &mut strings, Span::default())
        .expect("division expression");
    let [ExprOp::Load(right), ExprOp::BinaryRightFirst(expression)] = code.as_slice() else {
        panic!("{code:?}");
    };
    assert_eq!(vars.get(*right), Some("RIGHT"));
    assert_eq!(expression.operation, BinaryOp::Div);
    assert!(
        matches!(expression.left.as_slice(), [ExprOp::Load(left)] if vars.get(*left) == Some("LEFT"))
    );
}

#[test]
fn ordinary_quoted_strings_do_not_expand_forms() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let literal = ExprCompiler::compile("\"%NUMBER%\"", &mut vars, &mut strings, Span::default())
        .expect("ordinary quoted string");
    assert!(
        matches!(literal.as_slice(), [ExprOp::String(_)]),
        "{literal:?}"
    );

    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let form = ExprCompiler::compile("@\"%NUMBER%\"", &mut vars, &mut strings, Span::default())
        .expect("explicit form string");
    assert!(
        matches!(
            form.as_slice(),
            [
                ExprOp::String(_),
                ExprOp::Load(_),
                ExprOp::Binary(BinaryOp::Add)
            ]
        ),
        "{form:?}"
    );
}

#[test]
fn rejects_unterminated_string_literals() {
    for text in ["\"abc", "\"abc\\", "@\"abc", "@\"abc\\"] {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let error = ExprCompiler::compile(text, &mut vars, &mut strings, Span::default())
            .expect_err("unterminated string");
        assert_eq!(error.code, "E_EXPR_STRING", "{text:?}");
    }
}

#[test]
fn compiles_bitwise_and_shift_operators() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code =
        ExprCompiler::compile("1 << 3 | 2", &mut vars, &mut strings, Span::default()).unwrap();
    assert_eq!(
        code.as_slice(),
        [
            ExprOp::Int(1),
            ExprOp::Int(3),
            ExprOp::Binary(BinaryOp::ShiftLeft),
            ExprOp::Int(2),
            ExprOp::Binary(BinaryOp::BitOr),
        ]
    );
}

#[test]
fn compiles_indexed_variables() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code = ExprCompiler::compile(
        "CFLAG:TARGET:(I + 1)",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .unwrap();
    assert!(
        matches!(
            &code[0],
            ExprOp::LoadIndexed(expression) if expression.indices.len() == 2
        ),
        "{code:?}"
    );
}

#[test]
fn binding_options_control_character_targets_and_rand_bounds() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let character = vars.intern("CFLAG");
    let mut layouts = NameMap::default();
    layouts.insert(
        "CFLAG".into(),
        Box::new(crate::VariableLayout {
            character: true,
            dimensions: vec![3],
            ..crate::VariableLayout::default()
        }),
    );
    let mut target = |system_no_target| {
        ExprCompiler::compile_target_contextual_with_options(
            "CFLAG",
            &mut vars,
            &mut strings,
            None,
            None,
            None,
            0,
            Some(&layouts),
            crate::ExprBindingOptions {
                system_no_target,
                ..crate::ExprBindingOptions::default()
            },
            Span::default(),
        )
    };
    assert!(target(false).expect("implicit target").indices.is_empty());
    let target = target(true).expect("explicit invalid target");
    assert_eq!(target.indices.len(), 2);
    assert_eq!(target.indices[0].as_slice(), [ExprOp::Int(-1)]);
    assert_eq!(target.indices[1].as_slice(), [ExprOp::Int(0)]);
    assert_eq!(
        ExprCompiler::compile_target_contextual_with_options(
            "CFLAG:0",
            &mut vars,
            &mut strings,
            None,
            None,
            None,
            0,
            Some(&layouts),
            crate::ExprBindingOptions {
                system_no_target: true,
                ..crate::ExprBindingOptions::default()
            },
            Span::default(),
        )
        .expect_err("partial character index")
        .code,
        "E_VARIABLE_INDEX_OMITTED"
    );

    let mut expression = |text: &str, compat_rand| {
        ExprCompiler::compile_named_with_options(
            text,
            &mut vars,
            &mut strings,
            None,
            None,
            None,
            None,
            crate::ExprBindingOptions {
                compat_rand,
                ..crate::ExprBindingOptions::default()
            },
            Span::default(),
        )
    };
    assert_eq!(
        expression("RAND", false)
            .expect_err("missing RAND bound")
            .code,
        "E_RAND_ARGUMENT_OMITTED"
    );
    assert_eq!(
        expression("RAND:0", false)
            .expect_err("zero RAND bound")
            .code,
        "E_RAND_ARGUMENT_ZERO"
    );
    assert!(expression("RAND:LIMIT", false).is_ok());
    assert!(expression("RAND", true).is_ok());
    assert!(expression("RAND:0", true).is_ok());
    assert_eq!(vars.get(character), Some("CFLAG"));
}

#[test]
fn character_array_shorthand_captures_target_before_its_index() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let mut layouts = NameMap::default();
    layouts.insert(
        "CFLAG".into(),
        Box::new(crate::VariableLayout {
            character: true,
            dimensions: vec![3],
            ..crate::VariableLayout::default()
        }),
    );

    let target = ExprCompiler::compile_target_contextual_with_options(
        "CFLAG:(INDEX++)",
        &mut vars,
        &mut strings,
        None,
        None,
        None,
        0,
        Some(&layouts),
        crate::ExprBindingOptions::default(),
        Span::default(),
    )
    .expect("character array target");
    let target_id = vars.id("TARGET").expect("implicit TARGET");
    assert_eq!(target.indices.len(), 2);
    assert_eq!(target.indices[0].as_slice(), [ExprOp::Load(target_id)]);
    assert!(matches!(
        target.indices[1].as_slice(),
        [ExprOp::Mutate(expression)] if expression.delta == 1 && expression.postfix
    ));
}

#[test]
fn tr_name_lowers_numeric_variables_to_names_without_loading_them() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let mut layouts = NameMap::default();
    layouts.insert(
        "STRING_TABLE".into(),
        Box::new(crate::VariableLayout {
            value_type: crate::ValueType::String,
            ..crate::VariableLayout::default()
        }),
    );

    let numeric = ExprCompiler::compile_named_with_options(
        "TR_NAME(ABL:2, 7)",
        &mut vars,
        &mut strings,
        None,
        None,
        None,
        Some(&layouts),
        crate::ExprBindingOptions::default(),
        Span::default(),
    )
    .expect("numeric variable table");
    let [ExprOp::Builtin(expression)] = numeric.as_slice() else {
        panic!("{numeric:?}");
    };
    assert!(matches!(
        expression.arguments[0].as_slice(),
        [ExprOp::String(name)] if strings.get(*name) == Some("ABL")
    ));
    assert_eq!(expression.arguments[1].as_slice(), [ExprOp::Int(7)]);

    let string = ExprCompiler::compile_named_with_options(
        "TR_NAME(STRING_TABLE, 7)",
        &mut vars,
        &mut strings,
        None,
        None,
        None,
        Some(&layouts),
        crate::ExprBindingOptions::default(),
        Span::default(),
    )
    .expect("string-valued variable table");
    let [ExprOp::Builtin(expression)] = string.as_slice() else {
        panic!("{string:?}");
    };
    assert!(matches!(
        expression.arguments[0].as_slice(),
        [ExprOp::Load(_)]
    ));
}

#[test]
fn compacts_indices_without_changing_nested_or_named_code() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    for (source, expected) in [("ARG", 0), ("ARG:1", 1), ("ARG:1:2", 2), ("ARG:1:2:3", 3)] {
        let target = ExprCompiler::compile_target(source, &mut vars, &mut strings, Span::default())
            .expect("target");
        assert_eq!(target.indices.len(), expected, "{source}");
        assert_eq!(target.indices.capacity(), expected, "{source}");
        for index in target.indices {
            assert_eq!(index.capacity(), index.len().max(1), "{source}");
        }
    }

    let variable = vars.intern("ARG");
    let mut table = NameMap::default();
    table.insert("NAMED".into(), 7);
    let mut index_names = ResolvedIndexNames::default();
    index_names.insert((variable, 0), table);
    let named = ExprCompiler::compile_target_named(
        "ARG:NAMED",
        &mut vars,
        &mut strings,
        None,
        Some(&index_names),
        Span::default(),
    )
    .expect("named target");
    assert_eq!(named.indices[0].as_slice(), [ExprOp::Int(7)]);
    assert_eq!(named.indices.capacity(), 1);

    let nested = ExprCompiler::compile_target(
        "ARG:(1 + (2 * 3)):4",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("nested target");
    assert_eq!(nested.indices.len(), 2);
    assert_eq!(nested.indices[1].as_slice(), [ExprOp::Int(4)]);
    assert!(
        nested
            .indices
            .iter()
            .all(|index| index.capacity() == index.len().max(1))
    );

    let expression = ExprCompiler::compile("1 + 2 * 3", &mut vars, &mut strings, Span::default())
        .expect("expression");
    assert_eq!(
        expression.as_slice(),
        [
            ExprOp::Int(1),
            ExprOp::Int(2),
            ExprOp::Int(3),
            ExprOp::Binary(BinaryOp::Mul),
            ExprOp::Binary(BinaryOp::Add),
        ]
    );
    assert_eq!(expression.capacity(), expression.len());
}

#[test]
fn index_atom_does_not_consume_following_operator() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code =
        ExprCompiler::compile("ARG:0 * 2", &mut vars, &mut strings, Span::default()).unwrap();
    assert!(
        matches!(
            code.as_slice(),
            [
                ExprOp::LoadIndexed(expression),
                ExprOp::Int(2),
                ExprOp::Binary(BinaryOp::Mul)
            ] if expression.indices.len() == 1
                && expression.indices[0].as_slice() == [ExprOp::Int(0)]
        ),
        "{code:?}"
    );
}

#[test]
fn named_indices_resolve_before_colon_without_capturing_character_selector() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let variable = vars.intern("CDFLAG");
    let mut rows = NameMap::default();
    rows.insert("Row".into(), 1);
    rows.insert("TARGET".into(), 3);
    let mut columns = NameMap::default();
    columns.insert("Col".into(), 2);
    let mut names = ResolvedIndexNames::default();
    names.insert((variable, 1), rows);
    names.insert((variable, 2), columns);
    let target = ExprCompiler::compile_target_named(
        "CDFLAG:TARGET:Row:Col",
        &mut vars,
        &mut strings,
        None,
        Some(&names),
        Span::default(),
    )
    .expect("target");
    assert!(matches!(target.indices[0].as_slice(), [ExprOp::Load(_)]));
    assert_eq!(target.indices[1].as_slice(), [ExprOp::Int(1)]);
    assert_eq!(target.indices[2].as_slice(), [ExprOp::Int(2)]);
}

#[test]
fn compiles_parenthesized_variable_indices() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    ExprCompiler::compile(
        "LOCAL:(ARG:1 * 2 + 1)",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("parenthesized index");
}

#[test]
fn compiles_nested_parenthesized_index_before_named_index() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    ExprCompiler::compile(
        "GROUP:LOCAL:0 == MASTER||TALENT:(GROUP:LOCAL:0):FLAG",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("nested parenthesized index followed by another index");
}

#[test]
fn compiles_braced_expression_group() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    ExprCompiler::compile("({FLAG:1} + 2)", &mut vars, &mut strings, Span::default())
        .expect("braced expression group");
}

#[test]
fn compiles_prefix_and_postfix_variable_mutation() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    for (source, postfix, delta) in [("++COUNT", false, 1), ("COUNT--", true, -1)] {
        let code = ExprCompiler::compile(source, &mut vars, &mut strings, Span::default()).unwrap();
        assert!(
            matches!(
                code.as_slice(),
                [ExprOp::Mutate(expression)]
                    if expression.postfix == postfix && expression.delta == delta
            ),
            "{source}: {code:?}"
        );
    }
    let nested =
        ExprCompiler::compile("VALUES:(COUNT++)", &mut vars, &mut strings, Span::default())
            .unwrap();
    assert!(matches!(
        nested.as_slice(),
        [ExprOp::LoadIndexed(indexed)]
            if matches!(indexed.indices[0].as_slice(), [ExprOp::Mutate(expression)] if expression.postfix)
    ));
    let element =
        ExprCompiler::compile("LOCAL:3++", &mut vars, &mut strings, Span::default()).unwrap();
    assert!(matches!(
        element.as_slice(),
        [ExprOp::Mutate(expression)]
            if expression.postfix && expression.delta == 1
                && matches!(expression.target.indices[0].as_slice(), [ExprOp::Int(3)])
    ));
}

#[test]
fn compiles_form_string_expressions() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code = ExprCompiler::compile(
        "@\"({LOCAL:0}/{LOCAL:1})\"",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("form string");
    assert!(
        code.iter()
            .any(|op| matches!(op, ExprOp::Binary(BinaryOp::Add)))
    );
}

#[test]
fn compiles_nested_strings_and_conditionals_in_form_strings() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    ExprCompiler::compile(
        "@\"value=%SUBSTRINGU(\"abc\", 0, 1)% %\\@ FLAG ? yes # no \\@%\"",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("nested form expressions");
}

#[test]
fn compiles_emuee_logical_operator_family() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let xor = ExprCompiler::compile("1 ^^ 0", &mut vars, &mut strings, Span::default()).unwrap();
    assert_eq!(xor.last(), Some(&ExprOp::Binary(BinaryOp::LogicalXor)));
    let nand = ExprCompiler::compile("1 !& 0", &mut vars, &mut strings, Span::default()).unwrap();
    assert!(matches!(nand.last(), Some(ExprOp::LogicalNand(_))));
    let nor = ExprCompiler::compile("1 !| 0", &mut vars, &mut strings, Span::default()).unwrap();
    assert!(matches!(nor.last(), Some(ExprOp::LogicalNor(_))));
}

#[test]
fn rejects_invalid_and_overflowing_numbers() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    for source in [
        "0x",
        "0x+",
        "0x++1",
        "0b2",
        "0b1p2",
        "1p",
        "0x10000000000000000",
        "9223372036854775808",
    ] {
        let error =
            ExprCompiler::compile(source, &mut vars, &mut strings, Span::default()).unwrap_err();
        assert_eq!(error.code, "E_EXPR_NUMBER");
    }
}

#[test]
fn compiles_binary_and_exponent_literals() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    for (source, expected) in [
        ("0b1010", 10),
        ("1p5", 32),
        ("13e3", 13_000),
        ("8p-1", 4),
        ("1p63", i64::MIN),
        ("0x1p10", 65_536),
        ("0b10e10", 200),
        ("0x8000000000000000", i64::MIN),
        ("0xFFFFFFFFFFFFFFFF", -1),
        ("0x+1", 1),
        ("0b+1", 1),
        ("9007199254740993e0", 9_007_199_254_740_993),
        ("9007199254740993p1", 18_014_398_509_481_984),
        ("+7", 7),
        ("-9223372036854775808", i64::MIN),
    ] {
        let code = ExprCompiler::compile(source, &mut vars, &mut strings, Span::default()).unwrap();
        assert_eq!(code.as_slice(), [ExprOp::Int(expected)], "{source}");
    }
}

#[test]
fn compiles_lazy_logical_and_ternary_expressions() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code = ExprCompiler::compile(
        "0 && (1 / 0) ? 1 # 2",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .unwrap();
    assert!(matches!(
        code.as_slice(),
        [ExprOp::Int(0), ExprOp::LogicalAnd(_), ExprOp::Ternary(_)]
    ));
    let [
        ExprOp::Int(0),
        ExprOp::LogicalAnd(right),
        ExprOp::Ternary(ternary),
    ] = code.as_slice()
    else {
        unreachable!("lazy expression shape changed")
    };
    assert_eq!(right.capacity(), right.len().max(1));
    assert_eq!(ternary.yes.capacity(), ternary.yes.len().max(1));
    assert_eq!(ternary.no.capacity(), ternary.no.len().max(1));
}

#[test]
fn associates_ternaries_from_left_to_right() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code = ExprCompiler::compile(
        "1 ? 0 # 0 ? 2 # 3",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("nested ternary");
    assert!(
        matches!(
            code.as_slice(),
            [
                ExprOp::Int(1),
                ExprOp::Ternary(first),
                ExprOp::Ternary(second),
            ] if first.yes.as_slice() == [ExprOp::Int(0)]
                && first.no.as_slice() == [ExprOp::Int(0)]
                && second.yes.as_slice() == [ExprOp::Int(2)]
                && second.no.as_slice() == [ExprOp::Int(3)]
        ),
        "{code:?}"
    );
}

#[test]
fn resolves_builtin_calls_to_registry_ids() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code =
        ExprCompiler::compile("MAX(ABS(-2), 1)", &mut vars, &mut strings, Span::default()).unwrap();
    assert!(matches!(
        code.last(),
        Some(ExprOp::Builtin(expression)) if expression.arguments.len() == 2
    ));
    if let Some(ExprOp::Builtin(expression)) = code.last() {
        assert!(
            expression
                .arguments
                .iter()
                .all(|argument| argument.capacity() == argument.len().max(1))
        );
    }
}

#[test]
fn resolves_bare_expression_functions_without_shadowing_variables() {
    let functions = crate::NameMap::from_iter([("TEXT_VALUE".into(), 7)]);
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let code = ExprCompiler::compile_linked(
        "TEXT_VALUE",
        &mut vars,
        &mut strings,
        None,
        Some(&functions),
        Span::default(),
    )
    .expect("bare expression function");
    assert!(matches!(
        code.as_slice(),
        [ExprOp::Function(function)] if function.function == 7 && function.arguments.is_empty()
    ));

    let variable = vars.intern("TEXT_VALUE");
    let mut layouts = NameMap::default();
    layouts.insert(
        "TEXT_VALUE".into(),
        Box::new(crate::VariableLayout::default()),
    );
    let code = ExprCompiler::compile_named_with_options(
        "TEXT_VALUE",
        &mut vars,
        &mut strings,
        None,
        Some(&functions),
        None,
        Some(&layouts),
        crate::ExprBindingOptions::default(),
        Span::default(),
    )
    .expect("variable shadows bare expression function");
    assert_eq!(code.as_slice(), [ExprOp::Load(variable)]);
}

#[test]
fn accepts_indexed_ref_string_one_outputs() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let map = ExprCompiler::compile(
        "MAP_GETKEYS(\"MAP\", KEYS:1, 1)",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("indexed MAP_GETKEYS output");
    assert!(matches!(
        map.as_slice(),
        [ExprOp::MapGetKeys(expression)]
            if expression.output.as_ref().is_some_and(|target| target.indices.is_empty())
    ));

    let regex = ExprCompiler::compile(
        "REGEXPMATCH(\"a\", \"a\", COUNT, MATCHES:1)",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("indexed REGEXPMATCH output");
    assert!(matches!(
        regex.as_slice(),
        [ExprOp::RegexMatch(expression)]
            if expression.matches.as_ref().is_some_and(|target| target.indices.is_empty())
    ));

    let xml = ExprCompiler::compile(
        "XML_GET(\"DOC\", \"/a\", OUT:1, 1)",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("indexed XML_GET output");
    assert!(matches!(
        xml.as_slice(),
        [ExprOp::XmlGet(expression)]
            if expression.output_variable.is_some()
    ));
}

#[test]
fn resolves_bare_expression_function_in_compiled_program() {
    let program = crate::compile_bundle(crate::ProgramBundle {
        sources: vec![crate::ProgramSource {
            path: "ERB/TITLE.ERB".into(),
            text: "@SYSTEM_TITLE\nPRINTSL G(RANDOM_MAGICAL_CLOTH)\nRETURN\n@G(ARGS)\n#FUNCTIONS\nRETURNF ARGS\n@RANDOM_MAGICAL_CLOTH\n#FUNCTIONS\nRETURNF \"cloth\"\n".into(),
            layer: 0,
        }],
        ..crate::ProgramBundle::default()
    })
    .expect("integrated bare expression function");
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    assert!(
        program.skipped_functions.is_empty(),
        "{:?}",
        program.skipped_functions
    );
    assert!(program.functions.iter().all(|function| function.callable));
}

#[test]
fn validates_documented_builtin_arity() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let error =
        ExprCompiler::compile("ABS()", &mut vars, &mut strings, Span::default()).unwrap_err();
    assert_eq!(error.code, "E_BUILTIN_ARITY");

    ExprCompiler::compile("GETCHARA(1, 1)", &mut vars, &mut strings, Span::default()).unwrap();
}

#[test]
fn accepts_omitted_trailing_getnum_dimension() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    ExprCompiler::compile(
        "GETNUM(ITEM, \"meat\",)",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("trailing optional GETNUM dimension");
}

#[test]
fn compiles_nested_text_function_in_form_string() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let functions = crate::NameMap::from_iter([("TEXTR".into(), 0)]);
    ExprCompiler::compile_linked(
        "@\"%TEXTR(\"line, %MASTER% next\")%\"",
        &mut vars,
        &mut strings,
        None,
        Some(&functions),
        Span::default(),
    )
    .expect("nested text function");
}

#[test]
fn compiles_form_ternaries_as_expression_arguments() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    let functions = crate::NameMap::from_iter([("TEXTR".into(), 0)]);
    ExprCompiler::compile_linked(
        "TEXTR(\"a\", \\@ FLAG ? yes, please # no \\@)",
        &mut vars,
        &mut strings,
        None,
        Some(&functions),
        Span::default(),
    )
    .expect("form ternary expression argument");
}

#[test]
fn compiles_percent_wrapped_ternaries_in_expression_form_strings() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    ExprCompiler::compile(
        r#"@"%\@ COUNT ? %" and "% # \@%%CALLNAME:COUNT%""#,
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("percent-wrapped form ternary in expression string");
}

#[test]
fn compiles_nested_substring_arguments() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    ExprCompiler::compile(
        "SUBSTRINGU(PAIRS:CNT, OPEN + 1, STRLENSU(PAIRS:CNT) - (OPEN + 1) - 1)",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("nested substring arguments");
}

#[test]
fn keeps_unpaired_percent_signs_literal_inside_strings() {
    let mut vars = Interner::default();
    let mut strings = Interner::default();
    ExprCompiler::compile(
        "STRLENS(\"50% 32G \")",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("literal percent sign");
    ExprCompiler::compile(
        "STRLENS(\"% other value 1%\")",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("paired literal percent signs");
    ExprCompiler::compile(
        "STRLENS(\"It's 2% per person up to 100 people, capping at 200% bonus.\")",
        &mut vars,
        &mut strings,
        Span::default(),
    )
    .expect("literal percentages surrounding prose");
}

#[test]
fn rejects_deep_source_and_right_first_expression_trees() {
    for source in [
        format!("{}1{}", "(".repeat(64), ")".repeat(64)),
        format!("1{}", " / 1".repeat(64)),
        format!("{}1{}", "ABS(".repeat(16), ")".repeat(16)),
    ] {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        ExprCompiler::compile(&source, &mut vars, &mut strings, Span::default()).unwrap();
    }
    for source in [
        format!("{}1{}", "(".repeat(300), ")".repeat(300)),
        format!("1{}", " / 1".repeat(300)),
        format!("{}1{}", "ABS(".repeat(96), ")".repeat(96)),
    ] {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let error =
            ExprCompiler::compile(&source, &mut vars, &mut strings, Span::default()).unwrap_err();
        assert_eq!(error.code, "E_EXPR_DEPTH", "{error:?}");
    }
}
